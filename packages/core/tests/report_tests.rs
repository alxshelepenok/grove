mod common;
#[allow(unused_imports)]
use common::*;
use grove_core::*;
use std::path::PathBuf;

const T_UNIFORM: &str = "2026-01-01T00:00:00Z";
const SESSION_PH: &str = "tokplaceholder";
const LOG_TS: [&str; 20] = [
    "2026-01-01T00:00:00Z",
    "2026-01-01T00:00:01Z",
    "2026-01-01T00:00:02Z",
    "2026-01-01T00:00:03Z",
    "2026-01-01T00:00:04Z",
    "2026-01-01T00:00:05Z",
    "2026-01-01T00:00:06Z",
    "2026-01-01T00:00:07Z",
    "2026-01-01T00:00:08Z",
    "2026-01-01T00:00:09Z",
    "2026-01-01T00:00:10Z",
    "2026-01-01T00:00:11Z",
    "2026-01-01T00:00:12Z",
    "2026-01-01T00:00:13Z",
    "2026-01-01T00:00:14Z",
    "2026-01-01T00:00:15Z",
    "2026-01-01T00:00:16Z",
    "2026-01-01T00:00:17Z",
    "2026-01-01T00:00:18Z",
    "2026-01-01T00:00:19Z",
];

fn tmpdir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "grove-core-report-test-{}-{}-{}",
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

fn normalize_placeholders(st: &mut State) {
    for n in st.nodes.values_mut() {
        for k in ["t_created", "t_updated"] {
            if n.attrs.get(k).map(|v| v.as_str()) == Some("<ts>") {
                n.attrs.insert(k.to_string(), T_UNIFORM.to_string());
            }
        }
        if n.attrs.get("session_at").map(|v| v.as_str()) == Some("<ts>") {
            n.attrs.insert("session_at".to_string(), utc_stamp_second());
        }
        if n.attrs.get("session").map(|v| v.as_str()) == Some("<session>") {
            n.attrs
                .insert("session".to_string(), SESSION_PH.to_string());
        }
    }
    for e in &mut st.edges {
        if e.t_created.as_deref() == Some("<ts>") {
            e.t_created = Some(T_UNIFORM.to_string());
        }
    }
}

fn normalize_out(s: &str, subs: &[(&str, &str)]) -> String {
    let mut out = s.to_string();
    for (from, to) in subs {
        out = out.replace(from, to);
    }
    out
}

fn dispatch_report(ctx: &CliCtx, cmd: &str, pos: &[String], kw: &[(String, String)]) -> OpResult {
    let result = match cmd {
        "deps" => cmd_deps(ctx, pos, kw),
        "impact" => cmd_impact(ctx, pos, kw),
        "path" => cmd_path(ctx, pos, kw),
        "triage" => cmd_triage(ctx, pos, kw),
        "dor" => cmd_dor(ctx, pos, kw),
        "show" => cmd_show(ctx, pos, kw),
        "list" => cmd_list(ctx, pos, kw),
        "status" => cmd_status(ctx, pos, kw),
        "log" => cmd_log(ctx, pos, kw),
        other => panic!("unexpected command {other}"),
    };
    grove_core::complete_op_result(cmd, ctx.json, result)
}

#[test]
fn show_labels_cover_every_record_kind_and_authored_field() {
    let kinds = [
        Kind::W,
        Kind::D,
        Kind::Q,
        Kind::B,
        Kind::G,
        Kind::T,
        Kind::Y,
        Kind::A,
    ];

    for (index, kind) in kinds.into_iter().enumerate() {
        let mut node = node(
            kind,
            &format!("{}-{:02}", kind.as_str().to_uppercase(), index + 1),
        );
        node.title = format!("{} record", kind.as_str());
        node.attrs
            .insert("t_created".to_string(), T_UNIFORM.to_string());
        node.attrs
            .insert("t_updated".to_string(), T_UNIFORM.to_string());
        for field in field_order(kind) {
            let value = match field_form(kind, field).unwrap() {
                Form::Prose => FieldValue::Prose(vec!["prose".to_string()]),
                Form::RefList => FieldValue::RefList(vec!["reference".to_string()]),
                Form::Single => FieldValue::Single("value".to_string()),
                Form::Fitness => {
                    FieldValue::Fitness([("G-01".to_string(), 1)].into_iter().collect())
                }
            };
            node.fields.insert((*field).to_string(), value);
        }

        let data = CommandValue::from_jval(&JVal::Obj(json_node_snapshot(&node)));
        let result = CommandResult::new("show", 0, data, Vec::new()).unwrap();
        let json = result.render(&JsonResultRenderer);
        let text = result.render(&NestedTextResultRenderer);

        assert!(json.contains("\"attrs\""));
        assert!(json.contains("\"t_created\""));
        assert!(json.contains("\"t_updated\""));
        assert!(text.contains("Attributes:"));
        assert!(text.contains("Created at:"));
        assert!(text.contains("Updated at:"));
        for field in field_order(kind) {
            assert!(json.contains(&format!("\"{field}\"")));
        }
        if kind == Kind::W {
            assert!(text.contains("Acceptance criteria:"));
            assert!(!text.contains("\n        Ac:"));
        }
        if kind == Kind::B {
            assert!(text.contains("Validation method:"));
            assert!(!text.contains("\n        Vm:"));
        }
    }
}

