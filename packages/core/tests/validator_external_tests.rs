use grove_core::Code;
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

static ENVIRONMENT: Mutex<()> = Mutex::new(());
static DIRECTORY_SEQUENCE: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static ACTIVE_HELPER_DIRECTORY: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

struct HelperCleanup {
    directory: PathBuf,
}

impl HelperCleanup {
    fn new() -> Self {
        let directory = unique_directory("validator-test-helper");
        ACTIVE_HELPER_DIRECTORY.with(|active| {
            assert!(active.borrow().is_none());
            *active.borrow_mut() = Some(directory.clone());
        });
        Self { directory }
    }
}

impl Drop for HelperCleanup {
    fn drop(&mut self) {
        ACTIVE_HELPER_DIRECTORY.with(|active| {
            let current = active.borrow_mut().take();
            assert_eq!(current.as_ref(), Some(&self.directory));
        });
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

struct TestDirectory {
    path: PathBuf,
}

impl std::ops::Deref for TestDirectory {
    type Target = Path;

    fn deref(&self) -> &Self::Target {
        &self.path
    }
}

impl AsRef<Path> for TestDirectory {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

struct Environment {
    home: Option<std::ffi::OsString>,
    project: Option<std::ffi::OsString>,
}

impl Environment {
    fn set(home: &Path) -> Self {
        let saved = Self {
            home: std::env::var_os("GROVE_HOME"),
            project: std::env::var_os("GROVE_PROJECT"),
        };
        std::env::set_var("GROVE_HOME", home);
        std::env::remove_var("GROVE_PROJECT");
        saved
    }
}

impl Drop for Environment {
    fn drop(&mut self) {
        match self.home.take() {
            Some(value) => std::env::set_var("GROVE_HOME", value),
            None => std::env::remove_var("GROVE_HOME"),
        }
        match self.project.take() {
            Some(value) => std::env::set_var("GROVE_PROJECT", value),
            None => std::env::remove_var("GROVE_PROJECT"),
        }
    }
}

struct TestDiagnostic {
    code: Code,
}

struct TestResult {
    code: i32,
    diags: Vec<TestDiagnostic>,
    stderr: String,
}

impl TestResult {
    fn err_rendered(&self, _: bool) -> String {
        self.stderr.clone()
    }
}

fn run_cli(arguments: &[String]) -> TestResult {
    let output = Command::new(env!("CARGO_BIN_EXE_grove"))
        .args(arguments)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let diagnostic = if stderr.contains(" INVARIANT ") {
        Some(TestDiagnostic {
            code: Code::Invariant,
        })
    } else if stderr.contains(" SYSTEM ") {
        Some(TestDiagnostic { code: Code::System })
    } else {
        None
    };
    TestResult {
        code: output.status.code().unwrap_or(1),
        diags: diagnostic.into_iter().collect(),
        stderr,
    }
}

fn temp_path(label: &str) -> TestDirectory {
    let path = unique_directory(&format!("grove validator {label}"));
    TestDirectory { path }
}

fn unique_directory(label: &str) -> PathBuf {
    loop {
        let sequence = DIRECTORY_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("{label}-{}-{sequence}", std::process::id()));
        match std::fs::create_dir(&path) {
            Ok(()) => return path,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => panic!("could not create test directory: {error}"),
        }
    }
}

fn helper_directory() -> PathBuf {
    ACTIVE_HELPER_DIRECTORY.with(|active| {
        active
            .borrow()
            .clone()
            .expect("helper cleanup guard is not active")
    })
}

fn helper() -> PathBuf {
    let directory = helper_directory();
    let executable = directory.join(if cfg!(windows) {
        "validator helper.exe"
    } else {
        "validator helper"
    });
    if !executable.is_file() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/external_validator_helper.rs");
        let status = Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
            .arg(source)
            .arg("-o")
            .arg(&executable)
            .status()
            .unwrap();
        assert!(status.success());
    }
    executable
}

#[cfg(unix)]
fn assert_pid_disappears(pid: i32) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while unsafe { libc::kill(pid, 0) } == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_ne!(unsafe { libc::kill(pid, 0) }, 0, "{pid}");
}

