use grove_core::{run_cli, EXIT_OK};
use grove_desktop_lib::bridge::{
    run_read, run_read_with_output, run_write, ReadOutput, READ_COMMANDS, WRITE_COMMANDS,
};
use grove_desktop_lib::templates::{ui_dir, Templates};
use std::path::{Path, PathBuf};

mod common;

const SESSION: &str = "desktop-test-token";

fn tmpdir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "grove-desktop-wtest-{}-{}-{}",
        std::process::id(),
        tag,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn init_root(root: &Path) -> String {
    let r = run_cli(&["init".to_string(), format!("--root={}", root.display())]);
    assert_eq!(r.code, EXIT_OK, "init failed: {}", r.err_rendered(false));
    root.to_string_lossy().into_owned()
}

fn ok(root: &str, cmd: &str, args: &[&str]) -> String {
    let argv: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    run_write(root, SESSION, cmd, &argv).unwrap_or_else(|e| panic!("{cmd} {args:?} failed: {e}"))
}

fn packet_root(tag: &str) -> String {
    let root_path = tmpdir(tag);
    std::fs::create_dir_all(root_path.join(".grove")).unwrap();
    std::fs::write(
        root_path.join(".grove/state.lock"),
        r#"@grove 1
# AUTO-GENERATED. Do not edit. Use `grove` CLI.
# checksum: sha256:0000000000000000000000000000000000000000000000000000000000000000

g G-01 status=unverified fitness_kind=count t_created=2026-12-01T00:00:00Z t_updated=2026-12-01T00:00:00Z "Goal"
  fitness_target: 1

w W-01 type=feature status=ready cynefin=clear t_created=2026-12-01T00:00:00Z t_updated=2026-12-01T00:00:00Z "<script>ready & safe</script>"
  goals: G-01
  fitness: G-01=+1
  ac:
    | first line
    | second <b>line</b> & value
  why:
    | needed
  hypothesis:
    | expected
  evidence_strategy:
    | compare bytes
  plan:
    | build

w W-02 type=feature status=proposed cynefin=clear t_created=2026-12-01T00:00:00Z t_updated=2026-12-01T00:00:00Z "Not ready"
  goals: G-01
"#,
    )
    .unwrap();
    let root = root_path.to_string_lossy().into_owned();
    let repair = run_cli(&[
        "repair".to_string(),
        "--confirm".to_string(),
        format!("--root={root}"),
    ]);
    assert_eq!(
        repair.code,
        EXIT_OK,
        "repair failed: {}",
        repair.err_rendered(false)
    );
    root
}

#[test]
fn desktop_packet_text_matches_direct_cli_for_ready_and_not_ready_work() {
    let (_guard, _home) = common::isolated_grove_home("packet-text");
    let root = packet_root("packet-text");

    for id in ["W-01", "W-02"] {
        let args = [id.to_string()];
        let direct = run_cli(&[
            "packet".to_string(),
            id.to_string(),
            format!("--root={root}"),
        ]);
        assert_eq!(direct.code, EXIT_OK, "{}", direct.err_rendered(false));
        let bridged = run_read_with_output(&root, "packet", &args, ReadOutput::Text).unwrap();
        assert_eq!(bridged.as_bytes(), direct.out.as_bytes());
        assert!(bridged.contains("Definition of Ready:\n"));
    }

    let ready =
        run_read_with_output(&root, "packet", &["W-01".to_string()], ReadOutput::Text).unwrap();
    assert!(ready.contains("Title: <script>ready & safe</script>\n"));
    assert!(ready.contains("    - second <b>line</b> & value\n"));
    assert!(ready.contains("    - Ready: ⊤ (true)\n"));
    let templates = Templates::load(&ui_dir()).unwrap();
    let html = grove_desktop_lib::views::render_view(
        &templates,
        &root,
        "packet",
        &serde_json::json!({"id": "W-01"}),
    )
    .unwrap();
    assert!(html.contains("Title: &lt;script&gt;ready &amp; safe&lt;/script&gt;\n"));
    assert!(html.contains("    - second &lt;b&gt;line&lt;/b&gt; &amp; value\n"));
    assert!(!html.contains("<script>ready & safe</script>"));
    assert!(!html.contains("```json"));

    let not_ready =
        run_read_with_output(&root, "packet", &["W-02".to_string()], ReadOutput::Text).unwrap();
    assert!(not_ready.contains("    - Ready: ⊥ (false)\n"));
}

