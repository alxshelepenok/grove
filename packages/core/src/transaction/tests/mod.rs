use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

fn context() -> CliCtx {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("grove-transaction-{nonce}"));
    CliCtx::new(root.to_string_lossy().into_owned())
}

fn candidate(values: &[(&str, &str)]) -> ManagedCandidate {
    let mut candidate = ManagedCandidate {
        files: BTreeMap::new(),
    };
    for (name, value) in values {
        candidate.set(name, *value);
    }
    candidate
}

fn intent(ctx: &CliCtx) -> MutationIntent {
    MutationIntent::new("test", ctx)
}

fn fail_once(point: &'static str) {
    FAILURE_POINT.with(|failure| failure.set(Some(point)));
}

fn assert_no_replacements(ctx: &CliCtx) {
    for prefix in ["commit", "rollback"] {
        for name in NAMES {
            assert!(!replacement_path(ctx, prefix, name).exists());
        }
    }
}

fn stage(ctx: &CliCtx, before: &ManagedCandidate, value: &ManagedCandidate, phase: &str) {
    std::fs::create_dir_all(tx_dir(ctx)).unwrap();
    for name in NAMES {
        if let Some(bytes) = value.get(name) {
            durable_write(&candidate_path(ctx, name), bytes).unwrap();
        }
        if let Some(bytes) = before.get(name) {
            durable_write(&backup_path(ctx, name), bytes).unwrap();
        }
    }
    durable_write(
        &manifest_path(ctx),
        encode_manifest(value, before).as_bytes(),
    )
    .unwrap();
    durable_write(&phase_path(ctx), format!("{phase}\n").as_bytes()).unwrap();
}

fn published_transaction(ctx: &CliCtx) -> Vec<ManifestEntry> {
    let before = candidate(&[("state.lock", "old\n")]);
    let value = candidate(&[("state.lock", "new\n")]);
    durable_write(&ctx.lockpath(), before.get("state.lock").unwrap()).unwrap();
    stage(ctx, &before, &value, "committing");
    let entries = read_manifest(ctx).unwrap();
    for entry in &entries {
        publish_candidate(ctx, entry).unwrap();
    }
    assert_eq!(std::fs::read(ctx.lockpath()).unwrap(), b"new\n");
    entries
}

fn assert_system_failure(result: Result<(), Diagnostic>) {
    let failure = result.unwrap_err();
    assert_eq!(failure.code.as_str(), "SYSTEM");
}

#[test]
fn commit_publishes_and_verifies_complete_candidate() {
    let ctx = context();
    let value = candidate(&[
        ("state.lock", "lock\n"),
        ("index.md", "index\n"),
        ("journal.log", "journal\n"),
        ("glossary.md", "glossary\n"),
    ]);
    commit(&ctx, &intent(&ctx), &value).unwrap();
    for name in NAMES {
        assert_eq!(
            std::fs::read(ctx.devdir().join(name)).unwrap(),
            value.get(name).unwrap()
        );
    }
    assert!(!recovery_pending(&ctx));
    assert_no_replacements(&ctx);
    std::fs::remove_dir_all(ctx.root()).unwrap();
}

#[test]
fn replacement_failure_restores_published_artifacts() {
    let ctx = context();
    std::fs::create_dir_all(ctx.devdir()).unwrap();
    for (name, value) in [
        ("state.lock", "old lock\n"),
        ("index.md", "old index\n"),
        ("journal.log", "old journal\n"),
    ] {
        std::fs::write(ctx.devdir().join(name), value).unwrap();
    }
    std::fs::create_dir(ctx.glossarypath()).unwrap();
    let before: Vec<Vec<u8>> = NAMES[..3]
        .iter()
        .map(|name| std::fs::read(ctx.devdir().join(name)).unwrap())
        .collect();
    let value = candidate(&[
        ("state.lock", "new lock\n"),
        ("index.md", "new index\n"),
        ("journal.log", "new journal\n"),
        ("glossary.md", "new glossary\n"),
    ]);
    let error = commit(&ctx, &intent(&ctx), &value).unwrap_err();
    assert_eq!(error.diagnostic().code.as_str(), "SYSTEM");
    for (index, name) in NAMES[..3].iter().enumerate() {
        assert_eq!(
            std::fs::read(ctx.devdir().join(name)).unwrap(),
            before[index]
        );
    }
    std::fs::remove_dir_all(ctx.root()).unwrap();
}

