use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::Duration;

fn input() -> Vec<u8> {
    let mut input = Vec::new();
    std::io::stdin().read_to_end(&mut input).unwrap();
    input
}

fn result(decision: &str, diagnostics: &str) {
    input();
    print!(
        "{{\"version\":1,\"decision\":\"{decision}\",\"diagnostics\":{diagnostics}}}"
    );
}

fn state_lock_after(input: &[u8], offset: usize) -> (String, usize) {
    let text = std::str::from_utf8(input).unwrap();
    let entry = text[offset..]
        .find("\"name\":\"state.lock\"")
        .map(|index| offset + index)
        .unwrap();
    let value = entry + text[entry..].find("\"bytes\":").unwrap() + 8;
    if text[value..].starts_with("null") {
        return (String::new(), value + 4);
    }
    let start = value + 1;
    let end = start + text[start..].find(']').unwrap();
    let bytes = text[start..end]
        .split(',')
        .filter(|value| !value.is_empty())
        .map(|value| value.parse::<u8>().unwrap())
        .collect::<Vec<_>>();
    (String::from_utf8(bytes).unwrap(), end)
}

fn state_lock(input: &[u8]) -> String {
    state_lock_after(input, 0).0
}

fn policy_findings(state: &str) -> Vec<&'static str> {
    let mut findings = Vec::new();
    for _ in 0..state.matches("POLICY_VIOLATION").count() {
        findings.push(r#"{"issue":"policy violation","details":{"severity":"low"}}"#);
    }
    for _ in 0..state.matches("POLICY_WORSENED").count() {
        findings.push(r#"{"issue":"policy violation","details":{"severity":"high"}}"#);
    }
    findings
}

fn differential_result(input: &[u8]) {
    let text = std::str::from_utf8(input).unwrap();
    let (before, next) = state_lock_after(input, 0);
    let (candidate, _) = state_lock_after(input, next);
    let mut before_findings = policy_findings(&before);
    let candidate_findings = policy_findings(&candidate);
    let introduced = if text.contains(r#""mode":"full-state""#) {
        candidate_findings
    } else {
        candidate_findings
            .into_iter()
            .filter(|finding| {
                if let Some(index) = before_findings.iter().position(|old| old == finding) {
                    before_findings.remove(index);
                    false
                } else {
                    true
                }
            })
            .collect()
    };
    if introduced.is_empty() {
        print!("{}", r#"{"version":1,"decision":"allow","diagnostics":[]}"#);
    } else {
        print!(
            r#"{{"version":1,"decision":"deny","diagnostics":[{}]}}"#,
            introduced.join(",")
        );
    }
}

fn spawn_descendant(mode: &str) {
    let executable = std::env::current_exe().unwrap();
    Command::new(executable)
        .arg(mode)
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
}

fn spawn_descendant_with_path(mode: &str, path: &str) {
    let executable = std::env::current_exe().unwrap();
    Command::new(executable)
        .arg(mode)
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
}

fn flood(mut output: impl Write) {
    let bytes = [b'x'; 8192];
    loop {
        if output.write_all(&bytes).is_err() {
            return;
        }
    }
}

fn main() {
    let mode = std::env::args().nth(1).unwrap_or_else(|| "allow".to_string());
    match mode.as_str() {
        "child-sleep" => std::thread::sleep(Duration::from_secs(30)),
        "child-stdout" => flood(std::io::stdout()),
        "child-stderr" => flood(std::io::stderr()),
        "child-group-sleep" => {
            std::fs::write(std::env::args().nth(2).unwrap(), std::process::id().to_string()).unwrap();
            std::thread::sleep(Duration::from_secs(30));
        }
        "child-group-stdout" => {
            std::fs::write(std::env::args().nth(2).unwrap(), std::process::id().to_string()).unwrap();
            flood(std::io::stdout());
        }
        "timeout" => std::thread::sleep(Duration::from_secs(30)),
        "direct-pid-timeout" => {
            std::fs::write(std::env::args().nth(2).unwrap(), std::process::id().to_string()).unwrap();
            std::thread::sleep(Duration::from_secs(30));
        }
        "descendant-timeout" => {
            spawn_descendant("child-sleep");
            std::thread::sleep(Duration::from_secs(30));
        }
        "descendant-stdout" => {
            spawn_descendant("child-stdout");
            std::thread::sleep(Duration::from_secs(30));
        }
        "descendant-stderr" => {
            spawn_descendant("child-stderr");
            std::thread::sleep(Duration::from_secs(30));
        }
        "group-timeout" => {
            spawn_descendant_with_path("child-group-sleep", &std::env::args().nth(2).unwrap());
            std::thread::sleep(Duration::from_secs(30));
        }
        "group-stdout" => {
            spawn_descendant_with_path("child-group-stdout", &std::env::args().nth(2).unwrap());
            std::thread::sleep(Duration::from_secs(30));
        }
        "stdout-flood" => flood(std::io::stdout()),
        "stderr-flood" => flood(std::io::stderr()),
        "invalid-utf8" => {
            std::io::stdout().write_all(&[0xff]).unwrap();
        }
        "nonzero" => std::process::exit(7),
        "empty" => {}
        "malformed" => print!("{{"),
        "multiple" => print!("{{}} {{}}"),
        "duplicate" => print!(
            "{{\"version\":1,\"version\":1,\"decision\":\"allow\",\"diagnostics\":[]}}"
        ),
        "unknown-field" => print!(
            "{{\"version\":1,\"decision\":\"allow\",\"diagnostics\":[],\"other\":true}}"
        ),
        "bad-protocol" => {
            print!("{{\"protocol\":\"other\",\"decision\":\"allow\",\"diagnostics\":[]}}")
        }
        "missing-version" => print!("{{\"decision\":\"allow\",\"diagnostics\":[]}}"),
        "string-version" => {
            print!("{{\"version\":\"1\",\"decision\":\"allow\",\"diagnostics\":[]}}")
        }
        "float-version" => {
            print!("{{\"version\":1.0,\"decision\":\"allow\",\"diagnostics\":[]}}")
        }
        "unsupported-version" => {
            print!("{{\"version\":2,\"decision\":\"allow\",\"diagnostics\":[]}}")
        }
        "bad-decision" => print!(
            "{{\"version\":1,\"decision\":\"maybe\",\"diagnostics\":[]}}"
        ),
        "deny" => result("deny", "[{\"issue\":\"fixture denied\"}]"),
        "deny-gate" => {
            let request = String::from_utf8(input()).unwrap();
            if request.contains(r#""command":"gate""#) {
                print!("{}", r#"{"version":1,"decision":"deny","diagnostics":[{"issue":"gate audit finding"}]}"#);
            } else {
                print!("{}", r#"{"version":1,"decision":"allow","diagnostics":[]}"#);
            }
        }
        "deny-details" => result(
            "deny",
            "[{\"issue\":\"fixture denied\",\"details\":{\"rule\":\"one\"}}]",
        ),
        "differential" => differential_result(&input()),
        "diagnostic-flood" => result(
            "deny",
            "[{\"issue\":\"one\"},{\"issue\":\"two\"},{\"issue\":\"three\"}]",
        ),
        "diagnostic-many" => {
            input();
            print!("{{\"version\":1,\"decision\":\"deny\",\"diagnostics\":[");
            for index in 0..1_001 {
                if index > 0 {
                    print!(",");
                }
                print!("{{\"issue\":\"finding-{index}\"}}");
            }
            print!("]}}");
        }
        "diagnostic-large" => result(
            "deny",
            "[{\"issue\":\"abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyz\"}]",
        ),
        "diagnostic-unknown" => result("deny", "[{\"issue\":\"one\",\"other\":true}]"),
        "diagnostic-legacy-text" => result("deny", "[{\"text\":\"one\"}]"),
        "diagnostic-bad-details" => {
            result("deny", "[{\"issue\":\"one\",\"details\":{\"rule\":1}}]")
        }
        "allow-diagnostics" => result("allow", "[{\"issue\":\"one\"}]"),
        "deny-empty" => result("deny", "[]"),
        "environment" => {
            let unexpected = std::env::vars()
                .any(|(key, _)| key != "SYSTEMROOT" && key != "SystemRoot");
            if unexpected {
                std::process::exit(8);
            }
            result("allow", "[]");
        }
        "capture" => {
            let path = std::env::args().nth(2).unwrap();
            let mut input = Vec::new();
            std::io::stdin().read_to_end(&mut input).unwrap();
            std::fs::write(path, input).unwrap();
            result("allow", "[]");
        }
        "deny-active-state" => {
            let state = state_lock(&input());
            if state.contains("ACTIVE_POLICY_VIOLATION") && !state.contains(":archive\nq Q-01") {
                print!(
                    "{{\"version\":1,\"decision\":\"deny\",\"diagnostics\":[{{\"issue\":\"active policy violation\"}}]}}"
                );
            } else {
                print!(
                    "{{\"version\":1,\"decision\":\"allow\",\"diagnostics\":[]}}"
                );
            }
        }
        "deny-archived-state" => {
            let state = state_lock(&input());
            if state.contains(":archive") && state.contains("ARCHIVED_POLICY_VIOLATION") {
                print!(
                    "{{\"version\":1,\"decision\":\"deny\",\"diagnostics\":[{{\"issue\":\"archived policy violation\"}}]}}"
                );
            } else {
                print!(
                    "{{\"version\":1,\"decision\":\"allow\",\"diagnostics\":[]}}"
                );
            }
        }
        "block" => {
            input();
            let started = std::env::args().nth(2).unwrap();
            let release = std::env::args().nth(3).unwrap();
            std::fs::write(started, b"started").unwrap();
            for _ in 0..1_000 {
                if std::path::Path::new(&release).is_file() {
                    result("allow", "[]");
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            std::process::exit(10);
        }
        "record" => {
            let path = std::env::args().nth(2).unwrap();
            let label = std::env::args().nth(3).unwrap();
            let decision = std::env::args().nth(4).unwrap();
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .unwrap();
            writeln!(file, "{label}").unwrap();
            if decision == "deny" {
                result("deny", "[{\"issue\":\"ordered denial\"}]");
            } else {
                result("allow", "[]");
            }
        }
        _ => {
            let mut input = Vec::new();
            std::io::stdin().read_to_end(&mut input).unwrap();
            if input.is_empty() {
                std::process::exit(9);
            }
            result("allow", "[]");
        }
    }
}
