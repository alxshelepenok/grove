use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::Duration;

fn verdict(decision: &str, diagnostics: &str) {
    let mut input = Vec::new();
    std::io::stdin().read_to_end(&mut input).unwrap();
    print!(
        "{{\"protocol\":\"grove-candidate-validation-v1\",\"decision\":\"{decision}\",\"diagnostics\":{diagnostics}}}"
    );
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
            "{{\"protocol\":\"grove-candidate-validation-v1\",\"protocol\":\"grove-candidate-validation-v1\",\"decision\":\"allow\",\"diagnostics\":[]}}"
        ),
        "unknown-field" => print!(
            "{{\"protocol\":\"grove-candidate-validation-v1\",\"decision\":\"allow\",\"diagnostics\":[],\"other\":true}}"
        ),
        "bad-protocol" => {
            print!("{{\"protocol\":\"other\",\"decision\":\"allow\",\"diagnostics\":[]}}")
        }
        "bad-decision" => print!(
            "{{\"protocol\":\"grove-candidate-validation-v1\",\"decision\":\"maybe\",\"diagnostics\":[]}}"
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