#[test]
fn recovery_completes_a_verified_interrupted_commit() {
    let ctx = context();
    let before = candidate(&[("state.lock", "old\n")]);
    let value = candidate(&[
        ("state.lock", "new\n"),
        ("index.md", "index\n"),
        ("journal.log", ""),
    ]);
    durable_write(&ctx.lockpath(), before.get("state.lock").unwrap()).unwrap();
    stage(&ctx, &before, &value, "committing");
    publish_candidate(&ctx, &read_manifest(&ctx).unwrap()[0]).unwrap();
    recover(&ctx).unwrap();
    assert_eq!(std::fs::read(ctx.lockpath()).unwrap(), b"new\n");
    assert_eq!(std::fs::read(ctx.indexpath()).unwrap(), b"index\n");
    assert!(!recovery_pending(&ctx));
    assert_no_replacements(&ctx);
    std::fs::remove_dir_all(ctx.root()).unwrap();
}

#[test]
fn committed_phase_failure_rolls_back_and_reports_failure() {
    let ctx = context();
    std::fs::create_dir_all(ctx.devdir()).unwrap();
    durable_write(&ctx.lockpath(), b"old\n").unwrap();
    let value = candidate(&[("state.lock", "new\n")]);
    fail_once("committed-phase");
    let error = commit(&ctx, &intent(&ctx), &value).unwrap_err();
    assert_eq!(error.diagnostic().code.as_str(), "SYSTEM");
    assert_eq!(std::fs::read(ctx.lockpath()).unwrap(), b"old\n");
    assert!(!recovery_pending(&ctx));
    assert_no_replacements(&ctx);
    std::fs::remove_dir_all(ctx.root()).unwrap();
}

#[test]
fn rollback_preflight_ownership_loss_preserves_recoverable_phase() {
    for checkpoint in ["rollback-before-preflight", "rollback-after-preflight"] {
        let ctx = context();
        let entries = published_transaction(&ctx);
        fail_once(checkpoint);
        assert_system_failure(rollback(&ctx, &entries));
        assert_eq!(
            std::fs::read_to_string(phase_path(&ctx)).unwrap(),
            "committing\n"
        );
        recover(&ctx).unwrap();
        assert_eq!(std::fs::read(ctx.lockpath()).unwrap(), b"new\n");
        assert!(!recovery_pending(&ctx));
        std::fs::remove_dir_all(ctx.root()).unwrap();
    }
}

#[test]
fn rollback_phase_ownership_loss_recovers_deterministically() {
    for checkpoint in ["rollback-before-phase", "rollback-after-phase"] {
        let ctx = context();
        let entries = published_transaction(&ctx);
        fail_once(checkpoint);
        assert_system_failure(rollback(&ctx, &entries));
        let expected_phase = if checkpoint == "rollback-before-phase" {
            "committing\n"
        } else {
            "rolling-back\n"
        };
        assert_eq!(
            std::fs::read_to_string(phase_path(&ctx)).unwrap(),
            expected_phase
        );
        recover(&ctx).unwrap();
        let expected_bytes = if checkpoint == "rollback-before-phase" {
            b"new\n".as_slice()
        } else {
            b"old\n".as_slice()
        };
        assert_eq!(std::fs::read(ctx.lockpath()).unwrap(), expected_bytes);
        assert!(!recovery_pending(&ctx));
        std::fs::remove_dir_all(ctx.root()).unwrap();
    }
}

#[test]
fn rollback_restoration_ownership_loss_recovers_original_bytes() {
    for checkpoint in ["rollback-before-restoration", "rollback-after-restoration"] {
        let ctx = context();
        let entries = published_transaction(&ctx);
        fail_once(checkpoint);
        assert_system_failure(rollback(&ctx, &entries));
        assert_eq!(
            std::fs::read_to_string(phase_path(&ctx)).unwrap(),
            "rolling-back\n"
        );
        recover(&ctx).unwrap();
        assert_eq!(std::fs::read(ctx.lockpath()).unwrap(), b"old\n");
        assert!(!recovery_pending(&ctx));
        std::fs::remove_dir_all(ctx.root()).unwrap();
    }
}

#[test]
fn rollback_cleanup_ownership_loss_preserves_original_bytes() {
    for checkpoint in ["rollback-before-cleanup", "rollback-after-cleanup"] {
        let ctx = context();
        let entries = published_transaction(&ctx);
        fail_once(checkpoint);
        assert_system_failure(rollback(&ctx, &entries));
        assert_eq!(std::fs::read(ctx.lockpath()).unwrap(), b"old\n");
        if recovery_pending(&ctx) {
            recover(&ctx).unwrap();
        }
        assert_eq!(std::fs::read(ctx.lockpath()).unwrap(), b"old\n");
        assert!(!recovery_pending(&ctx));
        std::fs::remove_dir_all(ctx.root()).unwrap();
    }
}