fn quoted(value: &Path) -> String {
    value.to_string_lossy().replace('\\', "\\\\")
}

fn config(mode: &str, extra: &str) -> String {
    format!(
        "[[validators]]\nname = \"fixture\"\ncommand = [\"{}\", \"{mode}\"]\ntimeout_ms = 200\nmax_stdout_bytes = 4096\nmax_stderr_bytes = 4096\nmax_diagnostics = 2\nmax_diagnostic_bytes = 32\n{extra}",
        quoted(&helper())
    )
}

fn args(command: &str, root: &Path) -> Vec<String> {
    vec![
        command.to_string(),
        format!("--root={}", root.to_string_lossy()),
    ]
}

fn artifacts(root: &Path) -> Vec<Option<Vec<u8>>> {
    ["state.lock", "index.md", "journal.log", "glossary.md"]
        .iter()
        .map(|name| std::fs::read(root.join(".grove").join(name)).ok())
        .collect()
}

fn artifact_hash(bytes: &Option<Vec<u8>>) -> String {
    bytes
        .as_ref()
        .map(|value| {
            format!(
                "\"{}\"",
                Sha256::digest(value)
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>()
            )
        })
        .unwrap_or_else(|| "null".to_string())
}

fn artifact_entry(name: &str, bytes: &Option<Vec<u8>>) -> String {
    match bytes {
        Some(value) => format!(
            "{{\"name\":\"{name}\",\"present\":true,\"sha256\":{},\"bytes\":{}}}",
            artifact_hash(bytes),
            serde_json::to_string(value).unwrap()
        ),
        None => format!("{{\"name\":\"{name}\",\"present\":false,\"sha256\":null,\"bytes\":null}}"),
    }
}

