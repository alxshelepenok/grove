use crate::abspath;
use crate::checksum::checksum_bytes;
use crate::command_result::CommandValue;
use crate::diagnostic::Diagnostic;
use crate::execution_context::CommandContext;
use crate::transaction_context::TransactionContext;
use crate::transaction_paths::*;
#[cfg(test)]
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;

#[cfg(test)]
thread_local! {
    static FAILURE_POINT: Cell<Option<&'static str>> = const { Cell::new(None) };
}

#[cfg(test)]
fn should_fail(point: &'static str) -> bool {
    FAILURE_POINT.with(|failure| {
        if failure.get() == Some(point) {
            failure.set(None);
            true
        } else {
            false
        }
    })
}

#[derive(Clone, Debug)]
pub struct ManagedCandidate {
    files: BTreeMap<String, Vec<u8>>,
}

impl ManagedCandidate {
    pub fn from_current(ctx: &impl CommandContext) -> Result<Self, Diagnostic> {
        Self::from_context(ctx)
    }

    fn from_context(ctx: &impl TransactionContext) -> Result<Self, Diagnostic> {
        let mut files = BTreeMap::new();
        for name in NAMES {
            let path = ctx.devdir().join(name);
            if path.is_file() {
                let bytes = std::fs::read(&path)
                    .map_err(|error| system_error("read managed artifact", &path, &error))?;
                files.insert(name.to_string(), bytes);
            }
        }
        Ok(Self { files })
    }

    pub fn set(&mut self, name: &str, bytes: impl Into<Vec<u8>>) {
        assert!(NAMES.contains(&name));
        self.files.insert(name.to_string(), bytes.into());
    }