#[test]
fn cleanup_marker_failure_reports_success_with_recovery_warning() {
    let ctx = context();
    let value = candidate(&[("state.lock", "new\n")]);
    fail_once("cleanup-marker");
    let outcome = commit(&ctx, &intent(&ctx), &value).unwrap();
    assert_eq!(outcome.diagnostics.len(), 1);
    assert_eq!(
        outcome.diagnostics[0].severity,
        crate::severity::Severity::Warning
    );
    assert_eq!(outcome.diagnostics[0].code.as_str(), "SYSTEM");
    assert_eq!(std::fs::read(ctx.lockpath()).unwrap(), b"new\n");
    assert_eq!(
        std::fs::read_to_string(phase_path(&ctx)).unwrap(),
        "committed\n"
    );
    recover(&ctx).unwrap();
    assert!(!recovery_pending(&ctx));
    assert_no_replacements(&ctx);
    std::fs::remove_dir_all(ctx.root()).unwrap();
}

#[test]
fn ownership_loss_around_validation_fails_before_publication() {
    for checkpoint in ["before-validation", "after-validation"] {
        let ctx = context();
        std::fs::create_dir_all(ctx.devdir()).unwrap();
        durable_write(&ctx.lockpath(), b"old\n").unwrap();
        let value = candidate(&[("state.lock", "new\n")]);
        fail_once(checkpoint);
        let error = commit(&ctx, &intent(&ctx), &value).unwrap_err();
        assert_eq!(error.diagnostic().code.as_str(), "SYSTEM");
        assert_eq!(std::fs::read(ctx.lockpath()).unwrap(), b"old\n");
        std::fs::remove_dir_all(ctx.root()).unwrap();
    }
}

#[test]
fn ownership_loss_after_publication_reports_success_and_recovers() {
    for checkpoint in [
        "before-verification",
        "after-verification",
        "before-committed-phase",
        "after-committed-phase",
        "before-cleanup",
    ] {
        let ctx = context();
        std::fs::create_dir_all(ctx.devdir()).unwrap();
        durable_write(&ctx.lockpath(), b"old\n").unwrap();
        let value = candidate(&[("state.lock", "new\n")]);
        fail_once(checkpoint);
        let outcome = commit(&ctx, &intent(&ctx), &value).unwrap();
        assert_eq!(outcome.diagnostics.len(), 1);
        assert_eq!(outcome.diagnostics[0].severity, crate::Severity::Warning);
        assert!(recovery_pending(&ctx));
        recover(&ctx).unwrap();
        assert_eq!(std::fs::read(ctx.lockpath()).unwrap(), b"new\n");
        assert!(!recovery_pending(&ctx));
        std::fs::remove_dir_all(ctx.root()).unwrap();
    }
}

#[test]
fn ownership_loss_after_cleanup_reports_committed_success() {
    let ctx = context();
    let value = candidate(&[("state.lock", "new\n")]);
    fail_once("after-cleanup");
    let outcome = commit(&ctx, &intent(&ctx), &value).unwrap();
    assert_eq!(outcome.diagnostics.len(), 1);
    assert_eq!(outcome.diagnostics[0].severity, crate::Severity::Warning);
    assert_eq!(std::fs::read(ctx.lockpath()).unwrap(), b"new\n");
    assert!(!recovery_pending(&ctx));
    std::fs::remove_dir_all(ctx.root()).unwrap();
}

#[test]
fn recovery_cleanup_stops_when_ownership_is_lost() {
    let ctx = context();
    let before = candidate(&[("state.lock", "old\n")]);
    let value = candidate(&[("state.lock", "new\n")]);
    durable_write(&ctx.lockpath(), value.get("state.lock").unwrap()).unwrap();
    stage(&ctx, &before, &value, "committed");
    fail_once("recovery-before-cleanup");
    assert!(recover(&ctx).is_err());
    assert!(recovery_pending(&ctx));
    assert_eq!(std::fs::read(ctx.lockpath()).unwrap(), b"new\n");
    recover(&ctx).unwrap();
    assert!(!recovery_pending(&ctx));
    std::fs::remove_dir_all(ctx.root()).unwrap();
}