fn exact_request(
    command: &str,
    root: &Path,
    before: &[Option<Vec<u8>>],
    candidate: &[Option<Vec<u8>>],
) -> Vec<u8> {
    let names = ["state.lock", "index.md", "journal.log", "glossary.md"];
    let before_json = names
        .iter()
        .zip(before)
        .map(|(name, bytes)| artifact_entry(name, bytes))
        .collect::<Vec<_>>()
        .join(",");
    let candidate_json = names
        .iter()
        .zip(candidate)
        .map(|(name, bytes)| artifact_entry(name, bytes))
        .collect::<Vec<_>>()
        .join(",");
    let delta = names
        .iter()
        .enumerate()
        .map(|(index, name)| {
            format!(
                "{{\"name\":\"{name}\",\"before_sha256\":{},\"candidate_sha256\":{}}}",
                artifact_hash(&before[index]),
                artifact_hash(&candidate[index])
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let staged = names
        .iter()
        .zip(candidate)
        .filter_map(|(name, bytes)| bytes.as_ref().map(|_| *name))
        .collect::<Vec<_>>();
    format!(
        "{{\"protocol\":\"grove-candidate-validation-v1\",\"intent\":{{\"command\":{},\"root\":{}}},\"before\":[{before_json}],\"candidate\":[{candidate_json}],\"delta\":[{delta}],\"staged_artifacts\":{}}}\n",
        serde_json::to_string(command).unwrap(),
        serde_json::to_string(&grove_core::abspath(&root.to_string_lossy())).unwrap(),
        serde_json::to_string(&staged).unwrap()
    )
    .into_bytes()
}

fn assert_refused_without_changes(root: &Path, result: TestResult, before: &[Option<Vec<u8>>]) {
    assert_ne!(result.code, 0);
    assert_eq!(artifacts(root), before);
    assert!(!root.join(".grove/transaction").exists());
    assert!(!root.join(".grove/transaction-cleanup").exists());
    assert_eq!(result.diags[0].code, Code::System);
}

fn initialized(home: &Path, root: &Path) {
    let config_path = home.join("validators.toml");
    let saved = std::fs::read(&config_path).ok();
    let _ = std::fs::remove_file(&config_path);
    assert_eq!(run_cli(&args("init", root)).code, 0);
    if let Some(bytes) = saved {
        std::fs::write(config_path, bytes).unwrap();
    }
}

fn run_ok(root: &Path, command: &[&str]) {
    let mut arguments = command
        .iter()
        .map(|value| (*value).to_string())
        .collect::<Vec<_>>();
    arguments.push(format!("--root={}", root.display()));
    let result = run_cli(&arguments);
    assert_eq!(result.code, 0, "{}", result.err_rendered(false));
}

#[test]
fn helper_directories_are_collision_free_under_concurrency() {
    let workers = 8;
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(workers + 1));
    let (sender, receiver) = std::sync::mpsc::channel();
    let handles = (0..workers)
        .map(|_| {
            let barrier = barrier.clone();
            let sender = sender.clone();
            std::thread::spawn(move || {
                let cleanup = HelperCleanup::new();
                let directory = cleanup.directory.clone();
                assert!(helper().is_file());
                sender.send(directory).unwrap();
                barrier.wait();
                drop(cleanup);
            })
        })
        .collect::<Vec<_>>();
    drop(sender);
    let directories = (0..workers)
        .map(|_| receiver.recv().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(directories.len(), workers);
    assert_eq!(
        directories
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        workers
    );
    assert!(directories.iter().all(|directory| directory.is_dir()));
    barrier.wait();
    for handle in handles {
        handle.join().unwrap();
    }
    assert!(directories.iter().all(|directory| !directory.exists()));
}

#[test]
fn rejected_toml_shapes_preserve_init_absence_and_initialized_bytes() {
    let _helper_cleanup = HelperCleanup::new();
    let _lock = ENVIRONMENT
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let home = temp_path("toml home");
    let _environment = Environment::set(&home);
    let shapes = [
        "validators = 1\n",
        "validators = \"value\"\n",
        "validators = { name = \"x\", command = [\"x\"] }\n",
        "validators = [{ name = \"x\", command = [\"x\"] }]\n",
        "[validators]\nname = \"x\"\ncommand = [\"x\"]\n",
        "[validators.one]\nname = \"x\"\ncommand = [\"x\"]\n",
        "[[\"validators\"]]\nname = \"x\"\ncommand = [\"x\"]\n",
        "[['validators']]\nname = \"x\"\ncommand = [\"x\"]\n",
        "[[root.validators]]\nname = \"x\"\ncommand = [\"x\"]\n",
    ];
    for (index, shape) in shapes.iter().enumerate() {
        std::fs::write(home.join("validators.toml"), shape).unwrap();
        let fresh = temp_path(&format!("shape fresh {index}"));
        let before = artifacts(&fresh);
        assert_refused_without_changes(&fresh, run_cli(&args("init", &fresh)), &before);
        let root = temp_path(&format!("shape existing {index}"));
        initialized(&home, &root);
        std::fs::write(home.join("validators.toml"), shape).unwrap();
        let before = artifacts(&root);
        assert_refused_without_changes(&root, run_cli(&args("render", &root)), &before);
    }
}

#[test]
fn runner_and_protocol_failures_are_atomic_and_bounded() {
    let _helper_cleanup = HelperCleanup::new();
    let _lock = ENVIRONMENT
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let home = temp_path("failure home");
    let root = temp_path("failure project");
    let _environment = Environment::set(&home);
    initialized(&home, &root);
    let modes = [
        "nonzero",
        "invalid-utf8",
        "empty",
        "malformed",
        "multiple",
        "duplicate",
        "unknown-field",
        "bad-protocol",
        "bad-decision",
        "timeout",
        "stdout-flood",
        "stderr-flood",
        "descendant-timeout",
        "descendant-stdout",
        "descendant-stderr",
        "diagnostic-flood",
        "diagnostic-large",
        "diagnostic-unknown",
        "diagnostic-bad-details",
        "allow-diagnostics",
        "deny-empty",
    ];
    for mode in modes {
        std::fs::write(home.join("validators.toml"), config(mode, "")).unwrap();
        let before = artifacts(&root);
        let started = Instant::now();
        assert_refused_without_changes(&root, run_cli(&args("render", &root)), &before);
        assert!(started.elapsed() < Duration::from_secs(3), "{mode}");
    }
    std::fs::write(
        home.join("validators.toml"),
        "[[validators]]\nname=\"missing\"\ncommand=[\"grove-validator-that-does-not-exist\"]\n",
    )
    .unwrap();
    let before = artifacts(&root);
    assert_refused_without_changes(&root, run_cli(&args("render", &root)), &before);
}

#[cfg(unix)]
#[test]
fn process_group_descendants_are_terminated_after_timeout_and_output_overflow() {
    let _helper_cleanup = HelperCleanup::new();
    let _lock = ENVIRONMENT
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let home = temp_path("process group home");
    let root = temp_path("process group project");
    let _environment = Environment::set(&home);
    initialized(&home, &root);
    for mode in ["group-timeout", "group-stdout"] {
        let pid_path = home.join(format!("{mode}.pid"));
        let configuration = format!(
            "[[validators]]\nname=\"process-group\"\ncommand=[\"{}\",\"{mode}\",\"{}\"]\ntimeout_ms=200\nmax_stdout_bytes=4096\nmax_stderr_bytes=4096\n",
            quoted(&helper()),
            quoted(&pid_path)
        );
        std::fs::write(home.join("validators.toml"), configuration).unwrap();
        let before = artifacts(&root);
        assert_refused_without_changes(&root, run_cli(&args("render", &root)), &before);
        let pid: i32 = std::fs::read_to_string(&pid_path)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while unsafe { libc::kill(pid, 0) } == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_ne!(unsafe { libc::kill(pid, 0) }, 0, "{mode}: {pid}");
    }
}

#[cfg(unix)]
#[test]
fn unix_direct_child_is_reaped_on_repeated_timeouts() {
    let _helper_cleanup = HelperCleanup::new();
    let _lock = ENVIRONMENT
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let home = temp_path("direct child home");
    let root = temp_path("direct child project");
    let _environment = Environment::set(&home);
    initialized(&home, &root);
    let direct_pid = home.join("direct.pid");
    let configuration = format!(
        "[[validators]]\nname=\"direct\"\ncommand=[\"{}\",\"direct-pid-timeout\",\"{}\"]\ntimeout_ms=200\nmax_stdout_bytes=4096\nmax_stderr_bytes=4096\n",
        quoted(&helper()),
        quoted(&direct_pid)
    );
    std::fs::write(home.join("validators.toml"), configuration).unwrap();
    for _ in 0..3 {
        let before = artifacts(&root);
        assert_refused_without_changes(&root, run_cli(&args("render", &root)), &before);
        let pid: i32 = std::fs::read_to_string(&direct_pid)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert_pid_disappears(pid);
    }
}

#[cfg(target_os = "macos")]
#[test]
fn macos_lifecycle_bounds_timeout_and_output() {
    let _helper_cleanup = HelperCleanup::new();
    let _lock = ENVIRONMENT
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let home = temp_path("macos lifecycle home");
    let root = temp_path("macos lifecycle project");
    let _environment = Environment::set(&home);
    initialized(&home, &root);
    for mode in ["timeout", "stdout-flood", "stderr-flood"] {
        std::fs::write(home.join("validators.toml"), config(mode, "")).unwrap();
        let before = artifacts(&root);
        let started = Instant::now();
        assert_refused_without_changes(&root, run_cli(&args("render", &root)), &before);
        assert!(started.elapsed() < Duration::from_secs(3));
    }
}

#[test]
fn discovery_order_environment_spaces_and_request_are_durable() {
    let _helper_cleanup = HelperCleanup::new();
    let _lock = ENVIRONMENT
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let home = temp_path("discovery home");
    let root = temp_path("request project");
    let _environment = Environment::set(&home);
    std::fs::write(home.join("validators.toml"), " \n\t").unwrap();
    assert_eq!(run_cli(&args("init", &root)).code, 0);
    std::fs::write(root.join(".grove/validators.toml"), config("deny", "")).unwrap();
    let environment_result = run_cli(&args("render", &root));
    assert_eq!(
        environment_result.code,
        0,
        "{}",
        environment_result.err_rendered(false)
    );
    std::fs::write(home.join("validators.toml"), config("environment", "")).unwrap();
    let environment_result = run_cli(&args("render", &root));
    assert_eq!(
        environment_result.code,
        0,
        "{}",
        environment_result.err_rendered(false)
    );
    let capture = home.join("captured request.json");
    let capture_arg = quoted(&capture);
    let capture_config = format!(
        "[[validators]]\nname=\"capture\"\ncommand=[\"{}\", \"capture\", \"{capture_arg}\"]\n",
        quoted(&helper())
    );
    std::fs::write(home.join("validators.toml"), capture_config).unwrap();
    let request_before = artifacts(&root);
    assert_eq!(run_cli(&args("render", &root)).code, 0);
    let first = std::fs::read(&capture).unwrap();
    let request_candidate = artifacts(&root);
    assert_eq!(
        first,
        exact_request("render", &root, &request_before, &request_candidate)
    );
    assert!(first.ends_with(b"\n"));
    let parsed: serde_json::Value = serde_json::from_slice(&first).unwrap();
    assert_eq!(parsed["protocol"], "grove-candidate-validation-v1");
    assert_eq!(parsed["intent"]["command"], "render");
    assert_eq!(parsed["before"].as_array().unwrap().len(), 4);
    assert_eq!(parsed["candidate"].as_array().unwrap().len(), 4);
    assert_eq!(parsed["delta"].as_array().unwrap().len(), 4);
    let names = ["state.lock", "index.md", "journal.log", "glossary.md"];
    for collection in ["before", "candidate"] {
        for (index, artifact) in parsed[collection].as_array().unwrap().iter().enumerate() {
            assert_eq!(artifact["name"], names[index]);
            let present = artifact["present"].as_bool().unwrap();
            if present {
                let bytes: Vec<u8> = artifact["bytes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|byte| byte.as_u64().unwrap() as u8)
                    .collect();
                let hash = Sha256::digest(&bytes)
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>();
                assert_eq!(artifact["sha256"], hash);
            } else {
                assert!(artifact["sha256"].is_null());
                assert!(artifact["bytes"].is_null());
            }
        }
    }
    for (index, delta) in parsed["delta"].as_array().unwrap().iter().enumerate() {
        assert_eq!(delta["name"], names[index]);
        assert_eq!(delta["before_sha256"], parsed["before"][index]["sha256"]);
        assert_eq!(
            delta["candidate_sha256"],
            parsed["candidate"][index]["sha256"]
        );
    }
    assert_eq!(
        parsed["staged_artifacts"],
        serde_json::json!(["state.lock", "index.md", "journal.log", "glossary.md"])
    );
    assert_eq!(run_cli(&args("render", &root)).code, 0);
    assert_eq!(std::fs::read(capture).unwrap(), first);
}

#[test]
fn validators_run_in_file_order_and_stop_at_first_denial() {
    let _helper_cleanup = HelperCleanup::new();
    let _lock = ENVIRONMENT
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let home = temp_path("order home");
    let root = temp_path("order project");
    let _environment = Environment::set(&home);
    initialized(&home, &root);
    let record_path = home.join("validator order.txt");
    let command = quoted(&helper());
    let record = quoted(&record_path);
    let configuration = format!(
        "[[validators]]\nname=\"first\"\ncommand=[\"{command}\",\"record\",\"{record}\",\"first\",\"allow\"]\n\
         [[validators]]\nname=\"second\"\ncommand=[\"{command}\",\"record\",\"{record}\",\"second\",\"deny\"]\n\
         [[validators]]\nname=\"third\"\ncommand=[\"{command}\",\"record\",\"{record}\",\"third\",\"allow\"]\n"
    );
    std::fs::write(home.join("validators.toml"), configuration).unwrap();
    let before = artifacts(&root);
    let result = run_cli(&args("render", &root));
    assert_ne!(result.code, 0);
    assert_eq!(result.diags[0].code, Code::Invariant);
    assert_eq!(artifacts(&root), before);
    assert_eq!(
        std::fs::read_to_string(record_path).unwrap(),
        "first\nsecond\n"
    );
}

#[cfg(unix)]
#[test]
fn config_dir_uses_canonical_symlink_target_parent() {
    let _helper_cleanup = HelperCleanup::new();
    let _lock = ENVIRONMENT
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let home = temp_path("symlink home");
    let target = temp_path("symlink target");
    let root = temp_path("symlink project");
    let _environment = Environment::set(&home);
    let configuration = format!(
        "[[validators]]\nname=\"capture\"\ncommand=[\"{}\",\"capture\",\"${{config_dir}}/canonical request.json\"]\n",
        quoted(&helper())
    );
    let target_config = target.join("actual validators.toml");
    std::fs::write(&target_config, configuration).unwrap();
    std::os::unix::fs::symlink(&target_config, home.join("validators.toml")).unwrap();
    assert_eq!(run_cli(&args("init", &root)).code, 0);
    assert!(target.join("canonical request.json").is_file());
}

#[cfg(windows)]
#[test]
fn config_dir_uses_canonical_symlink_target_parent() {
    let _helper_cleanup = HelperCleanup::new();
    let _lock = ENVIRONMENT
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let home = temp_path("symlink home");
    let target = temp_path("symlink target");
    let root = temp_path("symlink project");
    let _environment = Environment::set(&home);
    let configuration = format!(
        "[[validators]]\nname=\"capture\"\ncommand=[\"{}\",\"capture\",\"${{config_dir}}/canonical request.json\"]\n",
        quoted(&helper())
    );
    let target_config = target.join("actual validators.toml");
    std::fs::write(&target_config, configuration).unwrap();
    if std::os::windows::fs::symlink_file(&target_config, home.join("validators.toml")).is_err() {
        return;
    }
    assert_eq!(run_cli(&args("init", &root)).code, 0);
    assert!(target.join("canonical request.json").is_file());
}

#[test]
fn malformed_configuration_and_denial_are_atomic() {
    let _helper_cleanup = HelperCleanup::new();
    let _lock = ENVIRONMENT
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let home = temp_path("config home");
    let root = temp_path("config project");
    let _environment = Environment::set(&home);
    initialized(&home, &root);
    let cases: Vec<Vec<u8>> = vec![
        vec![0xff],
        b"[[validators]\n".to_vec(),
        b"[[validators]]\nname=\"x\"\nname=\"y\"\ncommand=[\"x\"]\n".to_vec(),
        b"[[validators]]\nname=\"x\"\ncommand=[\"x\"]\nunknown=1\n".to_vec(),
        b"[[validators]]\nname=\"x\"\ncommand=[]\n".to_vec(),
        config("deny", "").into_bytes(),
    ];
    for bytes in cases {
        std::fs::write(home.join("validators.toml"), bytes).unwrap();
        let before = artifacts(&root);
        let result = run_cli(&args("render", &root));
        assert_ne!(result.code, 0);
        assert_eq!(artifacts(&root), before);
        assert!(!root.join(".grove/transaction").exists());
    }
}

#[test]
fn validator_denial_during_init_preserves_project_absence() {
    let _helper_cleanup = HelperCleanup::new();
    let _lock = ENVIRONMENT
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let home = temp_path("init denial home");
    let root = temp_path("init denial project");
    let _environment = Environment::set(&home);
    std::fs::write(home.join("validators.toml"), config("deny", "")).unwrap();
    let before = artifacts(&root);
    let result = run_cli(&args("init", &root));
    assert_ne!(result.code, 0);
    assert_eq!(result.diags[0].code, Code::Invariant);
    assert_eq!(artifacts(&root), before);
    assert!(!root.join(".grove/transaction").exists());
    assert!(!root.join(".grove/transaction-cleanup").exists());
}

#[test]
fn shared_mutation_paths_reach_external_validation_before_publication() {
    let _helper_cleanup = HelperCleanup::new();
    let _lock = ENVIRONMENT
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let home = temp_path("mutation matrix home");
    let _environment = Environment::set(&home);
    type MutationCase = (&'static str, Vec<String>, Box<dyn Fn(&Path)>);

    let cases: Vec<MutationCase> = vec![
        ("render", vec!["render".to_string()], Box::new(|_| {})),
        (
            "ordinary",
            vec![
                "add".to_string(),
                "q".to_string(),
                "--title=denied".to_string(),
            ],
            Box::new(|_| {}),
        ),
        (
            "undo",
            vec!["undo".to_string()],
            Box::new(|root| {
                assert_eq!(
                    run_cli(&[
                        "add".to_string(),
                        "q".to_string(),
                        "--title=seed".to_string(),
                        format!("--root={}", root.display()),
                    ])
                    .code,
                    0
                );
            }),
        ),
        (
            "glossary",
            vec![
                "glossary".to_string(),
                "rename".to_string(),
                "auth".to_string(),
                "identity".to_string(),
            ],
            Box::new(|root| {
                std::fs::write(
                    root.join(".grove/glossary.md"),
                    "| term | definition | source |\n| --- | --- | --- |\n| auth | identity | test |\n",
                )
                .unwrap();
            }),
        ),
        (
            "repair",
            vec!["repair".to_string(), "--confirm".to_string()],
            Box::new(|root| {
                let path = root.join(".grove/state.lock");
                let mut bytes = std::fs::read(&path).unwrap();
                bytes.extend_from_slice(b"\n");
                std::fs::write(path, bytes).unwrap();
            }),
        ),
    ];
    for (label, mut command, setup) in cases {
        let root = temp_path(&format!("mutation matrix {label}"));
        initialized(&home, &root);
        setup(&root);
        let before = artifacts(&root);
        std::fs::write(home.join("validators.toml"), config("deny", "")).unwrap();
        command.push(format!("--root={}", root.display()));
        let result = run_cli(&command);
        assert_ne!(result.code, 0, "{label}");
        assert_eq!(
            result.diags[0].code,
            Code::Invariant,
            "{label}: {}",
            result.err_rendered(false)
        );
        assert_eq!(artifacts(&root), before, "{label}");
        assert!(!root.join(".grove/transaction").exists(), "{label}");
        std::fs::remove_file(home.join("validators.toml")).unwrap();
    }
}

#[test]
fn lifecycle_mutations_are_validated_before_publication() {
    let _helper_cleanup = HelperCleanup::new();
    let _lock = ENVIRONMENT
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let home = temp_path("lifecycle matrix home");
    let _environment = Environment::set(&home);

    let archive_root = temp_path("archive matrix");
    initialized(&home, &archive_root);
    run_ok(&archive_root, &["add", "a", "--title=Area"]);
    run_ok(
        &archive_root,
        &[
            "add",
            "g",
            "--title=Goal",
            "--area=A-01",
            "--fitness-kind=manual",
        ],
    );
    run_ok(&archive_root, &["set", "G-01", "status=verified"]);
    let before = artifacts(&archive_root);
    std::fs::write(home.join("validators.toml"), config("deny", "")).unwrap();
    let result = run_cli(&[
        "distill".to_string(),
        "G-01".to_string(),
        "--null".to_string(),
        format!("--root={}", archive_root.display()),
    ]);
    assert_eq!(result.diags[0].code, Code::Invariant);
    assert_eq!(artifacts(&archive_root), before);
    assert!(!archive_root.join(".grove/transaction").exists());
    assert!(!archive_root.join(".grove/transaction-cleanup").exists());
    std::fs::remove_file(home.join("validators.toml")).unwrap();
    run_ok(&archive_root, &["distill", "G-01", "--null"]);
    let before = artifacts(&archive_root);
    std::fs::write(home.join("validators.toml"), config("deny", "")).unwrap();
    let result = run_cli(&[
        "archive".to_string(),
        "G-01".to_string(),
        format!("--root={}", archive_root.display()),
    ]);
    assert_eq!(result.diags[0].code, Code::Invariant);
    assert_eq!(artifacts(&archive_root), before);
    assert!(!archive_root.join(".grove/transaction").exists());
    assert!(!archive_root.join(".grove/transaction-cleanup").exists());

    std::fs::remove_file(home.join("validators.toml")).unwrap();
    let revalidate_root = temp_path("revalidate matrix");
    initialized(&home, &revalidate_root);
    std::fs::write(
        revalidate_root.join(".grove/glossary.md"),
        "# Glossary\n\n| Term | Definition | Source |\n| --- | --- | --- |\n| finding | test | test |\n",
    )
    .unwrap();
    run_ok(&revalidate_root, &["add", "d", "--title=Source"]);
    run_ok(
        &revalidate_root,
        &[
            "add",
            "y",
            "--title=Finding",
            "--tags=finding",
            "--why=reason",
            "--from=D-01",
        ],
    );
    run_ok(&revalidate_root, &["set", "Y-01", "status=active"]);
    run_ok(&revalidate_root, &["set", "Y-01", "status=stale"]);
    let before = artifacts(&revalidate_root);
    std::fs::write(home.join("validators.toml"), config("deny", "")).unwrap();
    let result = run_cli(&[
        "revalidate".to_string(),
        "Y-01".to_string(),
        "--from=D-01".to_string(),
        format!("--root={}", revalidate_root.display()),
    ]);
    assert_eq!(result.diags[0].code, Code::Invariant);
    assert_eq!(artifacts(&revalidate_root), before);
    assert!(!revalidate_root.join(".grove/transaction").exists());
    assert!(!revalidate_root.join(".grove/transaction-cleanup").exists());

    std::fs::remove_file(home.join("validators.toml")).unwrap();
    let source = temp_path("promotion source");
    let target = temp_path("promotion target");
    initialized(&home, &source);
    initialized(&home, &target);
    std::fs::write(
        source.join(".grove/glossary.md"),
        "# Glossary\n\n| Term | Definition | Source |\n| --- | --- | --- |\n| finding | test | test |\n",
    )
    .unwrap();
    run_ok(&source, &["add", "d", "--title=Source"]);
    run_ok(
        &source,
        &[
            "add",
            "y",
            "--title=Finding",
            "--tags=finding",
            "--why=reason",
            "--from=D-01",
        ],
    );
    let source_before = artifacts(&source);
    let target_before = artifacts(&target);
    std::fs::write(home.join("validators.toml"), config("deny", "")).unwrap();
    let result = run_cli(&[
        "promote".to_string(),
        "Y-01".to_string(),
        format!("--to={}", target.display()),
        format!("--root={}", source.display()),
    ]);
    assert_eq!(result.diags[0].code, Code::Invariant);
    assert_eq!(artifacts(&source), source_before);
    assert_eq!(artifacts(&target), target_before);
    assert!(!source.join(".grove/transaction").exists());
    assert!(!source.join(".grove/transaction-cleanup").exists());
    assert!(!target.join(".grove/transaction").exists());
    assert!(!target.join(".grove/transaction-cleanup").exists());
}
