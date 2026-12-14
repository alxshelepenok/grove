use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static DIRECTORY_SEQUENCE: AtomicU64 = AtomicU64::new(0);

struct TestDirectory {
    path: PathBuf,
}

impl TestDirectory {
    fn new(label: &str) -> Self {
        loop {
            let sequence = DIRECTORY_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "grove-cli-{label}-{}-{sequence}",
                std::process::id()
            ));
            if std::fs::create_dir(&path).is_ok() {
                return Self { path };
            }
        }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn run(arguments: &[String]) -> Output {
    let home = TestDirectory::new("home");
    Command::new(env!("CARGO_BIN_EXE_grove"))
        .args(arguments)
        .env("GROVE_HOME", home.path())
        .env_remove("GROVE_PROJECT")
        .output()
        .expect("run grove")
}

fn arg(value: impl Into<String>) -> String {
    value.into()
}

fn root_arg(root: &Path) -> String {
    format!("--root={}", root.display())
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn global_flags_work_on_either_side_of_the_command() {
    let root = TestDirectory::new("either-side");
    let root_flag = root_arg(root.path());

    assert_success(&run(&[
        root_flag.clone(),
        arg("--no-render"),
        arg("init"),
        arg("--quiet"),
    ]));

    let add = run(&[
        root_flag.clone(),
        arg("add"),
        arg("q"),
        arg("--title=pre-command root"),
        arg("--no-render"),
    ]);
    assert_success(&add);
    assert_eq!(
        String::from_utf8_lossy(&add.stdout).trim(),
        "ID: Q-01\nKind: q"
    );

    let show = run(&[arg("show"), arg("Q-01"), arg("--json=false"), root_flag]);
    assert_success(&show);
    assert!(String::from_utf8_lossy(&show.stdout).contains("pre-command root"));
}

#[test]
fn duplicate_global_flags_use_the_last_value() {
    let first = TestDirectory::new("duplicate-first");
    let second = TestDirectory::new("duplicate-second");
    let booleans = TestDirectory::new("duplicate-booleans");
    let first_root = root_arg(first.path());
    let second_root = root_arg(second.path());
    let booleans_root = root_arg(booleans.path());

    assert_success(&run(&[
        arg("init"),
        first_root.clone(),
        arg("--no-render"),
        arg("--quiet"),
    ]));
    assert_success(&run(&[
        arg("init"),
        second_root.clone(),
        arg("--no-render"),
        arg("--quiet"),
    ]));
    assert_success(&run(&[
        arg("add"),
        arg("q"),
        arg("--title=selected"),
        second_root.clone(),
        arg("--no-render"),
    ]));

    let output = run(&[
        first_root,
        arg("--json"),
        arg("list"),
        arg("q"),
        second_root,
        arg("--json=false"),
    ]);
    assert_success(&output);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("selected"));
    assert!(!stdout.trim_start().starts_with('{'));

    let booleans_output = run(&[
        arg("--quiet"),
        arg("--no-render=false"),
        arg("init"),
        booleans_root,
        arg("--quiet=false"),
        arg("--no-render"),
    ]);
    assert_success(&booleans_output);
    let booleans_stdout = String::from_utf8_lossy(&booleans_output.stdout);
    assert!(booleans_stdout.contains("Diagnostics:"));
    assert!(booleans_stdout.contains("Issue: initialised"));
    assert!(booleans_output.stderr.is_empty());
    assert!(!booleans.path().join(".grove/index.md").exists());
}

#[test]
fn invalid_and_hostile_arguments_return_without_unwinding() {
    let invalid_root = TestDirectory::new("invalid-root");
    std::fs::write(invalid_root.path().join("not-a-directory"), "x").expect("write marker");

    let invalid = run(&[
        format!(
            "--root={}",
            invalid_root.path().join("not-a-directory").display()
        ),
        arg("status"),
    ]);
    assert!(!invalid.status.success());
    assert_ne!(invalid.status.code(), Some(101));
    assert!(invalid.stderr.is_empty());
    let stdout = String::from_utf8_lossy(&invalid.stdout);
    assert!(stdout.contains("Diagnostics:"));
    assert!(stdout.contains("Code: SYSTEM"));

    let hostile = run(&[arg("bad:command")]);
    assert!(!hostile.status.success());
    assert_ne!(hostile.status.code(), Some(101));
    let stderr = String::from_utf8_lossy(&hostile.stderr);
    assert!(stderr.contains("error INTERFACE unknown command"));
    assert!(stderr.contains("command=bad:command"));

    let root = TestDirectory::new("hostile-positional");
    let root_flag = root_arg(root.path());
    assert_success(&run(&[
        arg("init"),
        root_flag.clone(),
        arg("--quiet"),
        arg("--no-render"),
    ]));
    let hostile_positional = run(&[
        arg("add"),
        arg("q"),
        arg("bad:argument"),
        arg("--title=x"),
        root_flag,
    ]);
    assert!(!hostile_positional.status.success());
    assert_ne!(hostile_positional.status.code(), Some(101));
    assert!(hostile_positional.stderr.is_empty());
    let stdout = String::from_utf8_lossy(&hostile_positional.stdout);
    assert!(stdout.contains("Argument: bad:argument"));
}

#[test]
fn mutation_results_share_the_canonical_envelope() {
    let root = TestDirectory::new("mutation-results");
    let root_flag = root_arg(root.path());

    let init = run(&[
        arg("init"),
        root_flag.clone(),
        arg("--quiet"),
        arg("--no-render"),
        arg("--json"),
    ]);
    assert_success(&init);
    assert_eq!(
        String::from_utf8_lossy(&init.stdout),
        r#"{"version":1,"command":"init","exitCode":0,"data":null,"diagnostics":[]}"#
    );

    let add = run(&[
        arg("add"),
        arg("q"),
        arg("--title=canonical"),
        root_flag.clone(),
        arg("--no-render"),
        arg("--json"),
    ]);
    assert_success(&add);
    assert_eq!(
        String::from_utf8_lossy(&add.stdout),
        r#"{"version":1,"command":"add","exitCode":0,"data":{"id":"Q-01","kind":"q"},"diagnostics":[]}"#
    );

    let rejected = run(&[
        arg("set"),
        arg("Q-01"),
        arg("unsupported=value"),
        root_flag,
        arg("--json"),
    ]);
    assert_eq!(rejected.status.code(), Some(1));
    assert!(rejected.stderr.is_empty());
    assert_eq!(
        String::from_utf8_lossy(&rejected.stdout),
        r#"{"version":1,"command":"set","exitCode":1,"data":null,"diagnostics":[{"severity":"error","code":"INTERFACE","issue":"unsupported key unsupported"}]}"#
    );
}

#[test]
fn removed_commands_follow_unknown_command_contract() {
    for command in ["skill", "specification", "graph"] {
        let output = run(&[arg(command)]);
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.starts_with(&format!("error INTERFACE unknown command {command}\n")),
            "{stderr}"
        );
        assert!(stderr.contains("grove (graph-driven reasoning over verified evidence)"));
    }
}
