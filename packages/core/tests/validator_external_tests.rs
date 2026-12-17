use grove_core::Code;
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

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
    stdout: String,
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
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let rendered = format!("{stdout}\n{stderr}");
    let diagnostic = if rendered.contains(" INVARIANT ") || rendered.contains("Code: INVARIANT") {
        Some(TestDiagnostic {
            code: Code::Invariant,
        })
    } else if rendered.contains(" SYSTEM ") || rendered.contains("Code: SYSTEM") {
        Some(TestDiagnostic { code: Code::System })
    } else {
        None
    };
    TestResult {
        code: output.status.code().unwrap_or(1),
        diags: diagnostic.into_iter().collect(),
        stdout,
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

#[cfg(unix)]
fn symlink_file(target: &Path, link: &Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}

#[cfg(windows)]
fn symlink_file(target: &Path, link: &Path) -> bool {
    std::os::windows::fs::symlink_file(target, link).is_ok()
}

fn config(mode: &str, extra: &str) -> String {
    format!(
        "[[validators]]\nname = \"fixture\"\ncommand = [\"{}\", \"{mode}\"]\ntimeout_ms = 200\nmax_stdout_bytes = 4096\nmax_stderr_bytes = 4096\nmax_diagnostic_bytes = 32\n{extra}",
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

#[derive(Debug, PartialEq, Eq)]
struct CompleteSnapshot {
    managed: Vec<Option<Vec<u8>>>,
    registry: Option<Vec<u8>>,
    transaction: Vec<(String, Option<Vec<u8>>)>,
    cleanup: Option<Vec<u8>>,
    lease_guard: Option<Vec<u8>>,
    reader_slots: Vec<String>,
    exclusive_present: bool,
}

fn transaction_snapshot(root: &Path) -> Vec<(String, Option<Vec<u8>>)> {
    fn collect(base: &Path, path: &Path, output: &mut Vec<(String, Option<Vec<u8>>)>) {
        if !path.exists() {
            return;
        }
        let relative = path
            .strip_prefix(base)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if path.is_dir() {
            output.push((relative, None));
            let mut entries = std::fs::read_dir(path)
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .collect::<Vec<_>>();
            entries.sort();
            for entry in entries {
                collect(base, &entry, output);
            }
        } else {
            output.push((relative, Some(std::fs::read(path).unwrap())));
        }
    }

    let base = root.join(".grove");
    let mut output = Vec::new();
    collect(&base, &base.join("transaction"), &mut output);
    output
}

fn complete_snapshot(home: &Path, root: &Path) -> CompleteSnapshot {
    CompleteSnapshot {
        managed: artifacts(root),
        registry: std::fs::read(home.join("projects.toml")).ok(),
        transaction: transaction_snapshot(root),
        cleanup: std::fs::read(root.join(".grove/transaction-cleanup")).ok(),
        lease_guard: std::fs::read(root.join(".grove/locks/.lease-mutation.lock")).ok(),
        reader_slots: reader_slots(root)
            .into_iter()
            .filter_map(|path| path.file_name()?.to_str().map(str::to_string))
            .collect(),
        exclusive_present: root.join(".grove/locks/exclusive").exists(),
    }
}

fn stale_exclusive(root: &Path) {
    let slot = root.join(".grove/locks/exclusive");
    std::fs::create_dir_all(&slot).unwrap();
    let holder = slot.join("holder");
    std::fs::write(&holder, "99999\n2020-01-01T00:00:00Z\n").unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(holder)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(120))
        .unwrap();
}

fn reader_slots(root: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(root.join(".grove/locks/readers"))
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir() && path.join("holder").is_file())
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
        "{{\"version\":1,\"intent\":{{\"command\":{},\"root\":{}}},\"before\":[{before_json}],\"candidate\":[{candidate_json}],\"delta\":[{delta}],\"staged_artifacts\":{}}}\n",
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

fn write_registry(home: &Path, name: &str, root: &Path) {
    let path = quoted(Path::new(&grove_core::abspath(&root.to_string_lossy())));
    std::fs::write(
        home.join("projects.toml"),
        format!(
            "[[projects]]\nname = \"{name}\"\npath = \"{path}\"\ncreated = \"2031-01-01T00:00:00Z\"\nlast_opened = \"2031-01-01T00:00:00Z\"\n"
        ),
    )
    .unwrap();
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
fn differential_validation_allows_existing_findings_and_denies_positive_difference() {
    let _guard = ENVIRONMENT.lock().unwrap();
    let _helper_cleanup = HelperCleanup::new();
    let home = temp_path("differential-home");
    let root = temp_path("differential-root");
    let _environment = Environment::set(&home);
    initialized(&home, &root);
    run_ok(&root, &["add", "q", "--title=POLICY_VIOLATION"]);
    std::fs::write(home.join("validators.toml"), config("differential", "")).unwrap();

    run_ok(&root, &["add", "q", "--title=unrelated"]);

    let mut validate_arguments = args("validate", &root);
    validate_arguments.push("--json".to_string());
    let validation = run_cli(&validate_arguments);
    assert_eq!(validation.code, 3);
    let report: serde_json::Value = serde_json::from_str(&validation.stdout).unwrap();
    assert_eq!(report["data"]["validators"][0]["status"], "deny");
    assert_eq!(
        report["data"]["validators"][0]["details"],
        serde_json::json!([{
            "issue": "policy violation",
            "details": {"severity": "low"}
        }])
    );

    let before_introduced = artifacts(&root);
    let introduced = run_cli(&[
        "add".to_string(),
        "q".to_string(),
        "--title=POLICY_VIOLATION POLICY_VIOLATION".to_string(),
        format!("--root={}", root.display()),
        "--json".to_string(),
    ]);
    assert_ne!(introduced.code, 0);
    let introduced_report: serde_json::Value = serde_json::from_str(&introduced.stdout).unwrap();
    assert_eq!(
        introduced_report["data"]["validators"],
        serde_json::json!([{
            "name": "fixture",
            "status": "deny",
            "details": [
                {
                    "issue": "policy violation",
                    "details": {"severity": "low"}
                },
                {
                    "issue": "policy violation",
                    "details": {"severity": "low"}
                }
            ]
        }])
    );
    assert_eq!(
        introduced_report["diagnostics"],
        serde_json::json!([{
            "severity": "error",
            "code": "INVARIANT",
            "issue": "external validator denied candidate"
        }])
    );
    assert!(!introduced.stdout.contains("diagnostic_000"));
    assert_eq!(artifacts(&root), before_introduced);

    let before_worsened = artifacts(&root);
    let worsened = run_cli(&[
        "set".to_string(),
        "Q-01".to_string(),
        "title=POLICY_WORSENED".to_string(),
        format!("--root={}", root.display()),
    ]);
    assert_ne!(worsened.code, 0);
    assert_eq!(worsened.diags[0].code, Code::Invariant);
    assert_eq!(artifacts(&root), before_worsened);

    run_ok(&root, &["set", "Q-01", "title=repaired"]);
    let repaired = run_cli(&validate_arguments);
    assert_eq!(repaired.code, 0, "{}", repaired.err_rendered(false));
}

#[test]
fn validate_runs_all_validators_in_order_with_system_precedence() {
    let _guard = ENVIRONMENT.lock().unwrap();
    let _helper_cleanup = HelperCleanup::new();
    let home = temp_path("validate-order-home");
    let root = temp_path("validate-order-root");
    let _environment = Environment::set(&home);
    initialized(&home, &root);
    let before = artifacts(&root);
    let registry_before = std::fs::read(home.join("projects.toml")).ok();
    let record = home.join("validate-order.txt");
    let command = quoted(&helper());
    let record_path = quoted(&record);
    let configuration = format!(
        "[[validators]]\nname=\"first\"\ncommand=[\"{command}\",\"record\",\"{record_path}\",\"first\",\"deny\"]\n\
         [[validators]]\nname=\"second\"\ncommand=[\"grove-validator-that-does-not-exist\"]\n\
         [[validators]]\nname=\"third\"\ncommand=[\"{command}\",\"record\",\"{record_path}\",\"third\",\"allow\"]\n"
    );
    std::fs::write(home.join("validators.toml"), configuration).unwrap();

    let mut arguments = args("validate", &root);
    arguments.push("--json".to_string());
    let result = run_cli(&arguments);

    assert_eq!(result.code, 1);
    assert!(result.stderr.is_empty());
    assert_eq!(std::fs::read_to_string(record).unwrap(), "first\nthird\n");
    assert_eq!(artifacts(&root), before);
    assert_eq!(
        std::fs::read(home.join("projects.toml")).ok(),
        registry_before
    );
    assert!(!root.join(".grove/transaction").exists());
    assert!(!root.join(".grove/transaction-cleanup").exists());
    let output: serde_json::Value = serde_json::from_str(&result.stdout).unwrap();
    assert_eq!(output["version"], 1);
    assert_eq!(output["command"], "validate");
    assert_eq!(output["exitCode"], 1);
    assert_eq!(output["data"]["validators"][0]["status"], "deny");
    assert_eq!(output["data"]["validators"][1]["status"], "error");
    assert_eq!(output["data"]["validators"][2]["status"], "allow");
    assert_eq!(
        output["data"]["validators"][0]["details"][0]["issue"],
        "ordered denial"
    );
    assert_eq!(output["diagnostics"].as_array().unwrap().len(), 1);
    assert_eq!(output["diagnostics"][0]["code"], "SYSTEM");
}

#[test]
fn validate_full_state_request_is_deterministic_and_read_only() {
    let _guard = ENVIRONMENT.lock().unwrap();
    let _helper_cleanup = HelperCleanup::new();
    let home = temp_path("validate-request-home");
    let root = temp_path("validate-request-root");
    let _environment = Environment::set(&home);
    initialized(&home, &root);
    run_ok(&root, &["add", "q", "--title=ACTIVE_POLICY_VIOLATION"]);
    run_ok(&root, &["add", "q", "--title=ARCHIVED_POLICY_VIOLATION"]);
    let lock_path = root.join(".grove/state.lock");
    let mut state = grove_core::parse(
        &std::fs::read_to_string(&lock_path).unwrap(),
        grove_core::ParseMode::Strict,
    )
    .unwrap();
    state.nodes.get_mut("Q-02").unwrap().archived = true;
    std::fs::write(&lock_path, grove_core::serialize(&state)).unwrap();
    std::fs::remove_file(root.join(".grove/glossary.md")).unwrap();
    let before = artifacts(&root);
    let capture = home.join("full-state.json");
    let configuration = format!(
        "[[validators]]\nname=\"capture\"\ncommand=[\"{}\",\"capture\",\"{}\"]\n",
        quoted(&helper()),
        quoted(&capture)
    );
    std::fs::write(home.join("validators.toml"), configuration).unwrap();

    let first = run_cli(&args("validate", &root));
    let request = std::fs::read(&capture).unwrap();
    let second = run_cli(&args("validate", &root));

    assert_eq!(first.code, 0);
    assert_eq!(
        first.stdout,
        "Validators:\n    -\n        Name: capture\n        Status: allow\n        Details: []\n"
    );
    assert!(first.stderr.is_empty());
    assert_eq!(second.code, 0);
    assert_eq!(second.stdout, first.stdout);
    assert_eq!(std::fs::read(&capture).unwrap(), request);
    assert_eq!(artifacts(&root), before);
    let value: serde_json::Value = serde_json::from_slice(&request).unwrap();
    assert_eq!(value["intent"]["command"], "validate");
    assert_eq!(value["intent"]["mode"], "full-state");
    assert_eq!(
        value["intent"]["root"],
        grove_core::abspath(&root.to_string_lossy())
    );
    assert_eq!(value["delta"], serde_json::json!([]));
    assert_eq!(value["staged_artifacts"], serde_json::json!([]));
    assert_eq!(value["before"], value["candidate"]);
    let names = ["state.lock", "index.md", "journal.log", "glossary.md"];
    for collection in ["before", "candidate"] {
        let entries = value[collection].as_array().unwrap();
        assert_eq!(entries.len(), names.len());
        for (index, name) in names.iter().enumerate() {
            let entry = &entries[index];
            assert_eq!(entry["name"], *name);
            match &before[index] {
                Some(bytes) => {
                    assert_eq!(entry["present"], true);
                    assert_eq!(
                        entry["bytes"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|byte| byte.as_u64().unwrap() as u8)
                            .collect::<Vec<_>>(),
                        *bytes
                    );
                    assert_eq!(
                        entry["sha256"],
                        Sha256::digest(bytes)
                            .iter()
                            .map(|byte| format!("{byte:02x}"))
                            .collect::<String>()
                    );
                }
                None => {
                    assert_eq!(entry["present"], false);
                    assert!(entry["bytes"].is_null());
                    assert!(entry["sha256"].is_null());
                }
            }
        }
    }
    let state_text = String::from_utf8(before[0].clone().unwrap()).unwrap();
    assert!(state_text.contains("ACTIVE_POLICY_VIOLATION"));
    assert!(state_text.contains(":archive"));
    assert!(state_text.contains("ARCHIVED_POLICY_VIOLATION"));
}

#[test]
fn validate_empty_denial_malformed_and_pending_recovery_contracts() {
    let _guard = ENVIRONMENT.lock().unwrap();
    let _helper_cleanup = HelperCleanup::new();
    let home = temp_path("validate-contract-home");
    let root = temp_path("validate-contract-root");
    let _environment = Environment::set(&home);
    initialized(&home, &root);
    let before = artifacts(&root);

    let empty = run_cli(&args("validate", &root));
    assert_eq!(empty.code, 0);
    assert_eq!(empty.stdout, "Validators: []\n");
    assert!(empty.stderr.is_empty());

    std::fs::write(home.join("validators.toml"), config("deny", "")).unwrap();
    let denied = run_cli(&args("validate", &root));
    assert_eq!(denied.code, 3);
    assert!(denied.stdout.contains("Status: deny"));
    assert!(denied.stdout.contains("Issue: fixture denied"));
    assert!(denied.stderr.is_empty());

    std::fs::write(home.join("validators.toml"), b"[[validators]\n").unwrap();
    let malformed = run_cli(&args("validate", &root));
    assert_eq!(malformed.code, 1);
    assert!(malformed.stdout.contains("Diagnostics:"));
    assert!(malformed.stdout.contains("Code: SYSTEM"));
    assert!(malformed.stderr.is_empty());

    assert_eq!(artifacts(&root), before);
}

#[test]
fn validate_returns_every_finding_and_rejects_removed_count_configuration() {
    let _guard = ENVIRONMENT.lock().unwrap();
    let _helper_cleanup = HelperCleanup::new();
    let home = temp_path("validate-many-home");
    let root = temp_path("validate-many-root");
    let _environment = Environment::set(&home);
    initialized(&home, &root);

    let configuration = config("diagnostic-many", "")
        .replace("max_stdout_bytes = 4096", "max_stdout_bytes = 65536");
    std::fs::write(home.join("validators.toml"), configuration).unwrap();
    let mut arguments = args("validate", &root);
    arguments.push("--json".to_string());
    let result = run_cli(&arguments);
    assert_eq!(result.code, 3);
    assert!(result.stderr.is_empty());
    assert!(!result.stdout.ends_with('\n'));
    let output: serde_json::Value = serde_json::from_str(&result.stdout).unwrap();
    let details = output["data"]["validators"][0]["details"]
        .as_array()
        .unwrap();
    assert_eq!(details.len(), 1_001);
    assert_eq!(details[0]["issue"], "finding-0");
    assert_eq!(details[1_000]["issue"], "finding-1000");
    assert!(output["diagnostics"].as_array().unwrap().is_empty());

    std::fs::write(
        home.join("validators.toml"),
        config("allow", "max_diagnostics = 1000\n"),
    )
    .unwrap();
    let rejected = run_cli(&arguments);
    assert_eq!(rejected.code, 1);
    let output: serde_json::Value = serde_json::from_str(&rejected.stdout).unwrap();
    assert!(output["data"].is_null());
    assert_eq!(output["diagnostics"][0]["code"], "SYSTEM");
}

#[test]
fn validate_detects_active_and_archived_state_policy_violations() {
    let _guard = ENVIRONMENT.lock().unwrap();
    let _helper_cleanup = HelperCleanup::new();
    let home = temp_path("validate-policy-home");
    let _environment = Environment::set(&home);

    let active_root = temp_path("validate-active-root");
    initialized(&home, &active_root);
    run_ok(
        &active_root,
        &["add", "q", "--title=ACTIVE_POLICY_VIOLATION"],
    );
    std::fs::write(
        home.join("validators.toml"),
        config("deny-active-state", ""),
    )
    .unwrap();
    let active_before = complete_snapshot(&home, &active_root);
    let active = run_cli(&args("validate", &active_root));
    assert_eq!(active.code, 3);
    assert!(active.stdout.contains("Issue: active policy violation"));
    assert!(active.stderr.is_empty());
    assert_eq!(complete_snapshot(&home, &active_root), active_before);

    let archived_root = temp_path("validate-archived-root");
    initialized(&home, &archived_root);
    run_ok(
        &archived_root,
        &["add", "q", "--title=ARCHIVED_POLICY_VIOLATION"],
    );
    let path = archived_root.join(".grove/state.lock");
    let mut state = grove_core::parse(
        &std::fs::read_to_string(&path).unwrap(),
        grove_core::ParseMode::Strict,
    )
    .unwrap();
    state.nodes.get_mut("Q-01").unwrap().archived = true;
    std::fs::write(&path, grove_core::serialize(&state)).unwrap();
    std::fs::write(
        home.join("validators.toml"),
        config("deny-archived-state", ""),
    )
    .unwrap();
    let archived_before = complete_snapshot(&home, &archived_root);
    let archived = run_cli(&args("validate", &archived_root));
    assert_eq!(archived.code, 3);
    assert!(archived.stdout.contains("Issue: archived policy violation"));
    assert!(archived.stderr.is_empty());
    assert_eq!(complete_snapshot(&home, &archived_root), archived_before);
}

#[test]
fn validate_json_is_repeatable_for_pass_deny_system_and_lock_warning() {
    let _guard = ENVIRONMENT.lock().unwrap();
    let _helper_cleanup = HelperCleanup::new();
    let home = temp_path("validate-json-home");
    let root = temp_path("validate-json-root");
    let _environment = Environment::set(&home);
    initialized(&home, &root);

    let cases = vec![
        (config("allow", ""), 0),
        (config("deny", ""), 3),
        (config("malformed", ""), 1),
        ("[[validators]\n".to_string(), 1),
        (
            "[[validators]]\nname=\"missing\"\ncommand=[\"grove-validator-that-does-not-exist\"]\n"
                .to_string(),
            1,
        ),
    ];
    for (configuration, code) in cases {
        std::fs::write(home.join("validators.toml"), configuration).unwrap();
        let before = complete_snapshot(&home, &root);
        let mut arguments = args("validate", &root);
        arguments.push("--json".to_string());
        let first = run_cli(&arguments);
        let second = run_cli(&arguments);
        assert_eq!(first.code, code);
        assert_eq!(second.code, code);
        assert!(first.stderr.is_empty());
        assert!(second.stderr.is_empty());
        assert_eq!(first.stdout, second.stdout);
        assert_eq!(complete_snapshot(&home, &root), before);
    }

    std::fs::write(home.join("validators.toml"), config("allow", "")).unwrap();
    let mut arguments = args("validate", &root);
    arguments.push("--json".to_string());
    stale_exclusive(&root);
    let first = run_cli(&arguments);
    stale_exclusive(&root);
    let second = run_cli(&arguments);
    assert_eq!(first.code, 0);
    assert!(first.stderr.is_empty());
    assert_eq!(first.stdout, second.stdout);
    assert!(!first.stdout.ends_with('\n'));
    let value: serde_json::Value = serde_json::from_str(&first.stdout).unwrap();
    assert_eq!(value["diagnostics"].as_array().unwrap().len(), 1);
    assert_eq!(value["diagnostics"][0]["code"], "SYSTEM");
    assert_eq!(value["diagnostics"][0]["severity"], "warning");
    assert!(value["diagnostics"][0]["issue"]
        .as_str()
        .unwrap()
        .contains("stale exclusive session lock"));

    std::fs::write(home.join("validators.toml"), config("deny", "")).unwrap();
    stale_exclusive(&root);
    let combined_first = run_cli(&arguments);
    stale_exclusive(&root);
    let combined_second = run_cli(&arguments);
    assert_eq!(combined_first.code, 3);
    assert!(combined_first.stderr.is_empty());
    assert_eq!(combined_first.stdout, combined_second.stdout);
    let combined: serde_json::Value = serde_json::from_str(&combined_first.stdout).unwrap();
    assert_eq!(combined["exitCode"], 3);
    assert_eq!(combined["diagnostics"].as_array().unwrap().len(), 1);
    assert_eq!(combined["diagnostics"][0]["code"], "SYSTEM");
    assert!(combined["diagnostics"][0]["issue"]
        .as_str()
        .unwrap()
        .contains("stale exclusive session lock"));
}

#[test]
fn validate_json_preserves_configuration_and_missing_lock_diagnostics() {
    let _guard = ENVIRONMENT.lock().unwrap();
    let _helper_cleanup = HelperCleanup::new();
    let home = temp_path("validate-json-failure-home");
    let _environment = Environment::set(&home);

    let configured_root = temp_path("validate-json-config-root");
    initialized(&home, &configured_root);
    std::fs::write(home.join("validators.toml"), "[[validators]\n").unwrap();
    let mut configured_arguments = args("validate", &configured_root);
    configured_arguments.push("--json".to_string());
    let configured_first = run_cli(&configured_arguments);
    let configured_second = run_cli(&configured_arguments);
    assert_eq!(configured_first.code, 1);
    assert!(configured_first.stderr.is_empty());
    assert!(configured_first.diags.is_empty());
    assert_eq!(configured_first.stdout, configured_second.stdout);
    let configured: serde_json::Value = serde_json::from_str(&configured_first.stdout).unwrap();
    let configured_diagnostics = configured["diagnostics"].as_array().unwrap();
    assert!(!configured_diagnostics.is_empty());
    assert!(configured_diagnostics
        .iter()
        .all(|diagnostic| diagnostic["code"] == "SYSTEM"));

    std::fs::remove_file(home.join("validators.toml")).unwrap();
    let missing_root = temp_path("validate-json-missing-lock-root");
    let mut missing_arguments = args("validate", &missing_root);
    missing_arguments.push("--json".to_string());
    let missing_first = run_cli(&missing_arguments);
    let missing_second = run_cli(&missing_arguments);
    assert_eq!(missing_first.code, 1);
    assert!(missing_first.stderr.is_empty());
    assert!(missing_first.diags.is_empty());
    assert_eq!(missing_first.stdout, missing_second.stdout);
    let missing: serde_json::Value = serde_json::from_str(&missing_first.stdout).unwrap();
    let missing_diagnostics = missing["diagnostics"].as_array().unwrap();
    assert!(!missing_diagnostics.is_empty());
    assert!(missing_diagnostics
        .iter()
        .all(|diagnostic| diagnostic["code"] == "SYSTEM"));
}

#[test]
fn validate_refuses_transaction_and_cleanup_recovery_without_changes() {
    let _guard = ENVIRONMENT.lock().unwrap();
    let _helper_cleanup = HelperCleanup::new();
    let home = temp_path("validate-recovery-home");
    let _environment = Environment::set(&home);

    let transaction_root = temp_path("validate-transaction-root");
    initialized(&home, &transaction_root);
    let transaction = transaction_root.join(".grove/transaction");
    std::fs::create_dir(&transaction).unwrap();
    std::fs::write(transaction.join("phase"), b"staged\n").unwrap();
    std::fs::write(transaction.join("manifest"), b"sentinel").unwrap();
    let transaction_before = complete_snapshot(&home, &transaction_root);
    let transaction_result = run_cli(&args("validate", &transaction_root));
    assert_eq!(transaction_result.code, 1);
    assert!(transaction_result.stdout.contains("Code: SYSTEM"));
    assert!(transaction_result.stderr.is_empty());
    assert_eq!(
        complete_snapshot(&home, &transaction_root),
        transaction_before
    );

    let cleanup_root = temp_path("validate-cleanup-root");
    initialized(&home, &cleanup_root);
    std::fs::write(cleanup_root.join(".grove/transaction-cleanup"), b"sentinel").unwrap();
    let cleanup_before = complete_snapshot(&home, &cleanup_root);
    let cleanup_result = run_cli(&args("validate", &cleanup_root));
    assert_eq!(cleanup_result.code, 1);
    assert!(cleanup_result.stdout.contains("Code: SYSTEM"));
    assert!(cleanup_result.stderr.is_empty());
    assert_eq!(complete_snapshot(&home, &cleanup_root), cleanup_before);
}

#[test]
fn validate_shared_lock_blocks_writer_until_validator_releases() {
    let _guard = ENVIRONMENT.lock().unwrap();
    let _helper_cleanup = HelperCleanup::new();
    let home = temp_path("validate-concurrency-home");
    let root = temp_path("validate-concurrency-root");
    let _environment = Environment::set(&home);
    initialized(&home, &root);
    let started = home.join("validator-started");
    let release = home.join("validator-release");
    let configuration = format!(
        "[[validators]]\nname=\"block\"\ncommand=[\"{}\",\"block\",\"{}\",\"{}\"]\ntimeout_ms=15000\n",
        quoted(&helper()),
        quoted(&started),
        quoted(&release)
    );
    std::fs::write(home.join("validators.toml"), configuration).unwrap();
    let before = artifacts(&root);

    let mut validation = Command::new(env!("CARGO_BIN_EXE_grove"))
        .args(args("validate", &root))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !started.is_file() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(started.is_file());
    let exclusive = root.join(".grove/locks/exclusive");
    assert!(!exclusive.exists());
    let validator_readers = reader_slots(&root);
    assert!(!validator_readers.is_empty());

    let mut writer_arguments = vec![
        "add".to_string(),
        "q".to_string(),
        "--title=writer".to_string(),
    ];
    writer_arguments.push(format!("--root={}", root.display()));
    let mut writer = Command::new(env!("CARGO_BIN_EXE_grove"))
        .args(writer_arguments)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let reservation_deadline = Instant::now() + Duration::from_secs(5);
    while !exclusive.join("holder").is_file() && Instant::now() < reservation_deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(exclusive.join("holder").is_file());
    assert!(validator_readers
        .iter()
        .all(|slot| slot.is_dir() && slot.join("holder").is_file()));
    assert_eq!(artifacts(&root), before);

    std::fs::write(&release, b"release").unwrap();
    assert!(validation.wait().unwrap().success());
    assert!(writer.wait().unwrap().success());
    assert!(!exclusive.exists());
    assert_ne!(artifacts(&root), before);
}

#[test]
fn validate_shared_ownership_loss_overrides_policy_while_writer_publishes() {
    let _guard = ENVIRONMENT.lock().unwrap();
    let _helper_cleanup = HelperCleanup::new();
    let home = temp_path("validate-fence-home");
    let root = temp_path("validate-fence-root");
    let _environment = Environment::set(&home);
    initialized(&home, &root);
    let started = home.join("validator-started");
    let release = home.join("validator-release");
    let configuration = format!(
        "[[validators]]\nname=\"block\"\ncommand=[\"{}\",\"block\",\"{}\",\"{}\"]\ntimeout_ms=15000\n",
        quoted(&helper()),
        quoted(&started),
        quoted(&release)
    );
    std::fs::write(home.join("validators.toml"), configuration).unwrap();
    let before = artifacts(&root);
    let mut validation_arguments = args("validate", &root);
    validation_arguments.push("--json".to_string());
    let validation = Command::new(env!("CARGO_BIN_EXE_grove"))
        .args(validation_arguments)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !started.is_file() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(started.is_file());
    let readers = reader_slots(&root);
    assert_eq!(readers.len(), 1);
    let displaced = root.join(".grove/locks/readers/.displaced-reader");
    std::fs::rename(&readers[0], &displaced).unwrap();
    std::fs::remove_file(home.join("validators.toml")).unwrap();

    let writer = Command::new(env!("CARGO_BIN_EXE_grove"))
        .args([
            "add".to_string(),
            "q".to_string(),
            "--title=writer".to_string(),
            format!("--root={}", root.display()),
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let writer_output = writer.wait_with_output().unwrap();
    assert!(writer_output.status.success());
    assert_ne!(artifacts(&root), before);

    std::fs::write(&release, b"release").unwrap();
    let validation_output = validation.wait_with_output().unwrap();
    assert_eq!(validation_output.status.code(), Some(1));
    assert!(validation_output.stderr.is_empty());
    let value: serde_json::Value = serde_json::from_slice(&validation_output.stdout).unwrap();
    assert_eq!(value["exitCode"], 1);
    let diagnostics = value["diagnostics"].as_array().unwrap();
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0]["code"], "SYSTEM");
    assert!(diagnostics[0]["issue"]
        .as_str()
        .unwrap()
        .contains("shared session lock ownership was lost"));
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
        "missing-version",
        "string-version",
        "float-version",
        "unsupported-version",
        "bad-decision",
        "timeout",
        "stdout-flood",
        "stderr-flood",
        "descendant-timeout",
        "descendant-stdout",
        "descendant-stderr",
        "diagnostic-large",
        "diagnostic-unknown",
        "diagnostic-legacy-text",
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
    assert_eq!(parsed["version"], 1);
    assert!(parsed.get("protocol").is_none());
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
fn canonical_request_matches_shared_julia_fixture_byte_for_byte() {
    let _helper_cleanup = HelperCleanup::new();
    let _lock = ENVIRONMENT
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let home = temp_path("canonical fixture home");
    let root = temp_path("canonical fixture root");
    let _environment = Environment::set(&home);
    let fixture_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../grove/conformance/fixtures/canonical-validator-request.json");
    let expected = std::fs::read_to_string(fixture_path).unwrap();
    let fixture: serde_json::Value = serde_json::from_str(&expected).unwrap();
    std::fs::create_dir_all(root.join(".grove")).unwrap();
    for artifact in fixture["before"].as_array().unwrap() {
        if !artifact["present"].as_bool().unwrap() {
            continue;
        }
        let bytes = artifact["bytes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|byte| byte.as_u64().unwrap() as u8)
            .collect::<Vec<_>>();
        std::fs::write(
            root.join(".grove").join(artifact["name"].as_str().unwrap()),
            bytes,
        )
        .unwrap();
    }
    let capture = home.join("canonical request.json");
    let configuration = format!(
        "[[validators]]\nname=\"capture\"\ncommand=[\"{}\",\"capture\",\"{}\"]\n",
        quoted(&helper()),
        quoted(&capture)
    );
    std::fs::write(home.join("validators.toml"), configuration).unwrap();
    let result = run_cli(&args("render", &root));
    assert_eq!(result.code, 0, "{}", result.err_rendered(false));
    let request = std::fs::read_to_string(capture).unwrap();
    let encoded_root =
        serde_json::to_string(&grove_core::abspath(&root.to_string_lossy())).unwrap();
    let normalized = request.replace(&encoded_root, "\"<root>\"");
    assert_eq!(normalized, expected);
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
    let mut arguments = args("render", &root);
    arguments.push("--json".to_string());
    let result = run_cli(&arguments);
    assert_ne!(result.code, 0);
    let report: serde_json::Value = serde_json::from_str(&result.stdout).unwrap();
    assert_eq!(
        report["data"]["validators"],
        serde_json::json!([
            {"name": "first", "status": "allow", "details": []},
            {
                "name": "second",
                "status": "deny",
                "details": [{"issue": "ordered denial"}]
            }
        ])
    );
    assert_eq!(report["diagnostics"].as_array().unwrap().len(), 1);
    assert_eq!(artifacts(&root), before);
    assert_eq!(
        std::fs::read_to_string(record_path).unwrap(),
        "first\nsecond\n"
    );
}

#[test]
fn gate_audit_journal_mutation_is_validated_and_atomic() {
    let _helper_cleanup = HelperCleanup::new();
    let _lock = ENVIRONMENT
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let home = temp_path("gate audit home");
    let root = temp_path("gate audit project");
    let _environment = Environment::set(&home);
    initialized(&home, &root);
    let before = artifacts(&root);
    std::fs::write(home.join("validators.toml"), config("deny-gate", "")).unwrap();
    let mut arguments = args("gate", &root);
    arguments.push("--json".to_string());

    let result = run_cli(&arguments);

    assert_ne!(result.code, 0);
    let report: serde_json::Value = serde_json::from_str(&result.stdout).unwrap();
    assert_eq!(
        report["data"]["validators"][0]["details"][0]["issue"],
        "gate audit finding"
    );
    assert_eq!(artifacts(&root), before);
    assert!(!root.join(".grove/transaction").exists());
    assert!(!root.join(".grove/transaction-cleanup").exists());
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
fn config_dir_uses_canonical_parent_for_child_path() {
    let _helper_cleanup = HelperCleanup::new();
    let _lock = ENVIRONMENT
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let target = temp_path("canonical target");
    let child = target.join("child");
    let root = temp_path("canonical project");
    std::fs::create_dir(&child).unwrap();
    let home = child.join("..");
    let _environment = Environment::set(&home);
    let configuration = format!(
        "[[validators]]\nname=\"capture\"\ncommand=[\"{}\",\"capture\",\"${{config_dir}}/canonical request.json\"]\n",
        quoted(&helper())
    );
    std::fs::write(target.join("validators.toml"), configuration).unwrap();
    assert_eq!(run_cli(&args("init", &root)).code, 0);
    assert!(target.join("canonical request.json").is_file());
}

#[test]
fn validator_fragments_follow_source_order_and_per_file_config_directory() {
    let _helper_cleanup = HelperCleanup::new();
    let _lock = ENVIRONMENT
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let home = temp_path("fragment order home");
    let root = temp_path("fragment order project");
    let _environment = Environment::set(&home);
    initialized(&home, &root);
    let fragments = home.join("validators.d");
    std::fs::create_dir(&fragments).unwrap();
    let command = quoted(&helper());
    std::fs::write(
        home.join("validators.toml"),
        format!(
            "[[validators]]\nname=\"main-first\"\ncommand=[\"{command}\",\"record\",\"${{config_dir}}/main.txt\",\"main-first\",\"allow\"]\n\
             [[validators]]\nname=\"main-second\"\ncommand=[\"{command}\",\"record\",\"${{config_dir}}/main.txt\",\"main-second\",\"allow\"]\n"
        ),
    )
    .unwrap();
    std::fs::write(
        fragments.join("20-second.toml"),
        format!(
            "[[validators]]\nname=\"fragment-second\"\ncommand=[\"{command}\",\"record\",\"${{config_dir}}/fragments.txt\",\"fragment-second\",\"allow\"]\n"
        ),
    )
    .unwrap();
    std::fs::write(
        fragments.join("10-first.toml"),
        format!(
            "[[validators]]\nname=\"fragment-first\"\ncommand=[\"{command}\",\"record\",\"${{config_dir}}/fragments.txt\",\"fragment-first\",\"allow\"]\n"
        ),
    )
    .unwrap();
    std::fs::write(fragments.join("00-ignored.txt"), b"invalid").unwrap();
    std::fs::create_dir(fragments.join("05-nested.toml")).unwrap();

    let result = run_cli(&args("validate", &root));

    assert_eq!(result.code, 0, "{}", result.err_rendered(false));
    assert_eq!(
        std::fs::read_to_string(home.join("main.txt")).unwrap(),
        "main-first\nmain-second\n"
    );
    assert_eq!(
        std::fs::read_to_string(fragments.join("fragments.txt")).unwrap(),
        "fragment-first\nfragment-second\n"
    );

    std::fs::write(home.join("validators.toml"), " \n\t").unwrap();
    std::fs::remove_file(fragments.join("fragments.txt")).unwrap();
    let blank = run_cli(&args("validate", &root));
    assert_eq!(blank.code, 0, "{}", blank.err_rendered(false));
    assert_eq!(
        std::fs::read_to_string(fragments.join("fragments.txt")).unwrap(),
        "fragment-first\nfragment-second\n"
    );

    std::fs::remove_file(home.join("validators.toml")).unwrap();
    std::fs::remove_file(fragments.join("fragments.txt")).unwrap();
    let missing = run_cli(&args("validate", &root));
    assert_eq!(missing.code, 0, "{}", missing.err_rendered(false));
    assert_eq!(
        std::fs::read_to_string(fragments.join("fragments.txt")).unwrap(),
        "fragment-first\nfragment-second\n"
    );
}

#[test]
fn validator_fragment_symlink_uses_canonical_target_directory() {
    let _helper_cleanup = HelperCleanup::new();
    let _lock = ENVIRONMENT
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let home = temp_path("fragment symlink home");
    let target = temp_path("fragment symlink target");
    let root = temp_path("fragment symlink project");
    let _environment = Environment::set(&home);
    initialized(&home, &root);
    let fragments = home.join("validators.d");
    std::fs::create_dir(&fragments).unwrap();
    let target_config = target.join("fragment.toml");
    std::fs::write(
        &target_config,
        format!(
            "[[validators]]\nname=\"capture\"\ncommand=[\"{}\",\"capture\",\"${{config_dir}}/fragment request.json\"]\n",
            quoted(&helper())
        ),
    )
    .unwrap();
    if !symlink_file(&target_config, &fragments.join("10-linked.toml")) {
        return;
    }

    let result = run_cli(&args("validate", &root));

    assert_eq!(result.code, 0, "{}", result.err_rendered(false));
    assert!(target.join("fragment request.json").is_file());
}

#[test]
fn project_scope_uses_only_exact_registered_name_for_validate_and_mutation() {
    let _helper_cleanup = HelperCleanup::new();
    let _lock = ENVIRONMENT
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let home = temp_path("project scope home");
    let root = temp_path("project scope root");
    let _environment = Environment::set(&home);
    initialized(&home, &root);
    write_registry(&home, "registered-project", &root);
    let record = quoted(&home.join("scope.txt"));
    let command = quoted(&helper());
    let root_scope = quoted(&root);
    let basename = root.file_name().unwrap().to_string_lossy();
    std::fs::write(
        home.join("validators.toml"),
        format!(
            "[[validators]]\nname=\"global\"\ncommand=[\"{command}\",\"record\",\"{record}\",\"global\",\"allow\"]\n\
             [[validators]]\nname=\"registered\"\nproject=\"registered-project\"\ncommand=[\"{command}\",\"record\",\"{record}\",\"registered\",\"deny\"]\n\
             [[validators]]\nname=\"path\"\nproject=\"{root_scope}\"\ncommand=[\"{command}\",\"record\",\"{record}\",\"path\",\"deny\"]\n\
             [[validators]]\nname=\"basename\"\nproject=\"{basename}\"\ncommand=[\"{command}\",\"record\",\"{record}\",\"basename\",\"deny\"]\n"
        ),
    )
    .unwrap();
    let registry_before = std::fs::read(home.join("projects.toml")).unwrap();

    let validation = run_cli(&args("validate", &root));

    assert_eq!(validation.code, 3);
    assert_eq!(
        std::fs::read_to_string(home.join("scope.txt")).unwrap(),
        "global\nregistered\n"
    );
    assert_eq!(
        std::fs::read(home.join("projects.toml")).unwrap(),
        registry_before
    );

    std::fs::remove_file(home.join("scope.txt")).unwrap();
    let before = artifacts(&root);
    let mutation = run_cli(&args("render", &root));
    assert_ne!(mutation.code, 0);
    assert_eq!(mutation.diags[0].code, Code::Invariant);
    assert_eq!(artifacts(&root), before);
    assert_eq!(
        std::fs::read_to_string(home.join("scope.txt")).unwrap(),
        "global\nregistered\n"
    );
}

#[test]
fn unavailable_registry_skips_scoped_validators_without_hiding_globals() {
    let _helper_cleanup = HelperCleanup::new();
    let _lock = ENVIRONMENT
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let home = temp_path("registry fallback home");
    let root = temp_path("registry fallback root");
    let _environment = Environment::set(&home);
    initialized(&home, &root);
    let record = quoted(&home.join("fallback.txt"));
    let command = quoted(&helper());
    std::fs::write(
        home.join("validators.toml"),
        format!(
            "[[validators]]\nname=\"global\"\ncommand=[\"{command}\",\"record\",\"{record}\",\"global\",\"allow\"]\n\
             [[validators]]\nname=\"scoped\"\nproject=\"registered-project\"\ncommand=[\"{command}\",\"record\",\"{record}\",\"scoped\",\"deny\"]\n"
        ),
    )
    .unwrap();

    for registry in [None, Some("[[projects]\n")] {
        match registry {
            Some(contents) => std::fs::write(home.join("projects.toml"), contents).unwrap(),
            None => {
                let _ = std::fs::remove_file(home.join("projects.toml"));
            }
        }
        let registry_before = std::fs::read(home.join("projects.toml")).ok();
        let mut arguments = args("validate", &root);
        arguments.push("--json".to_string());

        let result = run_cli(&arguments);

        assert_eq!(result.code, 0);
        let output: serde_json::Value = serde_json::from_str(&result.stdout).unwrap();
        assert_eq!(
            output["data"]["validators"],
            serde_json::json!([{"name": "global", "status": "allow", "details": []}])
        );
        assert!(output["diagnostics"].as_array().unwrap().is_empty());
        assert_eq!(
            std::fs::read(home.join("projects.toml")).ok(),
            registry_before
        );
    }
    assert_eq!(
        std::fs::read_to_string(home.join("fallback.txt")).unwrap(),
        "global\nglobal\n"
    );
}

#[test]
fn duplicate_names_are_rejected_only_when_their_scopes_are_active_together() {
    let _helper_cleanup = HelperCleanup::new();
    let _lock = ENVIRONMENT
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let home = temp_path("duplicate scope home");
    let root = temp_path("duplicate scope root");
    let _environment = Environment::set(&home);
    initialized(&home, &root);
    write_registry(&home, "alpha", &root);
    let command = quoted(&helper());
    std::fs::write(
        home.join("validators.toml"),
        format!(
            "[[validators]]\nname=\"shared\"\nproject=\"alpha\"\ncommand=[\"{command}\",\"allow\"]\n\
             [[validators]]\nname=\"shared\"\nproject=\"beta\"\ncommand=[\"{command}\",\"deny\"]\n"
        ),
    )
    .unwrap();
    assert_eq!(run_cli(&args("validate", &root)).code, 0);

    let fragments = home.join("validators.d");
    std::fs::create_dir(&fragments).unwrap();
    std::fs::write(
        fragments.join("duplicate.toml"),
        format!("[[validators]]\nname=\"shared\"\ncommand=[\"{command}\",\"allow\"]\n"),
    )
    .unwrap();
    let duplicate = run_cli(&args("validate", &root));
    assert_eq!(duplicate.code, 1);
    assert!(duplicate
        .stdout
        .contains("duplicate validator name 'shared'"));

    std::fs::remove_file(fragments.join("duplicate.toml")).unwrap();
    std::fs::write(
        fragments.join("malformed.toml"),
        "[[validators]]\nname=\"inactive\"\nproject=\"beta\"\ncommand=[]\n",
    )
    .unwrap();
    assert_eq!(run_cli(&args("validate", &root)).code, 1);

    std::fs::write(
        fragments.join("malformed.toml"),
        format!(
            "[[validators]]\nname=\"blank\"\nproject=\"  \"\ncommand=[\"{command}\",\"allow\"]\n"
        ),
    )
    .unwrap();
    assert_eq!(run_cli(&args("validate", &root)).code, 1);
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
