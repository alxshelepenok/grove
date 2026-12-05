use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::Duration;

fn input() -> Vec<u8> {
    let mut input = Vec::new();
    std::io::stdin().read_to_end(&mut input).unwrap();
    input
}

fn verdict(decision: &str, diagnostics: &str) {
    input();
    print!(
        "{{\"version\":1,\"decision\":\"{decision}\",\"diagnostics\":{diagnostics}}}"
    );
}

fn state_lock(input: &[u8]) -> String {
    let text = std::str::from_utf8(input).unwrap();
    let start = text
        .find("\"name\":\"state.lock\",\"present\":true")
        .and_then(|index| text[index..].find("\"bytes\":[").map(|next| index + next + 9))
        .unwrap();
    let end = start + text[start..].find(']').unwrap();
    let bytes = text[start..end]
        .split(',')
        .filter(|value| !value.is_empty())
        .map(|value| value.parse::<u8>().unwrap())
        .collect::<Vec<_>>();
    String::from_utf8(bytes).unwrap()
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
        "deny" => verdict("deny", "[{\"text\":\"fixture denied\"}]"),
        "deny-details" => verdict(
            "deny",
            "[{\"text\":\"fixture denied\",\"details\":{\"rule\":\"one\"}}]",
        ),
        "diagnostic-flood" => verdict(
            "deny",
            "[{\"text\":\"one\"},{\"text\":\"two\"},{\"text\":\"three\"}]",
        ),
        "diagnostic-large" => verdict(
            "deny",
            "[{\"text\":\"abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyz\"}]",
        ),
        "diagnostic-unknown" => verdict("deny", "[{\"text\":\"one\",\"other\":true}]"),
        "diagnostic-bad-details" => {
            verdict("deny", "[{\"text\":\"one\",\"details\":{\"rule\":1}}]")
        }
        "allow-diagnostics" => verdict("allow", "[{\"text\":\"one\"}]"),
        "deny-empty" => verdict("deny", "[]"),
        "environment" => {
            let unexpected = std::env::vars()
                .any(|(key, _)| key != "SYSTEMROOT" && key != "SystemRoot");
            if unexpected {
                std::process::exit(8);
            }
            verdict("allow", "[]");
        }
        "capture" => {
            let path = std::env::args().nth(2).unwrap();
            let mut input = Vec::new();
            std::io::stdin().read_to_end(&mut input).unwrap();
            std::fs::write(path, input).unwrap();
            verdict("allow", "[]");
        }
        "deny-active-state" => {
            let state = state_lock(&input());
            if state.contains("ACTIVE_POLICY_VIOLATION") && !state.contains(":archive\nq Q-01") {
                print!(
                    "{{\"version\":1,\"decision\":\"deny\",\"diagnostics\":[{{\"text\":\"active policy violation\"}}]}}"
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
                    "{{\"version\":1,\"decision\":\"deny\",\"diagnostics\":[{{\"text\":\"archived policy violation\"}}]}}"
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
                    verdict("allow", "[]");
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
                verdict("deny", "[{\"text\":\"ordered denial\"}]");
            } else {
                verdict("allow", "[]");
            }
        }
        _ => {
            let mut input = Vec::new();
            std::io::stdin().read_to_end(&mut input).unwrap();
            if input.is_empty() {
                std::process::exit(9);
            }
            verdict("allow", "[]");
        }
    }
}