#[test]
fn text_read_output_preserves_bridge_command_and_flag_guards() {
    let root = packet_root("packet-text-guards");
    let denied_command = run_read_with_output(&root, "add", &[], ReadOutput::Text).unwrap_err();
    assert!(denied_command.contains("read bridge only allows"));

    for argument in ["--root=elsewhere", "--session=other", "--project=x"] {
        let denied = run_read_with_output(
            &root,
            "packet",
            &["W-01".to_string(), argument.to_string()],
            ReadOutput::Text,
        )
        .unwrap_err();
        assert!(denied.contains("flag not allowed on the read bridge"));
    }

    let json = run_read(&root, "packet", &["W-01".to_string()]).unwrap();
    let envelope: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(envelope["command"], "packet");
    assert_eq!(envelope["data"]["work"]["id"], "W-01");
}

#[test]
fn desktop_write_uses_external_validator_transaction_seam() {
    let (_guard, home) = common::isolated_grove_home("external-validator");
    let root_path = tmpdir("external-validator");
    let root = init_root(&root_path);
    let managed = ["state.lock", "index.md", "journal.log", "glossary.md"];
    let before: Vec<_> = managed
        .iter()
        .map(|name| std::fs::read(root_path.join(".grove").join(name)).ok())
        .collect();
    std::fs::write(
        home.join("validators.toml"),
        "[[validators]]\nname=\"missing\"\ncommand=[\"grove-validator-that-does-not-exist\"]\n",
    )
    .unwrap();
    let error = run_write(
        &root,
        SESSION,
        "add",
        &["q".to_string(), "--title=x".to_string()],
    )
    .unwrap_err();
    assert!(error.contains("Code: SYSTEM"));
    assert!(error.contains("Text: external validator execution failed"));
    let after: Vec<_> = managed
        .iter()
        .map(|name| std::fs::read(root_path.join(".grove").join(name)).ok())
        .collect();
    assert_eq!(after, before);
    assert!(!root_path.join(".grove/transaction").exists());
    assert!(!root_path.join(".grove/transaction-cleanup").exists());
}

#[test]
fn desktop_validate_read_bridge_preserves_state_and_json_contract() {
    let (_guard, home) = common::isolated_grove_home("validate-read");
    let root_path = tmpdir("validate-read");
    let root = init_root(&root_path);
    assert!(READ_COMMANDS.contains(&"validate"));
    let managed = ["state.lock", "index.md", "journal.log", "glossary.md"];
    let before = managed
        .iter()
        .map(|name| std::fs::read(root_path.join(".grove").join(name)).ok())
        .collect::<Vec<_>>();

    let pass = run_read(&root, "validate", &[]).unwrap();
    let pass_json: serde_json::Value = serde_json::from_str(&pass).unwrap();
    assert_eq!(pass_json["version"], 1);
    assert_eq!(pass_json["command"], "validate");
    assert_eq!(pass_json["exitCode"], 0);
    assert_eq!(pass_json["data"]["validators"], serde_json::json!([]));
    assert_eq!(pass_json["diagnostics"], serde_json::json!([]));
    assert_eq!(
        managed
            .iter()
            .map(|name| std::fs::read(root_path.join(".grove").join(name)).ok())
            .collect::<Vec<_>>(),
        before
    );

    let helper = home.join(if cfg!(windows) {
        "validator-helper.exe"
    } else {
        "validator-helper"
    });
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../core/tests/fixtures/external_validator_helper.rs");
    assert!(std::process::Command::new(
        std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into())
    )
    .arg(source)
    .arg("-o")
    .arg(&helper)
    .status()
    .unwrap()
    .success());
    let escaped = helper.to_string_lossy().replace('\\', "\\\\");
    std::fs::write(
        home.join("validators.toml"),
        format!("[[validators]]\nname=\"deny\"\ncommand=[\"{escaped}\",\"deny\"]\n"),
    )
    .unwrap();
    let denial = run_read(&root, "validate", &[]).unwrap_err();
    assert!(denial.contains("exited 3"));
    assert!(denial.contains("\"status\":\"deny\""));
    assert!(denial.contains("\"text\":\"fixture denied\""));
    assert!(denial.contains("\"diagnostics\":[]"));
    assert_eq!(
        managed
            .iter()
            .map(|name| std::fs::read(root_path.join(".grove").join(name)).ok())
            .collect::<Vec<_>>(),
        before
    );
    assert!(!root_path.join(".grove/transaction").exists());
    assert!(!root_path.join(".grove/transaction-cleanup").exists());
}