fn check_step(r: OpResult, sc: &serde_json::Value, i: usize, subs: &[(&str, &str)]) {
    assert_eq!(r.code as i64, step_exit(sc, i), "exit code step {i}");
    let quiet = step_args(sc, i).iter().any(|a| a == "--quiet");
    common::assert_json_output_diag_codes(&r.out);
    common::assert_rendered_diag_codes(&r.err_rendered(quiet));
    assert_eq!(
        normalize_out(&r.out, subs),
        step_field(sc, i, "stdout"),
        "stdout step {i}"
    );
    assert_eq!(
        normalize_out(&r.err_rendered(quiet), subs),
        step_field(sc, i, "stderr"),
        "stderr step {i}"
    );
}

fn run_golden(sc: &serde_json::Value, i: usize, tag: &str, extra_kw: &[(&str, &str)]) {
    let args = step_args(sc, i);
    let (mut ctx, pos, mut kw) = parse_args(&args[1..]);
    let d = tmpdir(tag);
    ctx.root = d.to_string_lossy().into_owned();
    std::fs::create_dir_all(ctx.devdir()).unwrap();
    let mut st = parse_fixture(&step_field(sc, i - 1, "lock")).unwrap();
    normalize_placeholders(&mut st);
    std::fs::write(ctx.lockpath(), serialize(&st)).unwrap();
    let journal = step_field(sc, i - 1, "journal");
    if !journal.is_empty() {
        std::fs::write(ctx.journalpath(), journal).unwrap();
    }
    for (k, v) in extra_kw {
        kw.push((k.to_string(), v.to_string()));
    }
    let r = dispatch_report(&ctx, &args[0], &pos, &kw);
    check_step(r, sc, i, &[(T_UNIFORM, "<ts>"), (SESSION_PH, "<session>")]);
}

fn retime_next_log(st: &mut State) {
    let cases = [
        ("A-01", LOG_TS[1], LOG_TS[1]),
        ("G-01", LOG_TS[2], LOG_TS[2]),
        ("B-01", LOG_TS[14], LOG_TS[17]),
        ("W-01", LOG_TS[3], LOG_TS[19]),
        ("W-02", LOG_TS[8], LOG_TS[18]),
    ];
    for (id, tc, tu) in cases {
        let n = st.nodes.get_mut(id).unwrap();
        n.attrs.insert("t_created".to_string(), tc.to_string());
        n.attrs.insert("t_updated".to_string(), tu.to_string());
    }

    let edge_ts: [(&str, &str, usize); 3] = [
        ("W-01", "W-02", 13),
        ("B-01", "W-01", 15),
        ("B-01", "W-02", 16),
    ];
    for e in &mut st.edges {
        if let Some((_, _, idx)) = edge_ts.iter().find(|(f, t, _)| *f == e.from && *t == e.to) {
            e.t_created = Some(LOG_TS[*idx].to_string());
        }
    }
}

fn retime_next_log_journal(journal: &str) -> String {
    let mut out = String::new();
    for (idx, line) in journal.lines().enumerate() {
        let t = LOG_TS[idx + 1];
        out.push_str(&line.replace("\"ts\":\"<ts>\"", &format!("\"ts\":\"{}\"", t)));
        out.push('\n');
    }
    out
}

