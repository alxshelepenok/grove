use grove_core::{
    acquire_exclusive, acquire_exclusive_with_limit, acquire_shared, ensure_exclusive_ownership,
    release_exclusive, release_shared, run_cli, run_cli_session_locked, with_session_locks_enabled,
    CliCtx, Code, COMMAND_NAMES, SESSION_MUTATE_COMMANDS, SESSION_READ_COMMANDS,
};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn temp_root(tag: &str) -> PathBuf {
    static CTR: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = CTR.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let uniq = format!(
        "grove-locktest-{tag}-{}-{n}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    let dir = std::env::temp_dir().join(uniq);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn ctx_of(root: &Path) -> CliCtx {
    CliCtx::new(root.to_string_lossy().into_owned())
}

fn locks_dir(root: &Path) -> PathBuf {
    root.join(".grove").join("locks")
}

fn make_stale_exclusive(root: &Path, age_sec: u64) {
    let slot = locks_dir(root).join("exclusive");
    std::fs::create_dir_all(&slot).unwrap();
    let holder = slot.join("holder");
    std::fs::write(&holder, "99999\n2020-01-01T00:00:00Z\n").unwrap();
    let f = std::fs::OpenOptions::new()
        .write(true)
        .open(&holder)
        .unwrap();
    f.set_modified(SystemTime::now() - Duration::from_secs(age_sec))
        .unwrap();
}

struct EnvGuard {
    saved: Vec<(&'static str, Option<String>)>,
}

impl EnvGuard {
    fn set(home: &Path) -> EnvGuard {
        let saved = vec![
            ("GROVE_HOME", std::env::var("GROVE_HOME").ok()),
            ("GROVE_PROJECT", std::env::var("GROVE_PROJECT").ok()),
            ("GROVE_SESSION", std::env::var("GROVE_SESSION").ok()),
        ];
        std::env::set_var("GROVE_HOME", home);
        std::env::remove_var("GROVE_PROJECT");
        std::env::remove_var("GROVE_SESSION");
        EnvGuard { saved }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        for (k, v) in self.saved.drain(..) {
            match v {
                Some(val) => std::env::set_var(k, val),
                None => std::env::remove_var(k),
            }
        }
    }
}

fn args(cmd: &str, root: &Path) -> Vec<String> {
    vec![
        cmd.to_string(),
        format!("--root={}", root.to_string_lossy()),
    ]
}

#[test]
fn classification_covers_every_command_exactly_once() {
    for c in COMMAND_NAMES {
        let read = SESSION_READ_COMMANDS.contains(&c);
        let mutate = SESSION_MUTATE_COMMANDS.contains(&c);
        assert!(read ^ mutate, "command {c} must be in exactly one class");
    }
}

#[test]
fn run_cli_uses_and_releases_session_locks() {
    let _g = ENV_LOCK.lock().unwrap();
    let root = temp_root("nolock");
    let home = temp_root("nolock-home");
    let _env = EnvGuard::set(&home);
    let r = run_cli(&args("init", &root));
    assert_eq!(r.code, 0, "init failed: {}", r.err_rendered(false));
    let r = run_cli(&args("status", &root));
    assert_eq!(r.code, 0, "status failed: {}", r.err_rendered(false));
    assert!(locks_dir(&root).is_dir());
    assert!(!locks_dir(&root).join("exclusive").exists());
    let leftover: Vec<_> = std::fs::read_dir(locks_dir(&root).join("readers"))
        .unwrap()
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.path().is_dir())
        .collect();
    assert!(leftover.is_empty());
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn fresh_init_publishes_an_empty_journal_with_other_candidates() {
    let _guard = ENV_LOCK.lock().unwrap();
    let root = temp_root("init-journal");
    let home = temp_root("init-journal-home");
    let _env = EnvGuard::set(&home);
    let result = run_cli(&args("init", &root));
    assert_eq!(result.code, 0, "{}", result.err_rendered(false));
    let journal = root.join(".grove/journal.log");
    assert!(journal.is_file());
    assert_eq!(std::fs::read(journal).unwrap(), Vec::<u8>::new());
    std::fs::remove_dir_all(root).unwrap();
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn public_candidate_validation_strategy_can_deny_before_publication() {
    struct Deny;

    impl grove_core::transaction::CandidateValidationStrategy for Deny {
        fn validate(
            &self,
            context: &grove_core::transaction::ValidationContext<'_>,
        ) -> Result<(), grove_core::Diagnostic> {
            assert_eq!(context.intent().command(), "strategy-test");
            Err(grove_core::Diagnostic::error(
                grove_core::Code::Invariant,
                "candidate denied",
            ))
        }
    }

    let _guard = ENV_LOCK.lock().unwrap();
    let root = temp_root("validator-strategy");
    let home = temp_root("validator-strategy-home");
    let _env = EnvGuard::set(&home);
    assert_eq!(run_cli(&args("init", &root)).code, 0);
    let ctx = ctx_of(&root);
    let before = std::fs::read(ctx.lockpath()).unwrap();
    let mut candidate = grove_core::transaction::ManagedCandidate::from_current(&ctx).unwrap();
    candidate.set("state.lock", b"denied\n".to_vec());
    let intent = grove_core::transaction::MutationIntent::new("strategy-test", &ctx);
    let result = grove_core::transaction::commit_with_strategy(&ctx, &intent, &candidate, &Deny);
    assert!(result.is_err());
    assert_eq!(std::fs::read(ctx.lockpath()).unwrap(), before);
    assert!(!locks_dir(&root).join("exclusive").exists());
    assert!(!root.join(".grove/transaction").exists());
    std::fs::remove_dir_all(root).unwrap();
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn public_accepting_strategy_acquires_exclusive_ownership() {
    struct Accept;

    impl grove_core::transaction::CandidateValidationStrategy for Accept {
        fn validate(
            &self,
            context: &grove_core::transaction::ValidationContext<'_>,
        ) -> Result<(), grove_core::Diagnostic> {
            assert_eq!(context.intent().command(), "strategy-test");
            let ctx = CliCtx::new(context.intent().root().to_string());
            ensure_exclusive_ownership(&ctx)
        }
    }

    let _guard = ENV_LOCK.lock().unwrap();
    let root = temp_root("validator-strategy-accept");
    let home = temp_root("validator-strategy-accept-home");
    let _env = EnvGuard::set(&home);
    assert_eq!(run_cli(&args("init", &root)).code, 0);
    let ctx = ctx_of(&root);
    let mut candidate = grove_core::transaction::ManagedCandidate::from_current(&ctx).unwrap();
    candidate.set("state.lock", b"accepted\n".to_vec());
    let intent = grove_core::transaction::MutationIntent::new("strategy-test", &ctx);
    let outcome =
        grove_core::transaction::commit_with_strategy(&ctx, &intent, &candidate, &Accept).unwrap();
    assert!(outcome.diagnostics().is_empty());
    assert_eq!(std::fs::read(ctx.lockpath()).unwrap(), b"accepted\n");
    assert!(!locks_dir(&root).join("exclusive").exists());
    assert!(!root.join(".grove/transaction").exists());
    std::fs::remove_dir_all(root).unwrap();
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn rejected_mutation_preserves_all_managed_artifact_bytes() {
    let _guard = ENV_LOCK.lock().unwrap();
    let root = temp_root("rejected-bytes");
    let home = temp_root("rejected-bytes-home");
    let _env = EnvGuard::set(&home);
    assert_eq!(run_cli(&args("init", &root)).code, 0);
    let add = vec![
        "add".to_string(),
        "w".to_string(),
        "--title=Incomplete".to_string(),
        format!("--root={}", root.to_string_lossy()),
    ];
    assert_eq!(run_cli(&add).code, 0);
    let paths = [
        root.join(".grove/state.lock"),
        root.join(".grove/index.md"),
        root.join(".grove/journal.log"),
        root.join(".grove/glossary.md"),
    ];
    let before: Vec<Option<Vec<u8>>> = paths.iter().map(|path| std::fs::read(path).ok()).collect();
    let reject = vec![
        "set".to_string(),
        "W-01".to_string(),
        "status=progress".to_string(),
        format!("--root={}", root.to_string_lossy()),
    ];
    assert_ne!(run_cli(&reject).code, 0);
    let after: Vec<Option<Vec<u8>>> = paths.iter().map(|path| std::fs::read(path).ok()).collect();
    assert_eq!(after, before);
    std::fs::remove_dir_all(root).unwrap();
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn waiting_reader_recovers_transaction_created_before_lock_acquisition() {
    let _guard = ENV_LOCK.lock().unwrap();
    let root = temp_root("reader-recovery");
    let home = temp_root("reader-recovery-home");
    let _env = EnvGuard::set(&home);
    assert_eq!(run_cli(&args("init", &root)).code, 0);
    let ctx = ctx_of(&root);
    let mut warnings = Vec::new();
    let exclusive = acquire_exclusive(&ctx, &mut warnings).unwrap();
    let reader_root = root.clone();
    let reader = std::thread::spawn(move || run_cli(&args("status", &reader_root)));
    std::thread::sleep(Duration::from_millis(100));
    let transaction = root.join(".grove/transaction");
    std::fs::create_dir_all(&transaction).unwrap();
    std::fs::write(transaction.join("phase"), "staging\n").unwrap();
    release_exclusive(exclusive);
    let result = reader.join().unwrap();
    assert_eq!(result.code, 0, "{}", result.err_rendered(false));
    assert!(!transaction.exists());
    std::fs::remove_dir_all(root).unwrap();
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
#[ignore]
fn cross_process_lock_holder_process() {
    let Ok(root) = std::env::var("GROVE_LOCK_TEST_ROOT") else {
        return;
    };
    let root = PathBuf::from(root);
    let ctx = ctx_of(&root);
    let mut warnings = Vec::new();
    let hold = acquire_exclusive(&ctx, &mut warnings).unwrap();
    std::fs::write(root.join("holder-ready"), b"ready").unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !root.join("check-owner").exists() {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    let result = with_session_locks_enabled(|| ensure_exclusive_ownership(&ctx));
    assert!(result.is_err());
    release_exclusive(hold);
}

#[test]
fn expired_cross_process_owner_is_fenced_before_mutation() {
    let _guard = ENV_LOCK.lock().unwrap();
    let root = temp_root("cross-process-expiry");
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--ignored",
            "--exact",
            "cross_process_lock_holder_process",
            "--nocapture",
        ])
        .env("GROVE_LOCK_TEST_ROOT", &root)
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !root.join("holder-ready").exists() {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    let holder = locks_dir(&root).join("exclusive").join("holder");
    std::fs::File::options()
        .write(true)
        .open(&holder)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(120))
        .unwrap();
    let ctx = ctx_of(&root);
    let mut warnings = Vec::new();
    let replacement = acquire_exclusive_with_limit(&ctx, &mut warnings, 20).unwrap();
    std::fs::write(root.join("check-owner"), b"check").unwrap();
    assert!(child.wait().unwrap().success());
    release_exclusive(replacement);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn locked_cli_acquires_and_releases() {
    let _g = ENV_LOCK.lock().unwrap();
    let root = temp_root("locked");
    let home = temp_root("locked-home");
    let _env = EnvGuard::set(&home);
    let r = run_cli_session_locked(&args("init", &root));
    assert_eq!(r.code, 0, "init failed: {}", r.err_rendered(false));
    assert!(locks_dir(&root).is_dir(), "locks root should exist");
    assert!(
        locks_dir(&root).join("readers").is_dir(),
        "readers parent should exist"
    );
    assert!(
        !locks_dir(&root).join("exclusive").exists(),
        "exclusive slot must be released after init"
    );
    let r = run_cli_session_locked(&args("status", &root));
    assert_eq!(r.code, 0, "status failed: {}", r.err_rendered(false));
    let leftover: Vec<_> = std::fs::read_dir(locks_dir(&root).join("readers"))
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_dir())
        .collect();
    assert!(leftover.is_empty(), "reader slots must be released");
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn exclusive_blocks_shared_until_release() {
    let root = temp_root("excl");
    let ctx = ctx_of(&root);
    let mut warn = Vec::new();
    let h = acquire_exclusive(&ctx, &mut warn).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let root2 = root.clone();
    let th = std::thread::spawn(move || {
        let ctx2 = ctx_of(&root2);
        let mut w2 = Vec::new();
        let hold = acquire_shared(&ctx2, &mut w2).unwrap();
        tx.send(()).unwrap();
        hold
    });
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        rx.try_recv().is_err(),
        "shared must wait while exclusive held"
    );
    release_exclusive(h);
    let _shared = th.join().unwrap();
    rx.recv().unwrap();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn shared_blocks_exclusive_until_release() {
    let root = temp_root("shrd");
    let ctx = ctx_of(&root);
    let mut warn = Vec::new();
    let h = acquire_shared(&ctx, &mut warn).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let root2 = root.clone();
    let th = std::thread::spawn(move || {
        let ctx2 = ctx_of(&root2);
        let mut w2 = Vec::new();
        let hold = acquire_exclusive(&ctx2, &mut w2).unwrap();
        tx.send(()).unwrap();
        hold
    });
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        rx.try_recv().is_err(),
        "exclusive must wait while shared held"
    );
    release_shared(h);
    let _excl = th.join().unwrap();
    rx.recv().unwrap();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn stale_exclusive_is_broken_with_warning() {
    let root = temp_root("stale");
    make_stale_exclusive(&root, 120);
    let ctx = ctx_of(&root);
    let mut warn = Vec::new();
    let h = acquire_shared(&ctx, &mut warn).unwrap();
    assert!(
        warn.iter()
            .any(|m| m.code == Code::System
                && m.text.contains("broke a stale exclusive session lock")),
        "expected stale-break warning, got {warn:?}"
    );
    release_shared(h);

    make_stale_exclusive(&root, 120);
    let mut quiet_ctx = ctx_of(&root);
    quiet_ctx.quiet = true;
    let mut warn2 = Vec::new();
    let h2 = acquire_shared(&quiet_ctx, &mut warn2).unwrap();
    assert!(warn2.is_empty(), "quiet must suppress warnings: {warn2:?}");
    release_shared(h2);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn timeout_messages_match_julia() {
    let root = temp_root("tmo");
    let ctx = ctx_of(&root);
    let mut warn = Vec::new();
    let h = acquire_exclusive(&ctx, &mut warn).unwrap();
    let mut w2 = Vec::new();
    let err = grove_core::acquire_shared_with_limit(&ctx, &mut w2, 3).unwrap_err();
    assert_eq!(err.diag.code, Code::System);
    assert_eq!(
        err.diag.text,
        "timed out waiting for the shared session lock, try again later"
    );
    let mut w3 = Vec::new();
    let err2 = grove_core::acquire_exclusive_with_limit(&ctx, &mut w3, 3).unwrap_err();
    assert_eq!(err2.diag.code, Code::System);
    assert_eq!(
        err2.diag.text,
        "timed out waiting for the exclusive session lock, try again later"
    );
    release_exclusive(h);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn legacy_locks_dir_is_migrated() {
    let root = temp_root("legacy");
    let legacy = root.join(".grove.locks");
    std::fs::create_dir_all(&legacy).unwrap();
    std::fs::write(legacy.join("marker"), "x").unwrap();
    let ctx = ctx_of(&root);
    let mut warn = Vec::new();
    let h = acquire_exclusive(&ctx, &mut warn).unwrap();
    assert!(
        locks_dir(&root).join("marker").is_file(),
        "legacy .grove.locks must move under .grove/locks"
    );
    assert!(!legacy.exists());
    release_exclusive(h);
    let _ = std::fs::remove_dir_all(&root);
}
