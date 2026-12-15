use fs2::FileExt;
use grove_core::{
    acquire_exclusive, acquire_exclusive_with_limit, acquire_shared, acquire_shared_with_limit,
    ensure_exclusive_ownership, ensure_shared_ownership, release_exclusive, release_shared,
    run_cli, run_cli_session_locked, with_session_locks_enabled, CliCtx, Code, COMMAND_NAMES,
    SESSION_MUTATE_COMMANDS, SESSION_READ_COMMANDS,
};
use std::path::{Path, PathBuf};
use std::process::{Child, ExitStatus};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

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

fn wait_until(phase: &str, timeout: Duration, predicate: impl Fn() -> bool) {
    let deadline = Instant::now() + timeout;
    while !predicate() {
        assert!(Instant::now() < deadline, "timed out waiting for {phase}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

struct TestProcess {
    child: Option<Child>,
    root: PathBuf,
}

impl TestProcess {
    fn spawn(command: &mut std::process::Command, root: &Path) -> Self {
        Self {
            child: Some(command.spawn().unwrap()),
            root: root.to_path_buf(),
        }
    }

    fn terminate_and_reap(&mut self, phase: &str) -> ExitStatus {
        let child = self.child.as_mut().unwrap();
        let _ = child.kill();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                self.child.take();
                return status;
            }
            if Instant::now() >= deadline {
                eprintln!("failed to reap child process during {phase}");
                std::process::abort();
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn finish(&mut self, phase: &str) -> ExitStatus {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let child = self.child.as_mut().unwrap();
            if let Some(status) = child.try_wait().unwrap() {
                self.child.take();
                return status;
            }
            if Instant::now() >= deadline {
                let status = self.terminate_and_reap(phase);
                panic!("timed out waiting for {phase}; terminated child with {status}");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for TestProcess {
    fn drop(&mut self) {
        if self.child.is_some() {
            let _ = self.terminate_and_reap("test process cleanup");
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn acquire_advisory_lock(file: &std::fs::File, phase: &str) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match FileExt::try_lock_exclusive(file) {
            Ok(()) => return,
            Err(error)
                if error.kind() == std::io::ErrorKind::WouldBlock
                    || error.raw_os_error() == fs2::lock_contended_error().raw_os_error() =>
            {
                assert!(Instant::now() < deadline, "timed out waiting for {phase}");
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => panic!("failed to acquire {phase}: {error}"),
        }
    }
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
        ) -> Result<(), grove_core::transaction::TransactionFailure> {
            assert_eq!(context.intent().command(), "strategy-test");
            Err(
                grove_core::Diagnostic::error(grove_core::Code::Invariant, "candidate denied")
                    .into(),
            )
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
        ) -> Result<(), grove_core::transaction::TransactionFailure> {
            assert_eq!(context.intent().command(), "strategy-test");
            let ctx = CliCtx::new(context.intent().root().to_string());
            ensure_exclusive_ownership(&ctx).map_err(Into::into)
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
fn contended_reader_preserves_transaction_until_release_then_recovers() {
    let _guard = ENV_LOCK.lock().unwrap();
    let root = temp_root("reader-recovery");
    let home = temp_root("reader-recovery-home");
    let _env = EnvGuard::set(&home);
    assert_eq!(run_cli(&args("init", &root)).code, 0);
    let ctx = ctx_of(&root);
    let mut warnings = Vec::new();
    let exclusive = acquire_exclusive(&ctx, &mut warnings).unwrap();
    let transaction = root.join(".grove/transaction");
    std::fs::create_dir_all(&transaction).unwrap();
    std::fs::write(transaction.join("phase"), "staging\n").unwrap();
    let holder = locks_dir(&root).join("exclusive/holder");
    let holder_before = std::fs::read(&holder).unwrap();
    let mut reader_warnings = Vec::new();
    let failure = acquire_shared_with_limit(&ctx, &mut reader_warnings, 3).unwrap_err();
    assert_eq!(
        failure.diag.issue,
        "timed out waiting for the shared session lock, try again later"
    );
    assert_eq!(std::fs::read(&holder).unwrap(), holder_before);
    assert_eq!(
        std::fs::read(transaction.join("phase")).unwrap(),
        b"staging\n"
    );
    release_exclusive(exclusive);
    let result = run_cli(&args("status", &root));
    assert_eq!(result.code, 0, "{}", result.err_rendered(false));
    assert!(!transaction.exists());
    std::fs::remove_dir_all(root).unwrap();
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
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
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for replacement owner check"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let holder = locks_dir(&root).join("exclusive/holder");
    let replacement_before = std::fs::read(&holder).unwrap();
    let failure = with_session_locks_enabled(|| ensure_exclusive_ownership(&ctx)).unwrap_err();
    assert_eq!(failure.issue, "exclusive session lock ownership was lost");
    assert_eq!(std::fs::read(&holder).unwrap(), replacement_before);
    release_exclusive(hold);
    assert_eq!(std::fs::read(holder).unwrap(), replacement_before);
}

#[test]
fn waiting_writer_process() {
    let Ok(root) = std::env::var("GROVE_WAITING_WRITER_ROOT") else {
        return;
    };
    let root = PathBuf::from(root);
    let ctx = ctx_of(&root);
    let mut warnings = Vec::new();
    let hold = acquire_exclusive(&ctx, &mut warnings).unwrap();
    std::fs::write(root.join("writer-publication"), b"published").unwrap();
    release_exclusive(hold);
}

#[test]
fn renewing_shared_holder_process() {
    let Ok(root) = std::env::var("GROVE_RENEWING_READER_ROOT") else {
        return;
    };
    let root = PathBuf::from(root);
    let ctx = ctx_of(&root);
    let mut warnings = Vec::new();
    let hold = acquire_shared(&ctx, &mut warnings).unwrap();
    std::fs::write(root.join("reader-ready"), b"ready").unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while !root.join("release-reader").exists() {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting to release renewing reader"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let result = with_session_locks_enabled(|| ensure_shared_ownership(&ctx));
    assert!(result.is_ok());
    release_shared(hold);
}

#[test]
fn advisory_lock_holder_process() {
    let Ok(root) = std::env::var("GROVE_ADVISORY_LOCK_ROOT") else {
        return;
    };
    let root = PathBuf::from(root);
    let locks = locks_dir(&root);
    std::fs::create_dir_all(&locks).unwrap();
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(locks.join(".lease-mutation.lock"))
        .unwrap();
    acquire_advisory_lock(&file, "advisory fixture lock");
    std::fs::write(root.join("advisory-ready"), b"ready").unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !root.join("release-advisory").exists() {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting to release advisory fixture"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    FileExt::unlock(&file).unwrap();
}

#[test]
fn cross_process_advisory_contention_returns_system_failure_within_bound() {
    let root = temp_root("cross-process-advisory");
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", "advisory_lock_holder_process", "--nocapture"])
        .env("GROVE_ADVISORY_LOCK_ROOT", &root);
    let mut child = TestProcess::spawn(&mut command, &root);
    wait_until("advisory lock holder", Duration::from_secs(5), || {
        root.join("advisory-ready").is_file()
    });
    assert!(root.join("advisory-ready").is_file());
    let started = std::time::Instant::now();
    let mut warnings = Vec::new();
    let failure = acquire_shared_with_limit(&ctx_of(&root), &mut warnings, 1).unwrap_err();
    assert!(started.elapsed() < Duration::from_millis(500));
    assert_eq!(
        failure.diag.issue,
        "session lease mutation lock could not be acquired"
    );
    assert!(failure
        .diag
        .details
        .iter()
        .any(|(key, value)| key == "reason" && value.contains("contended")));
    assert!(locks_dir(&root)
        .join("readers")
        .read_dir()
        .unwrap()
        .next()
        .is_none());
    std::fs::write(root.join("release-advisory"), b"release").unwrap();
    assert!(child.finish("advisory lock holder exit").success());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn renewed_cross_process_reader_is_not_pruned() {
    let root = temp_root("renewed-cross-process-reader");
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", "renewing_shared_holder_process", "--nocapture"])
        .env("GROVE_RENEWING_READER_ROOT", &root);
    let mut child = TestProcess::spawn(&mut command, &root);
    wait_until("renewing shared holder", Duration::from_secs(10), || {
        root.join("reader-ready").is_file()
    });
    assert!(root.join("reader-ready").is_file());
    let reader = std::fs::read_dir(locks_dir(&root).join("readers"))
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.is_dir())
        .unwrap();
    let holder = reader.join("holder");
    std::fs::OpenOptions::new()
        .write(true)
        .open(&holder)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(120))
        .unwrap();
    wait_until("shared holder renewal", Duration::from_secs(15), || {
        std::fs::metadata(&holder)
            .and_then(|metadata| metadata.modified())
            .map(|modified| modified >= SystemTime::now() - Duration::from_secs(5))
            .unwrap_or(false)
    });
    assert!(
        std::fs::metadata(&holder).unwrap().modified().unwrap()
            >= SystemTime::now() - Duration::from_secs(5)
    );
    let ctx = ctx_of(&root);
    let mut warnings = Vec::new();
    let failure = acquire_exclusive_with_limit(&ctx, &mut warnings, 10).unwrap_err();
    assert_eq!(
        failure.diag.issue,
        "timed out waiting for the exclusive session lock, try again later"
    );
    assert!(reader.is_dir());
    assert!(holder.is_file());
    std::fs::write(root.join("release-reader"), b"release").unwrap();
    assert!(child.finish("renewing shared holder exit").success());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn terminated_reserved_writer_is_recovered_by_stale_pruning() {
    let root = temp_root("terminated-reserved-writer");
    let ctx = ctx_of(&root);
    let mut reader_warnings = Vec::new();
    let reader = acquire_shared(&ctx, &mut reader_warnings).unwrap();
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", "waiting_writer_process", "--nocapture"])
        .env("GROVE_WAITING_WRITER_ROOT", &root);
    let mut child = TestProcess::spawn(&mut command, &root);
    let holder = locks_dir(&root).join("exclusive").join("holder");
    wait_until("reserved writer holder", Duration::from_secs(10), || {
        holder.is_file()
    });
    assert!(holder.is_file());
    assert!(!root.join("writer-publication").exists());
    let status = child.terminate_and_reap("terminated reserved writer");
    assert!(!status.success());
    assert!(holder.is_file());
    release_shared(reader);

    std::fs::OpenOptions::new()
        .write(true)
        .open(&holder)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(120))
        .unwrap();
    let mut recovery_warnings = Vec::new();
    let recovered = acquire_shared(&ctx, &mut recovery_warnings).unwrap();
    assert!(recovery_warnings.iter().any(|diagnostic| {
        diagnostic.code == Code::System
            && diagnostic.issue == "broke a stale exclusive session lock"
    }));
    assert!(!locks_dir(&root).join("exclusive").exists());
    assert!(!root.join("writer-publication").exists());
    release_shared(recovered);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn expired_cross_process_owner_is_fenced_before_mutation() {
    let _guard = ENV_LOCK.lock().unwrap();
    let root = temp_root("cross-process-expiry");
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "cross_process_lock_holder_process",
            "--nocapture",
        ])
        .env("GROVE_LOCK_TEST_ROOT", &root);
    let mut child = TestProcess::spawn(&mut command, &root);
    wait_until("cross-process lock holder", Duration::from_secs(10), || {
        root.join("holder-ready").is_file()
    });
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
    let replacement_holder = std::fs::read(&holder).unwrap();
    std::fs::write(root.join("check-owner"), b"check").unwrap();
    assert!(child.finish("expired cross-process owner exit").success());
    assert_eq!(std::fs::read(&holder).unwrap(), replacement_holder);
    release_exclusive(replacement);
    assert!(!locks_dir(&root).join("exclusive").exists());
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
    let holder = locks_dir(&root).join("exclusive/holder");
    let holder_before = std::fs::read(&holder).unwrap();
    let mut contended_warnings = Vec::new();
    let failure = acquire_shared_with_limit(&ctx, &mut contended_warnings, 3).unwrap_err();
    assert_eq!(
        failure.diag.issue,
        "timed out waiting for the shared session lock, try again later"
    );
    assert_eq!(std::fs::read(&holder).unwrap(), holder_before);
    assert!(locks_dir(&root)
        .join("readers")
        .read_dir()
        .unwrap()
        .next()
        .is_none());
    release_exclusive(h);
    let mut acquired_warnings = Vec::new();
    let shared = acquire_shared_with_limit(&ctx, &mut acquired_warnings, 3).unwrap();
    assert_eq!(
        locks_dir(&root)
            .join("readers")
            .read_dir()
            .unwrap()
            .flatten()
            .filter(|entry| entry.path().is_dir())
            .count(),
        1
    );
    release_shared(shared);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn shared_blocks_exclusive_until_release() {
    let root = temp_root("shrd");
    let ctx = ctx_of(&root);
    let mut warn = Vec::new();
    let h = acquire_shared(&ctx, &mut warn).unwrap();
    let readers = locks_dir(&root).join("readers");
    let reader = readers
        .read_dir()
        .unwrap()
        .flatten()
        .find(|entry| entry.path().is_dir())
        .unwrap()
        .path();
    let reader_before = std::fs::read(reader.join("holder")).unwrap();
    let mut contended_warnings = Vec::new();
    let failure = acquire_exclusive_with_limit(&ctx, &mut contended_warnings, 3).unwrap_err();
    assert_eq!(
        failure.diag.issue,
        "timed out waiting for the exclusive session lock, try again later"
    );
    assert_eq!(std::fs::read(reader.join("holder")).unwrap(), reader_before);
    assert!(!locks_dir(&root).join("exclusive").exists());
    release_shared(h);
    let mut acquired_warnings = Vec::new();
    let exclusive = acquire_exclusive_with_limit(&ctx, &mut acquired_warnings, 3).unwrap();
    assert!(locks_dir(&root).join("exclusive/holder").is_file());
    release_exclusive(exclusive);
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
                && m.issue.contains("broke a stale exclusive session lock")),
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
        err.diag.issue,
        "timed out waiting for the shared session lock, try again later"
    );
    let mut w3 = Vec::new();
    let err2 = grove_core::acquire_exclusive_with_limit(&ctx, &mut w3, 3).unwrap_err();
    assert_eq!(err2.diag.code, Code::System);
    assert_eq!(
        err2.diag.issue,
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