#[test]
fn write_bridge_rejects_non_whitelist_verbs() {
    let (_guard, _home) = common::isolated_grove_home("whitelist-reject");
    for cmd in [
        "show",
        "status",
        "init",
        "undo",
        "repair",
        "renumber",
        "handoff",
        "gate",
        "revalidate",
        "glossary",
        "promote",
        "render",
    ] {
        let err = run_write("x", SESSION, cmd, &[]).unwrap_err();
        assert!(
            err.contains("write bridge only allows"),
            "{cmd} should be refused by the whitelist, got: {err}"
        );
    }
}

#[test]
fn write_bridge_accepts_every_whitelisted_verb() {
    let (_guard, _home) = common::isolated_grove_home("whitelist-accept");
    let root = init_root(&tmpdir("whitelist"));
    for cmd in WRITE_COMMANDS {
        let args = match cmd {
            "add" => vec!["q".to_string(), "--title=wl".to_string()],
            "distill" | "archive" => vec!["G-99".to_string()],
            _ => vec!["W-99".to_string()],
        };
        match run_write(&root, SESSION, cmd, &args) {
            Ok(_) => {}
            Err(e) => assert!(
                !e.contains("write bridge only allows"),
                "{cmd} must pass the whitelist, got: {e}"
            ),
        }
    }
}

#[test]
fn write_bridge_rejects_blocked_flags() {
    let (_guard, _home) = common::isolated_grove_home("blocked-flags");
    let root = init_root(&tmpdir("flags"));
    for bad in [
        "--root",
        "--root=elsewhere",
        "--session",
        "--session=other",
        "--project",
        "--project=grove",
    ] {
        let args = vec!["q".to_string(), "--title=x".to_string(), bad.to_string()];
        let err = run_write(&root, SESSION, "add", &args).unwrap_err();
        assert!(
            err.contains("flag not allowed on the write bridge"),
            "{bad} should be refused, got: {err}"
        );
    }
}

#[test]
fn write_bridge_distill_archive_report_core_errors() {
    let (_guard, _home) = common::isolated_grove_home("da-error-report");
    let root = init_root(&tmpdir("da-errors"));
    let err = run_write(&root, SESSION, "distill", &["G-99".to_string()]).unwrap_err();
    assert!(err.contains("exited"), "exit code surfaced: {err}");
    assert!(err.contains("G-99"), "stderr surfaced verbatim: {err}");
    let err = run_write(&root, SESSION, "archive", &["G-99".to_string()]).unwrap_err();
    assert!(err.contains("exited"), "exit code surfaced: {err}");
}

#[test]
fn write_round_trip_per_verb() {
    let (_guard, _home) = common::isolated_grove_home("round-trip-home");
    let root = init_root(&tmpdir("round-trip"));

    let a = ok(&root, "add", &["a", "--title=Area"]);
    assert_eq!(a.trim(), "ID: A-01\nKind: a");
    let g = ok(
        &root,
        "add",
        &["g", "--title=Goal", "--area=A-01", "--fitness-kind=manual"],
    );
    assert_eq!(g.trim(), "ID: G-01\nKind: g");
    let w = ok(&root, "add", &["w", "--title=Work", "--goals=G-01"]);
    assert_eq!(w.trim(), "ID: W-01\nKind: w");
    let q = ok(&root, "add", &["q", "--title=Question"]);
    assert_eq!(q.trim(), "ID: Q-01\nKind: q");

    let shown = run_read(&root, "show", &["W-01".to_string()]).unwrap();
    assert!(shown.contains("W-01"), "add read back: {shown}");
    assert!(shown.contains("G-01"), "goals flag read back: {shown}");

    ok(&root, "set", &["W-01", "status=ready"]);
    let shown = run_read(&root, "show", &["W-01".to_string()]).unwrap();
    assert!(shown.contains("ready"), "set read back: {shown}");

    ok(&root, "field", &["W-01", "tags", "add", "desktop"]);
    let shown = run_read(&root, "show", &["W-01".to_string()]).unwrap();
    assert!(shown.contains("desktop"), "field tags read back: {shown}");

    ok(&root, "evidence", &["W-01", "round trip evidence line"]);
    let shown = run_read(&root, "show", &["W-01".to_string()]).unwrap();
    assert!(
        shown.contains("round trip evidence line"),
        "evidence read back: {shown}"
    );

    ok(&root, "fitness", &["W-01", "G-01", "+1"]);
    let shown = run_read(&root, "show", &["W-01".to_string()]).unwrap();
    assert!(shown.contains("G-01"), "fitness read back: {shown}");

    let lock_text =
        || std::fs::read_to_string(PathBuf::from(&root).join(".grove").join("state.lock")).unwrap();

    ok(&root, "link", &["Q-01", "asks", "G-01"]);
    assert!(
        lock_text().contains("e Q-01 asks G-01"),
        "link read back in lock"
    );

    ok(&root, "unlink", &["Q-01", "asks", "G-01"]);
    assert!(
        !lock_text().contains("e Q-01 asks G-01"),
        "unlink read back in lock"
    );

    let journal =
        std::fs::read_to_string(PathBuf::from(&root).join(".grove").join("journal.log")).unwrap();
    assert!(
        journal.contains(SESSION),
        "journal records carry the injected session token"
    );
}