fn run_next_log_golden(sc: &serde_json::Value, i: usize, tag: &str) {
    let args = step_args(sc, i);
    let (mut ctx, pos, kw) = parse_args(&args[1..]);
    let d = tmpdir(tag);
    ctx.root = d.to_string_lossy().into_owned();
    std::fs::create_dir_all(ctx.devdir()).unwrap();
    let mut st = parse_fixture(&step_field(sc, i - 1, "lock")).unwrap();
    normalize_placeholders(&mut st);
    retime_next_log(&mut st);
    std::fs::write(ctx.lockpath(), serialize(&st)).unwrap();
    let journal = step_field(sc, i - 1, "journal");
    if !journal.is_empty() {
        std::fs::write(ctx.journalpath(), retime_next_log_journal(&journal)).unwrap();
    }
    let r = dispatch_report(&ctx, &args[0], &pos, &kw);
    let mut subs: Vec<(&str, &str)> = LOG_TS.iter().rev().map(|t| (*t, "<ts>")).collect();
    subs.push((SESSION_PH, "<session>"));
    check_step(r, sc, i, &subs);
}

#[test]
fn golden_triage_text_and_json() {
    let sc = corpus_json("triage");
    let n = scenario_len(&sc);
    run_golden(&sc, n - 2, "triage-text", &[]);
    run_golden(&sc, n - 1, "triage-json", &[]);
}

#[test]
fn golden_status_sessions_tokens() {
    let sc = corpus_json("sessions");
    run_golden(&sc, 10, "status-alice", &[]);
    run_golden(&sc, 11, "status-bob", &[]);
    run_golden(&sc, 16, "status-final", &[]);
}

#[test]
fn golden_status_wip_i4_session_placeholder() {
    let sc = corpus_json("wip-i4");
    let n = scenario_len(&sc);
    run_golden(&sc, n - 1, "wip-i4-status", &[("session", SESSION_PH)]);
}

#[test]
fn golden_show_field_ops() {
    let sc = corpus_json("field-ops");
    run_golden(&sc, 10, "field-ops-show", &[]);
}

#[test]
fn golden_show_staging_overwrite() {
    let sc = corpus_json("staging-overwrite");
    run_golden(&sc, 14, "staging-show-g", &[]);
    run_golden(&sc, 15, "staging-show-w", &[]);
}

#[test]
fn golden_show_w_lifecycle() {
    let sc = corpus_json("w-lifecycle");
    run_golden(&sc, 16, "wlc-show-g13", &[]);
    run_golden(&sc, 18, "wlc-show-g15", &[]);
}

#[test]
fn golden_next_log_readonly_steps() {
    let sc = corpus_json("next-log");
    for i in 45..53 {
        run_golden(&sc, i, &format!("next-log-{i}"), &[]);
    }
}

#[test]
fn golden_next_log_log_steps() {
    let sc = corpus_json("next-log");
    for i in 53..scenario_len(&sc) {
        run_next_log_golden(&sc, i, &format!("next-log-{i}"));
    }
}

const GT_LOCK: &str = r#"@grove 1
# AUTO-GENERATED. Do not edit. Use `grove` CLI.
# checksum: sha256:0f6fe917b6515f635b083a86b0779c0ec24314299af163dc85e091a1ae3589da
g G-01 status=unverified fitness=1/1 t_created=2026-07-19T18:12:13Z t_updated=2026-07-19T18:12:13Z "Goal"
  area: A-01

w W-01 type=feature status=progress cynefin=clear session=tok-abc session_at=2026-07-19T18:12:23Z t_created=2026-07-19T18:12:14Z t_updated=2026-07-19T18:12:23Z "Alpha"
  goals: G-01
  theme: T-01
  fitness: G-01=+1
  surface: src/a.jl, src/b.jl
  ac:
    | first ac
    | second ac
  hypothesis:
    | h
  evidence_strategy:
    | e

t T-01 status=open t_created=2026-07-19T18:12:13Z t_updated=2026-07-19T18:12:13Z "Topic"

a A-01 status=present t_created=2026-07-19T18:12:12Z t_updated=2026-07-19T18:12:12Z "Area"
"#;

fn gt_ctx(tag: &str) -> CliCtx {
    let d = tmpdir(tag);
    let ctx = CliCtx::new(d.to_string_lossy().into_owned());
    std::fs::create_dir_all(ctx.devdir()).unwrap();
    let st = parse_fixture(GT_LOCK).unwrap();
    std::fs::write(ctx.lockpath(), serialize(&st)).unwrap();
    ctx
}