#[test]
fn missing_backup_refuses_before_managed_artifacts_change() {
    let ctx = context();
    let before = candidate(&[("state.lock", "old\n"), ("index.md", "old index\n")]);
    let value = candidate(&[("state.lock", "new\n"), ("index.md", "new index\n")]);
    durable_write(&ctx.lockpath(), before.get("state.lock").unwrap()).unwrap();
    durable_write(&ctx.indexpath(), before.get("index.md").unwrap()).unwrap();
    stage(&ctx, &before, &value, "rolling-back");
    std::fs::remove_file(backup_path(&ctx, "index.md")).unwrap();
    let lock_before = std::fs::read(ctx.lockpath()).unwrap();
    let index_before = std::fs::read(ctx.indexpath()).unwrap();
    assert!(recover(&ctx).is_err());
    assert_eq!(std::fs::read(ctx.lockpath()).unwrap(), lock_before);
    assert_eq!(std::fs::read(ctx.indexpath()).unwrap(), index_before);
    std::fs::remove_dir_all(ctx.root()).unwrap();
}

#[test]
fn duplicate_manifest_rows_are_refused_without_publication() {
    let ctx = context();
    std::fs::create_dir_all(tx_dir(&ctx)).unwrap();
    durable_write(&ctx.lockpath(), b"old\n").unwrap();
    durable_write(&phase_path(&ctx), b"committing\n").unwrap();
    durable_write(
        &manifest_path(&ctx),
        b"state.lock\tfalse\tfalse\t-\t-\nstate.lock\tfalse\tfalse\t-\t-\n",
    )
    .unwrap();
    assert!(recover(&ctx).is_err());
    assert_eq!(std::fs::read(ctx.lockpath()).unwrap(), b"old\n");
    std::fs::remove_dir_all(ctx.root()).unwrap();
}

#[test]
fn malformed_manifest_presence_and_hashes_are_refused_without_publication() {
    let ctx = context();
    std::fs::create_dir_all(tx_dir(&ctx)).unwrap();
    durable_write(&ctx.lockpath(), b"old\n").unwrap();
    durable_write(&phase_path(&ctx), b"committing\n").unwrap();
    durable_write(
        &manifest_path(&ctx),
        b"state.lock\ttrue\tfalse\t-\t-\nindex.md\tfalse\tfalse\t-\t-\njournal.log\tfalse\tfalse\t-\t-\nglossary.md\tfalse\tfalse\t-\t-\n",
    )
    .unwrap();
    assert!(recover(&ctx).is_err());
    assert_eq!(std::fs::read(ctx.lockpath()).unwrap(), b"old\n");
    std::fs::remove_dir_all(ctx.root()).unwrap();
}

#[test]
fn committed_cleanup_marker_never_rolls_back_published_state() {
    let ctx = context();
    let before = candidate(&[("state.lock", "old\n")]);
    let value = candidate(&[("state.lock", "new\n")]);
    durable_write(&ctx.lockpath(), value.get("state.lock").unwrap()).unwrap();
    stage(&ctx, &before, &value, "committed");
    durable_write(&cleanup_marker(&ctx), b"cleanup\n").unwrap();
    std::fs::remove_file(backup_path(&ctx, "state.lock")).unwrap();
    recover(&ctx).unwrap();
    assert_eq!(std::fs::read(ctx.lockpath()).unwrap(), b"new\n");
    assert!(!recovery_pending(&ctx));
    std::fs::remove_dir_all(ctx.root()).unwrap();
}

#[test]
fn validator_denial_leaves_managed_artifacts_byte_identical() {
    struct Deny;

    impl CandidateValidationStrategy for Deny {
        fn validate(&self, context: &ValidationContext<'_>) -> Result<(), TransactionFailure> {
            assert_eq!(context.intent().command(), "test");
            assert_eq!(context.delta().len(), NAMES.len());
            Err(Diagnostic::invariant_error("candidate denied").into())
        }
    }

    let ctx = context();
    std::fs::create_dir_all(ctx.devdir()).unwrap();
    std::fs::write(ctx.lockpath(), "old\n").unwrap();
    let value = candidate(&[("state.lock", "new\n")]);
    let before = std::fs::read(ctx.lockpath()).unwrap();
    let result = commit_with_strategy(&ctx, &intent(&ctx), &value, &Deny);
    assert!(result.is_err());
    assert_eq!(std::fs::read(ctx.lockpath()).unwrap(), before);
    assert!(!recovery_pending(&ctx));
    std::fs::remove_dir_all(ctx.root()).unwrap();
}
use crate::CliCtx;