    pub fn get(&self, name: &str) -> Option<&[u8]> {
        self.files.get(name).map(Vec::as_slice)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MutationIntent {
    command: String,
    root: String,
}

impl MutationIntent {
    pub fn new(command: &str, ctx: &impl CommandContext) -> Self {
        Self {
            command: command.trim().to_ascii_lowercase().replace('_', "-"),
            root: abspath(ctx.root()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArtifactDelta {
    name: String,
    before_hash: Option<String>,
    candidate_hash: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ValidationContext<'a> {
    intent: &'a MutationIntent,
    before: &'a ManagedCandidate,
    candidate: &'a ManagedCandidate,
    delta: &'a [ArtifactDelta],
    staged_artifacts: &'a [String],
}

pub trait CandidateValidationStrategy {
    fn validate(&self, context: &ValidationContext<'_>) -> Result<(), TransactionFailure>;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct DefaultCandidateValidationStrategy;

#[derive(Clone, Debug, Default)]
pub struct TransactionOutcome {
    diagnostics: Vec<Diagnostic>,
}

#[derive(Clone, Debug)]
pub struct TransactionFailure {
    diagnostic: Diagnostic,
    data: Option<CommandValue>,
}

impl TransactionFailure {
    pub fn new(diagnostic: Diagnostic) -> Self {
        Self {
            diagnostic,
            data: None,
        }
    }

    pub fn with_data(diagnostic: Diagnostic, data: CommandValue) -> Self {
        Self {
            diagnostic,
            data: Some(data),
        }
    }

    pub fn diagnostic(&self) -> &Diagnostic {
        &self.diagnostic
    }

    pub fn into_parts(self) -> (Diagnostic, Option<CommandValue>) {
        (self.diagnostic, self.data)
    }
}

impl From<Diagnostic> for TransactionFailure {
    fn from(diagnostic: Diagnostic) -> Self {
        Self::new(diagnostic)
    }
}

impl TransactionOutcome {
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }
}

impl MutationIntent {
    pub fn command(&self) -> &str {
        &self.command
    }

    pub fn root(&self) -> &str {
        &self.root
    }
}

impl ArtifactDelta {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn before_hash(&self) -> Option<&str> {
        self.before_hash.as_deref()
    }

    pub fn candidate_hash(&self) -> Option<&str> {
        self.candidate_hash.as_deref()
    }
}

impl<'a> ValidationContext<'a> {
    pub fn intent(&self) -> &MutationIntent {
        self.intent
    }

    pub fn before(&self) -> &ManagedCandidate {
        self.before
    }

    pub fn candidate(&self) -> &ManagedCandidate {
        self.candidate
    }

    pub fn delta(&self) -> &[ArtifactDelta] {
        self.delta
    }

    pub fn staged_artifacts(&self) -> &[String] {
        self.staged_artifacts
    }
}

fn deterministic_delta(
    before: &ManagedCandidate,
    candidate: &ManagedCandidate,
) -> Vec<ArtifactDelta> {
    NAMES
        .iter()
        .map(|name| ArtifactDelta {
            name: (*name).to_string(),
            before_hash: before.files.get(*name).map(|bytes| checksum_bytes(bytes)),
            candidate_hash: candidate
                .files
                .get(*name)
                .map(|bytes| checksum_bytes(bytes)),
        })
        .collect()
}

fn staged_artifact_identities(candidate: &ManagedCandidate) -> Vec<String> {
    NAMES
        .iter()
        .filter(|name| candidate.files.contains_key(**name))
        .map(|name| (*name).to_string())
        .collect()
}

fn system_error(action: &str, path: &Path, error: &std::io::Error) -> Diagnostic {
    Diagnostic::system_error_details(
        &format!("transaction could not {action}"),
        vec![
            ("path".to_string(), path.display().to_string()),
            ("error".to_string(), error.to_string()),
        ],
    )
}

fn ensure_ownership_at(
    ctx: &impl TransactionContext,
    _checkpoint: &'static str,
) -> Result<(), Diagnostic> {
    #[cfg(test)]
    if should_fail(_checkpoint) {
        return Err(Diagnostic::system_error_details(
            "exclusive session lock ownership was lost",
            vec![("checkpoint".to_string(), _checkpoint.to_string())],
        ));
    }
    ctx.ensure_exclusive_ownership()
}

fn invalid_manifest(path: &Path, reason: &str) -> Diagnostic {
    Diagnostic::system_error_details(
        "transaction manifest is invalid and recovery is refused",
        vec![
            ("path".to_string(), path.display().to_string()),
            ("reason".to_string(), reason.to_string()),
        ],
    )
}

pub(crate) fn recovery_pending(ctx: &impl TransactionContext) -> bool {
    tx_dir(ctx).exists() || cleanup_marker(ctx).exists()
}

fn durable_write(path: &Path, bytes: &[u8]) -> Result<(), Diagnostic> {
    #[cfg(test)]
    if bytes == b"committed\n" && should_fail("committed-phase") {
        return Err(system_error(
            "write committed transaction phase",
            path,
            &std::io::Error::other("injected committed phase failure"),
        ));
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| system_error("create staging directory", parent, &error))?;
    }
    let mut file = std::fs::File::create(path)
        .map_err(|error| system_error("create staged artifact", path, &error))?;
    file.write_all(bytes)
        .map_err(|error| system_error("write staged artifact", path, &error))?;
    file.sync_all()
        .map_err(|error| system_error("sync staged artifact", path, &error))
}

#[derive(Clone)]
struct ManifestEntry {
    name: String,
    included: bool,
    existed: bool,
    candidate_hash: Option<String>,
    backup_hash: Option<String>,
}

fn read_manifest(ctx: &impl TransactionContext) -> Result<Vec<ManifestEntry>, Diagnostic> {
    let path = manifest_path(ctx);
    let text = std::fs::read_to_string(&path)
        .map_err(|error| system_error("read transaction manifest", &path, &error))?;
    let mut entries = Vec::new();
    let mut seen = BTreeSet::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() != 5 {
            return Err(invalid_manifest(&path, "each row must contain five fields"));
        }
        let name = fields[0];
        if !NAMES.contains(&name) {
            return Err(invalid_manifest(&path, "unknown managed artifact"));
        }
        if !seen.insert(name.to_string()) {
            return Err(invalid_manifest(&path, "duplicate managed artifact"));
        }
        let included = parse_bool(fields[1])
            .ok_or_else(|| invalid_manifest(&path, "invalid included boolean"))?;
        let existed = parse_bool(fields[2])
            .ok_or_else(|| invalid_manifest(&path, "invalid existed boolean"))?;
        let candidate_hash = parse_hash(fields[3])
            .ok_or_else(|| invalid_manifest(&path, "invalid candidate hash"))?;
        let backup_hash =
            parse_hash(fields[4]).ok_or_else(|| invalid_manifest(&path, "invalid backup hash"))?;
        if included != candidate_hash.is_some() {
            return Err(invalid_manifest(
                &path,
                "candidate presence and hash disagree",
            ));
        }
        if existed != backup_hash.is_some() {
            return Err(invalid_manifest(&path, "backup presence and hash disagree"));
        }
        entries.push(ManifestEntry {
            name: name.to_string(),
            included,
            existed,
            candidate_hash,
            backup_hash,
        });
    }
    if seen.len() != NAMES.len() || NAMES.iter().any(|name| !seen.contains(*name)) {
        return Err(invalid_manifest(
            &path,
            "managed artifact rows are incomplete",
        ));
    }
    entries.sort_by_key(|entry| {
        NAMES
            .iter()
            .position(|name| *name == entry.name)
            .unwrap_or(NAMES.len())
    });
    Ok(entries)
}

fn verify_file(path: &Path, expected_hash: &str, label: &str) -> Result<(), Diagnostic> {
    let bytes = std::fs::read(path).map_err(|error| system_error(label, path, &error))?;
    if checksum_bytes(&bytes) == expected_hash {
        Ok(())
    } else {
        Err(Diagnostic::system_error_details(
            &format!("{label} checksum mismatch and recovery is refused"),
            vec![("path".to_string(), path.display().to_string())],
        ))
    }
}

fn verify_candidates(
    ctx: &impl TransactionContext,
    entries: &[ManifestEntry],
) -> Result<(), Diagnostic> {
    for entry in entries {
        let path = candidate_path(ctx, &entry.name);
        match &entry.candidate_hash {
            Some(hash) => verify_file(&path, hash, "staged candidate")?,
            None if path.exists() => {
                return Err(invalid_manifest(
                    &manifest_path(ctx),
                    "unexpected candidate file",
                ))
            }
            None => {}
        }
    }
    Ok(())
}

fn preflight_backups(
    ctx: &impl TransactionContext,
    entries: &[ManifestEntry],
) -> Result<(), Diagnostic> {
    for entry in entries {
        ensure_ownership_at(ctx, "backup-preflight-before-verification")?;
        let path = backup_path(ctx, &entry.name);
        match &entry.backup_hash {
            Some(hash) => verify_file(&path, hash, "transaction backup")?,
            None if path.exists() => {
                return Err(invalid_manifest(
                    &manifest_path(ctx),
                    "unexpected backup file",
                ))
            }
            None => {}
        }
        ensure_ownership_at(ctx, "backup-preflight-after-verification")?;
    }
    for entry in entries.iter().filter(|entry| entry.existed) {
        ensure_ownership_at(ctx, "backup-preflight-before-replacement")?;
        let replacement = replacement_path(ctx, "rollback", &entry.name);
        if replacement.exists() {
            std::fs::remove_file(&replacement).map_err(|error| {
                system_error("remove stale rollback replacement", &replacement, &error)
            })?;
        }
        std::fs::copy(backup_path(ctx, &entry.name), &replacement)
            .map_err(|error| system_error("prepare rollback replacement", &replacement, &error))?;
        verify_file(
            &replacement,
            entry.backup_hash.as_deref().unwrap_or_default(),
            "rollback replacement",
        )?;
        ensure_ownership_at(ctx, "backup-preflight-after-replacement")?;
    }
    Ok(())
}

fn replace_target(target: &Path, replacement: &Path, action: &str) -> Result<(), Diagnostic> {
    if target.exists() {
        std::fs::remove_file(target).map_err(|error| system_error(action, target, &error))?;
    }
    std::fs::rename(replacement, target).map_err(|error| system_error(action, target, &error))
}

fn publish_candidate(
    ctx: &impl TransactionContext,
    entry: &ManifestEntry,
) -> Result<(), Diagnostic> {
    let target = ctx.devdir().join(&entry.name);
    if entry.included {
        let replacement = replacement_path(ctx, "commit", &entry.name);
        if replacement.exists() {
            std::fs::remove_file(&replacement).map_err(|error| {
                system_error("remove stale commit replacement", &replacement, &error)
            })?;
        }
        std::fs::copy(candidate_path(ctx, &entry.name), &replacement)
            .map_err(|error| system_error("prepare commit replacement", &replacement, &error))?;
        replace_target(&target, &replacement, "publish managed artifact")
    } else if target.exists() {
        std::fs::remove_file(&target)
            .map_err(|error| system_error("remove managed artifact", &target, &error))
    } else {
        Ok(())
    }
}

fn restore_backups(
    ctx: &impl TransactionContext,
    entries: &[ManifestEntry],
    before_checkpoint: &'static str,
    after_checkpoint: &'static str,
) -> Result<(), Diagnostic> {
    for entry in entries {
        ensure_ownership_at(ctx, before_checkpoint)?;
        let target = ctx.devdir().join(&entry.name);
        if entry.existed {
            let replacement = replacement_path(ctx, "rollback", &entry.name);
            replace_target(&target, &replacement, "restore managed artifact")?;
        } else if target.exists() {
            std::fs::remove_file(&target)
                .map_err(|error| system_error("remove failed commit artifact", &target, &error))?;
        }
        ensure_ownership_at(ctx, after_checkpoint)?;
    }
    Ok(())
}

fn verify_persisted(
    ctx: &impl TransactionContext,
    entries: &[ManifestEntry],
) -> Result<(), Diagnostic> {
    for entry in entries {
        let target = ctx.devdir().join(&entry.name);
        match &entry.candidate_hash {
            Some(hash) => verify_file(&target, hash, "persisted artifact")?,
            None if target.exists() => {
                return Err(Diagnostic::system_error_details(
                    "removed managed artifact is still present",
                    vec![("path".to_string(), target.display().to_string())],
                ))
            }
            None => {}
        }
    }
    Ok(())
}

fn begin_cleanup(ctx: &impl TransactionContext) -> Result<(), Diagnostic> {
    #[cfg(test)]
    if should_fail("cleanup-marker") {
        let marker = cleanup_marker(ctx);
        return Err(system_error(
            "write transaction cleanup marker",
            &marker,
            &std::io::Error::other("injected cleanup marker failure"),
        ));
    }
    durable_write(&cleanup_marker(ctx), b"cleanup\n")?;
    finish_cleanup(ctx)
}

fn finish_cleanup(ctx: &impl TransactionContext) -> Result<(), Diagnostic> {
    let transaction = tx_dir(ctx);
    if transaction.exists() {
        std::fs::remove_dir_all(&transaction).map_err(|error| {
            system_error(
                "remove committed transaction bookkeeping",
                &transaction,
                &error,
            )
        })?;
    }
    for prefix in ["commit", "rollback"] {
        for name in NAMES {
            let replacement = replacement_path(ctx, prefix, name);
            if replacement.exists() {
                std::fs::remove_file(&replacement).map_err(|error| {
                    system_error(
                        "remove transaction replacement artifact",
                        &replacement,
                        &error,
                    )
                })?;
            }
        }
    }
    let marker = cleanup_marker(ctx);
    if marker.exists() {
        std::fs::remove_file(&marker)
            .map_err(|error| system_error("remove transaction cleanup marker", &marker, &error))?;
    }
    Ok(())
}

fn cleanup_committed(ctx: &impl TransactionContext) -> TransactionOutcome {
    let result = ensure_ownership_at(ctx, "before-cleanup")
        .and_then(|()| begin_cleanup(ctx))
        .and_then(|()| ensure_ownership_at(ctx, "after-cleanup"));
    match result {
        Ok(()) => TransactionOutcome::default(),
        Err(diag) => {
            let text = if recovery_pending(ctx) {
                "transaction committed and cleanup recovery remains pending"
            } else {
                "transaction committed before exclusive lock ownership was lost"
            };
            TransactionOutcome {
                diagnostics: vec![Diagnostic::system_warning_details(text, diag.details)],
            }
        }
    }
}

fn recovery_pending_outcome(diag: Diagnostic) -> TransactionOutcome {
    TransactionOutcome {
        diagnostics: vec![Diagnostic::system_warning_details(
            "transaction accepted and recovery remains pending",
            diag.details,
        )],
    }
}

fn finish_cleanup_owned(ctx: &impl TransactionContext) -> Result<(), Diagnostic> {
    ensure_ownership_at(ctx, "recovery-before-cleanup")?;
    finish_cleanup(ctx)?;
    ensure_ownership_at(ctx, "recovery-after-cleanup")
}

fn rollback(ctx: &impl TransactionContext, entries: &[ManifestEntry]) -> Result<(), Diagnostic> {
    ensure_ownership_at(ctx, "rollback-before-preflight")?;
    preflight_backups(ctx, entries)?;
    ensure_ownership_at(ctx, "rollback-after-preflight")?;
    ensure_ownership_at(ctx, "rollback-before-phase")?;
    durable_write(&phase_path(ctx), b"rolling-back\n")?;
    ensure_ownership_at(ctx, "rollback-after-phase")?;
    restore_backups(
        ctx,
        entries,
        "rollback-before-restoration",
        "rollback-after-restoration",
    )?;
    ensure_ownership_at(ctx, "rollback-before-cleanup")?;
    begin_cleanup(ctx)?;
    ensure_ownership_at(ctx, "rollback-after-cleanup")
}

fn complete_interrupted_commit(
    ctx: &impl TransactionContext,
    entries: &[ManifestEntry],
) -> Result<(), Diagnostic> {
    ensure_ownership_at(ctx, "recovery-before-validation")?;
    verify_candidates(ctx, entries)?;
    ensure_ownership_at(ctx, "recovery-after-validation")?;
    for entry in entries {
        ctx.ensure_exclusive_ownership()?;
        publish_candidate(ctx, entry)?;
    }
    ensure_ownership_at(ctx, "recovery-before-verification")?;
    verify_persisted(ctx, entries)?;
    ensure_ownership_at(ctx, "recovery-after-verification")?;
    durable_write(&phase_path(ctx), b"committed\n")?;
    ensure_ownership_at(ctx, "recovery-after-committed-phase")?;
    ensure_ownership_at(ctx, "recovery-before-cleanup")?;
    begin_cleanup(ctx)?;
    ensure_ownership_at(ctx, "recovery-after-cleanup")
}

pub(crate) fn recover(ctx: &impl CommandContext) -> Result<(), Diagnostic> {
    ensure_ownership_at(ctx, "recovery-entry")?;
    if cleanup_marker(ctx).exists() {
        return finish_cleanup_owned(ctx);
    }
    if !tx_dir(ctx).exists() {
        return Ok(());
    }
    let phase = std::fs::read_to_string(phase_path(ctx))
        .map_err(|error| system_error("read transaction phase", &phase_path(ctx), &error))?;
    match phase.trim() {
        "staging" => {
            ensure_ownership_at(ctx, "recovery-before-cleanup")?;
            begin_cleanup(ctx)?;
            ensure_ownership_at(ctx, "recovery-after-cleanup")
        }
        "committing" => {
            let entries = read_manifest(ctx)?;
            complete_interrupted_commit(ctx, &entries)
        }
        "rolling-back" => {
            let entries = read_manifest(ctx)?;
            ensure_ownership_at(ctx, "recovery-rollback-before-preflight")?;
            preflight_backups(ctx, &entries)?;
            ensure_ownership_at(ctx, "recovery-rollback-after-preflight")?;
            restore_backups(
                ctx,
                &entries,
                "recovery-rollback-before-restoration",
                "recovery-rollback-after-restoration",
            )?;
            ensure_ownership_at(ctx, "recovery-before-cleanup")?;
            begin_cleanup(ctx)?;
            ensure_ownership_at(ctx, "recovery-after-cleanup")
        }
        "committed" => {
            let entries = read_manifest(ctx)?;
            ensure_ownership_at(ctx, "recovery-before-validation")?;
            verify_candidates(ctx, &entries)?;
            ensure_ownership_at(ctx, "recovery-after-validation")?;
            verify_persisted(ctx, &entries)?;
            ensure_ownership_at(ctx, "recovery-after-verification")?;
            ensure_ownership_at(ctx, "recovery-before-cleanup")?;
            begin_cleanup(ctx)?;
            ensure_ownership_at(ctx, "recovery-after-cleanup")
        }
        _ => Err(Diagnostic::system_error_details(
            "transaction phase is invalid and recovery is refused",
            vec![("path".to_string(), phase_path(ctx).display().to_string())],
        )),
    }
}

pub(crate) fn commit(
    ctx: &impl CommandContext,
    intent: &MutationIntent,
    candidate: &ManagedCandidate,
) -> Result<TransactionOutcome, TransactionFailure> {
    commit_already_locked(ctx, intent, candidate, &DefaultCandidateValidationStrategy)
}

pub fn commit_with_strategy(
    ctx: &impl CommandContext,
    intent: &MutationIntent,
    candidate: &ManagedCandidate,
    validator: &dyn CandidateValidationStrategy,
) -> Result<TransactionOutcome, TransactionFailure> {
    if crate::session_lock::session_locks_enabled() {
        crate::session_lock::ensure_exclusive_ownership(ctx)?;
        return commit_already_locked(ctx, intent, candidate, validator);
    }
    crate::session_lock::with_session_locks_enabled(|| {
        let mut warnings = Vec::new();
        let hold = crate::session_lock::acquire_exclusive(ctx, &mut warnings)
            .map_err(|failure| TransactionFailure::new(failure.diag))?;
        let result = commit_already_locked(ctx, intent, candidate, validator);
        crate::session_lock::release_exclusive(hold);
        result.map(|mut outcome| {
            warnings.append(&mut outcome.diagnostics);
            outcome.diagnostics = warnings;
            outcome
        })
    })
}

fn commit_already_locked(
    ctx: &impl CommandContext,
    intent: &MutationIntent,
    candidate: &ManagedCandidate,
    validator: &dyn CandidateValidationStrategy,
) -> Result<TransactionOutcome, TransactionFailure> {
    recover(ctx)?;
    std::fs::create_dir_all(tx_dir(ctx))
        .map_err(|error| system_error("create transaction directory", &tx_dir(ctx), &error))?;
    durable_write(&phase_path(ctx), b"staging\n")?;
    let before = ManagedCandidate::from_context(ctx)?;
    for name in NAMES {
        if let Some(bytes) = candidate.files.get(name) {
            durable_write(&candidate_path(ctx, name), bytes)?;
        }
        if let Some(bytes) = before.files.get(name) {
            durable_write(&backup_path(ctx, name), bytes)?;
        }
    }
    durable_write(
        &manifest_path(ctx),
        encode_manifest(candidate, &before).as_bytes(),
    )?;
    let entries = read_manifest(ctx)?;
    verify_candidates(ctx, &entries)?;
    preflight_backups(ctx, &entries)?;
    let delta = deterministic_delta(&before, candidate);
    let staged_artifacts = staged_artifact_identities(candidate);
    let validation = ValidationContext {
        intent,
        before: &before,
        candidate,
        delta: &delta,
        staged_artifacts: &staged_artifacts,
    };
    ensure_ownership_at(ctx, "before-validation")?;
    let validation_result = validator.validate(&validation);
    ensure_ownership_at(ctx, "after-validation")?;
    if let Err(denial) = validation_result {
        ensure_ownership_at(ctx, "before-denial-cleanup")?;
        begin_cleanup(ctx)?;
        ensure_ownership_at(ctx, "after-denial-cleanup")?;
        return Err(denial);
    }
    durable_write(&phase_path(ctx), b"committing\n")?;
    for entry in &entries {
        if let Err(ownership) = ctx.ensure_exclusive_ownership() {
            return Ok(recovery_pending_outcome(ownership));
        }
        if let Err(failure) = publish_candidate(ctx, entry) {
            if let Err(recovery) = rollback(ctx, &entries) {
                return Err(Diagnostic::system_error_details(
                    "transaction commit and rollback both failed",
                    vec![
                        ("commit_error".to_string(), failure.issue),
                        ("rollback_error".to_string(), recovery.issue),
                    ],
                )
                .into());
            }
            return Err(failure.into());
        }
    }
    if let Err(ownership) = ensure_ownership_at(ctx, "before-verification") {
        return Ok(recovery_pending_outcome(ownership));
    }
    if let Err(failure) = verify_persisted(ctx, &entries) {
        if let Err(recovery) = rollback(ctx, &entries) {
            return Err(Diagnostic::system_error_details(
                "transaction commit and rollback both failed",
                vec![
                    ("commit_error".to_string(), failure.issue),
                    ("rollback_error".to_string(), recovery.issue),
                ],
            )
            .into());
        }
        return Err(failure.into());
    }
    if let Err(ownership) = ensure_ownership_at(ctx, "after-verification") {
        return Ok(recovery_pending_outcome(ownership));
    }
    if let Err(ownership) = ensure_ownership_at(ctx, "before-committed-phase") {
        return Ok(recovery_pending_outcome(ownership));
    }
    if let Err(failure) = durable_write(&phase_path(ctx), b"committed\n") {
        if let Err(recovery) = rollback(ctx, &entries) {
            return Err(Diagnostic::system_error_details(
                "transaction commit and rollback both failed",
                vec![
                    ("commit_error".to_string(), failure.issue),
                    ("rollback_error".to_string(), recovery.issue),
                ],
            )
            .into());
        }
        return Err(failure.into());
    }
    if let Err(ownership) = ensure_ownership_at(ctx, "after-committed-phase") {
        return Ok(recovery_pending_outcome(ownership));
    }
    Ok(cleanup_committed(ctx))
}

#[cfg(test)]
#[path = "tests/mod.rs"]
mod tests;