#[test]
fn show_json_snapshot_matches_julia_ground_truth() {
    let mut ctx = gt_ctx("show-json-gt");
    ctx.json = true;
    let r = complete_op_result("show", true, cmd_show(&ctx, &["W-01".to_string()], &[]));
    assert_eq!(r.code, EXIT_OK);
    assert_eq!(
        r.out,
        "{\"version\":1,\"command\":\"show\",\"exitCode\":0,\"data\":{\"record\":{\"kind\":\"w\",\"fields\":{\"theme\":\"T-01\",\"evidence_strategy\":[\"e\"],\"fitness\":{\"G-01\":1},\"ac\":[\"first ac\",\"second ac\"],\"hypothesis\":[\"h\"],\"goals\":[\"G-01\"],\"surface\":[\"src/a.jl\",\"src/b.jl\"]},\"status\":\"progress\",\"archived\":false,\"attrs\":{\"session_at\":\"2026-07-19T18:12:23Z\",\"t_created\":\"2026-07-19T18:12:14Z\",\"t_updated\":\"2026-07-19T18:12:23Z\",\"session\":\"tok-abc\"},\"id\":\"W-01\",\"cynefin\":\"clear\",\"title\":\"Alpha\",\"type\":\"feature\"}},\"diagnostics\":[]}"
    );
}

#[test]
fn status_json_match_and_stale_match_julia_ground_truth() {
    let mut ctx = gt_ctx("status-json-gt");
    let mut st = parse_fixture(&std::fs::read_to_string(ctx.lockpath()).unwrap()).unwrap();
    let fresh = format_unix_utc(unix_now() - 3600);
    if let Some(n) = st.nodes.get_mut("W-01") {
        n.attrs.insert("session_at".to_string(), fresh);
    }
    std::fs::write(ctx.lockpath(), serialize(&st)).unwrap();
    ctx.json = true;
    let r = complete_op_result(
        "status",
        true,
        cmd_status(&ctx, &[], &[("session".to_string(), "tok-abc".to_string())]),
    );
    assert_eq!(
        r.out,
        "{\"version\":1,\"command\":\"status\",\"exitCode\":0,\"data\":{\"progress\":[{\"id\":\"W-01\",\"title\":\"Alpha\",\"session\":\"tok-abc\",\"stale_for_agent\":false,\"session_detail\":\"  session=tok-abc\",\"options_hint\":\"\"}],\"alignment_triggers\":[],\"invariants\":{\"ok\":true,\"details\":[]}},\"diagnostics\":[]}"
    );
    let r = complete_op_result(
        "status",
        true,
        cmd_status(
            &ctx,
            &[],
            &[("session".to_string(), "someone-else".to_string())],
        ),
    );
    assert_eq!(
        r.out,
        "{\"version\":1,\"command\":\"status\",\"exitCode\":0,\"data\":{\"progress\":[{\"id\":\"W-01\",\"title\":\"Alpha\",\"session\":\"tok-abc\",\"stale_for_agent\":true,\"session_detail\":\"  session=tok-abc  [!= this session]\",\"options_hint\":\"resume, revert, or handoff the claim\"}],\"alignment_triggers\":[],\"invariants\":{\"ok\":true,\"details\":[]}},\"diagnostics\":[]}"
    );
}

fn empty_ctx(tag: &str) -> CliCtx {
    let d = tmpdir(tag);
    let ctx = CliCtx::new(d.to_string_lossy().into_owned());
    std::fs::create_dir_all(ctx.devdir()).unwrap();
    std::fs::write(ctx.lockpath(), serialize(&State::default())).unwrap();
    ctx
}