#[test]
fn write_surfaces_guard_refusal_verbatim() {
    let (_guard, _home) = common::isolated_grove_home("guard-refusal");
    let root = init_root(&tmpdir("guard"));
    ok(&root, "add", &["w", "--title=Unguarded"]);
    let err = run_write(
        &root,
        SESSION,
        "set",
        &["W-01".to_string(), "status=progress".to_string()],
    )
    .unwrap_err();
    assert!(err.contains("exited 4"), "guard exit code surfaced: {err}");
    assert!(err.contains("DoR"), "DoR refusal surfaced verbatim: {err}");
    assert!(err.contains("W-01"), "refusal names the node: {err}");

    let err = run_write(
        &root,
        SESSION,
        "evidence",
        &["W-99".to_string(), "nope".to_string()],
    )
    .unwrap_err();
    assert!(
        err.contains("exited"),
        "not-found exit code surfaced: {err}"
    );
    assert!(err.contains("not found W-99"), "stderr verbatim: {err}");
}

#[test]
fn write_distill_archive_round_trip() {
    let (_guard, _home) = common::isolated_grove_home("distill-archive-home");
    let root = init_root(&tmpdir("distill-archive"));
    ok(&root, "add", &["a", "--title=Area"]);
    ok(
        &root,
        "add",
        &["g", "--title=Goal", "--area=A-01", "--fitness-kind=manual"],
    );
    ok(&root, "set", &["G-01", "status=verified"]);
    ok(&root, "distill", &["G-01", "--null"]);
    ok(&root, "archive", &["G-01"]);
    let lock =
        std::fs::read_to_string(PathBuf::from(&root).join(".grove").join("state.lock")).unwrap();
    let archive_section = lock
        .split(":archive")
        .nth(1)
        .expect("lock has an archive section");
    assert!(
        archive_section.contains("g G-01"),
        "goal archived after distill --null + archive: {archive_section}"
    );
}

#[test]
fn write_bridge_leaves_seeded_user_registry_untouched() {
    let _guard = common::grove_home_guard();
    let fake_profile = tmpdir("fake-profile");
    let seeded_dir = fake_profile.join(".grove");
    std::fs::create_dir_all(&seeded_dir).unwrap();
    let seeded_reg = seeded_dir.join("projects.toml");
    let seeded = "[[projects]]\nname = \"seeded\"\npath = \"C:/seeded/root\"\ncreated = \"2026-01-01T00:00:00Z\"\nlast_opened = \"2026-01-01T00:00:00Z\"\n\n";
    std::fs::write(&seeded_reg, seeded).unwrap();

    let grove_home = tmpdir("override-home");
    std::env::set_var("USERPROFILE", &fake_profile);
    std::env::set_var("HOME", &fake_profile);
    std::env::set_var("GROVE_HOME", &grove_home);

    let root = init_root(&tmpdir("isolated-root"));
    ok(&root, "add", &["q", "--title=registry isolation"]);
    run_read(&root, "status", &[]).unwrap();

    let after = std::fs::read_to_string(&seeded_reg).unwrap();
    assert_eq!(
        after, seeded,
        "seeded user registry stays byte-identical after bridge writes"
    );

    let used = std::fs::read_to_string(grove_home.join("projects.toml")).unwrap();
    assert!(
        used.contains("isolated-root"),
        "GROVE_HOME override registry received the upsert: {used}"
    );
}