#[test]
fn diagnostic_and_usage_error_paths() {
    let ctx = empty_ctx("errors");
    let r = cmd_deps(&ctx, &[], &[]);
    assert_eq!(
        (r.code, r.out.as_str(), r.err_rendered(false).as_str()),
        (1, "", "error INTERFACE deps requires a node id\n")
    );
    let r = cmd_impact(&ctx, &[], &[]);
    assert_eq!(
        (r.code, r.out.as_str(), r.err_rendered(false).as_str()),
        (1, "", "error INTERFACE impact requires a node id\n")
    );
    let r = cmd_show(&ctx, &[], &[]);
    assert_eq!(
        (r.code, r.out.as_str(), r.err_rendered(false).as_str()),
        (1, "", "error INTERFACE show requires a node id\n")
    );
    let r = cmd_show(&ctx, &["W-99".to_string()], &[]);
    assert_eq!(
        (r.code, r.out.as_str(), r.err_rendered(false).as_str()),
        (5, "", "error INTERFACE not found W-99\n")
    );
    let r = cmd_dor(&ctx, &[], &[]);
    assert_eq!(
        (r.code, r.out.as_str(), r.err_rendered(false).as_str()),
        (1, "", "error INTERFACE dor requires a work id\n")
    );
    let r = cmd_dor(&ctx, &["W-99".to_string()], &[]);
    assert_eq!(
        (r.code, r.out.as_str(), r.err_rendered(false).as_str()),
        (5, "", "error INTERFACE not found W-99\n")
    );
    let r = cmd_list(&ctx, &[], &[]);
    assert_eq!(
        (r.code, r.err_rendered(false).as_str()),
        (
            1,
            "error INTERFACE invalid arguments for list\nusage: grove list <kind>\n"
        )
    );
    let r = cmd_log(&ctx, &[], &[("limit".to_string(), "abc".to_string())]);
    assert_eq!(
        (r.code, r.err_rendered(false).as_str()),
        (1, "error INTERFACE bad --limit (expected integer)\n")
    );
    let r = cmd_log(&ctx, &["W-99".to_string()], &[]);
    assert_eq!(
        (r.code, r.err_rendered(false).as_str()),
        (5, "error INTERFACE not found W-99\n")
    );
}

#[test]
fn empty_state_outputs_match_julia_ground_truth() {
    let ctx = empty_ctx("empty");
    let r = complete_op_result("triage", false, cmd_triage(&ctx, &[], &[]));
    assert_eq!(r.out, "Rows: []\n");
    let r = complete_op_result("list", false, cmd_list(&ctx, &["z".to_string()], &[]));
    assert_eq!((r.code, r.out.as_str()), (0, "Kind: z\nRows: []\n"));
    let r = complete_op_result("list", false, cmd_list(&ctx, &["k".to_string()], &[]));
    assert_eq!((r.code, r.out.as_str()), (0, "Kind: k\nRows: []\n"));
    let mut ctxj = ctx.clone();
    ctxj.json = true;
    let r = complete_op_result("list", true, cmd_list(&ctxj, &["z".to_string()], &[]));
    assert_eq!(r.out, "{\"version\":1,\"command\":\"list\",\"exitCode\":0,\"data\":{\"kind\":\"z\",\"rows\":[]},\"diagnostics\":[]}");
    let r = complete_op_result("triage", true, cmd_triage(&ctxj, &[], &[]));
    assert_eq!(r.out, "{\"version\":1,\"command\":\"triage\",\"exitCode\":0,\"data\":{\"rows\":[]},\"diagnostics\":[]}");
    let r = complete_op_result("status", true, cmd_status(&ctxj, &[], &[]));
    assert_eq!(
        r.out,
        "{\"version\":1,\"command\":\"status\",\"exitCode\":0,\"data\":{\"progress\":[],\"alignment_triggers\":[],\"invariants\":{\"ok\":true,\"details\":[]}},\"diagnostics\":[]}"
    );
    let r = complete_op_result("log", true, cmd_log(&ctxj, &[], &[]));
    assert_eq!(r.out, "{\"version\":1,\"command\":\"log\",\"exitCode\":0,\"data\":{\"limit\":200,\"rows\":[]},\"diagnostics\":[]}");
    let r = complete_op_result(
        "log",
        true,
        cmd_log(&ctxj, &[], &[("limit".to_string(), "-1".to_string())]),
    );
    assert_eq!(r.out, "{\"version\":1,\"command\":\"log\",\"exitCode\":0,\"data\":{\"limit\":-1,\"rows\":[]},\"diagnostics\":[]}");
}

#[test]
fn status_invariant_details_keep_nested_string_values() {
    let mut ctx = empty_ctx("status-invariant-details");
    let mut state = State::default();
    for index in 1..=4 {
        put(
            &mut state,
            work(&format!("W-{index:02}"), "feature", "progress", "clear"),
        );
    }
    std::fs::write(ctx.lockpath(), serialize(&state)).unwrap();
    ctx.json = true;

    let result = complete_op_result("status", true, cmd_status(&ctx, &[], &[]));
    let envelope = parse_json(&result.out).unwrap();
    let invariants = envelope
        .get("data")
        .and_then(|data| data.get("invariants"))
        .unwrap();
    assert_eq!(invariants.as_obj().unwrap().len(), 2);
    assert!(invariants.get("findings").is_none());
    assert_eq!(
        invariants.get("ok").and_then(|value| value.as_bool()),
        Some(false)
    );
    let details = invariants
        .get("details")
        .and_then(|value| value.as_arr())
        .unwrap();
    let wip_finding = details
        .iter()
        .find(|finding| {
            finding.get("issue").and_then(|value| value.as_str())
                == Some("WIP count exceeds the limit")
        })
        .unwrap();
    let nested = wip_finding.get("details").unwrap().as_obj().unwrap();
    assert_eq!(
        nested
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str().unwrap()))
            .collect::<Vec<_>>(),
        vec![("wip", "4"), ("limit", "2")]
    );
}

#[test]
fn log_rows_are_structured_and_keep_private_ordering_metadata_private() {
    let ctx = empty_ctx("structured-log");
    let mut st = State::default();
    let mut work = node(Kind::W, "W-01");
    work.title = "Work".to_string();
    work.status = "ready".to_string();
    work.attrs
        .insert("t_created".to_string(), T_UNIFORM.to_string());
    work.attrs
        .insert("t_updated".to_string(), T_UNIFORM.to_string());
    st.nodes.insert(work.id.clone(), work);
    let mut edge = Edge::new("W-01", "blocks", "W-02");
    edge.t_created = Some(T_UNIFORM.to_string());
    st.edges.push(edge);
    std::fs::write(ctx.lockpath(), serialize(&st)).unwrap();
    std::fs::write(
        ctx.journalpath(),
        concat!(
            "{\"v\":1,\"cmd\":\"link\",\"ts\":\"2026-01-01T00:00:00Z\",",
            "\"inv\":{\"op\":\"unlink_edge\",\"id\":\"W-01\",\"wid\":\"W-02\",",
            "\"from\":\"W-01\",\"to\":\"W-02\",\"gid\":\"G-01\",\"goal\":\"G-02\"}}\n"
        ),
    )
    .unwrap();

    let mut json_ctx = ctx.clone();
    json_ctx.json = true;
    let result = complete_op_result(
        "log",
        true,
        cmd_log(
            &json_ctx,
            &["W-01".to_string()],
            &[("limit".to_string(), "3".to_string())],
        ),
    );

    assert_eq!(
        result.out,
        concat!(
            "{\"version\":1,\"command\":\"log\",\"exitCode\":0,\"data\":{\"limit\":3,\"rows\":[",
            "{\"date\":\"2026-01-01T00:00:00Z\",\"source\":\"node\",\"action\":\"created\",",
            "\"subject\":{\"kind\":\"w\",\"id\":\"W-01\"},\"details\":{\"title\":\"Work\",\"status\":\"ready\"}},",
            "{\"date\":\"2026-01-01T00:00:00Z\",\"source\":\"journal\",\"action\":\"link\",",
            "\"subject\":{\"id\":\"W-01\",\"wid\":\"W-02\",\"from\":\"W-01\",\"to\":\"W-02\",\"gid\":\"G-01\",\"goal\":\"G-02\"},",
            "\"details\":{\"inverse_operation\":\"unlink_edge\"}},",
            "{\"date\":\"2026-01-01T00:00:00Z\",\"source\":\"edge\",\"action\":\"created\",",
            "\"subject\":{\"from\":\"W-01\",\"label\":\"blocks\",\"to\":\"W-02\"},\"details\":{}}],",
            "\"id_filter\":\"W-01\"},\"diagnostics\":[]}"
        )
    );
    assert!(!result.out.contains("\"ts\""));
    assert!(!result.out.contains("\"sort\""));
    assert!(!result.out.contains("\"line\""));
    assert!(!result.out.contains('\t'));
}

#[test]
fn fmt2_rounding_matches_julia_sprintf() {
    assert_eq!(format!("{:.2}", 0.5), "0.50");
    assert_eq!(format!("{:.2}", 1.0), "1.00");
    assert_eq!(format!("{:.2}", 0.25), "0.25");
    assert_eq!(format!("{:.2}", 0.125), "0.12");
    assert_eq!(format!("{:.2}", 0.375), "0.38");
    assert_eq!(format!("{:.2}", 2.675), "2.67");
    assert_eq!(format!("{:.2}", 1.005), "1.00");
}
