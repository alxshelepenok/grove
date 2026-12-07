mod common;

use common::*;
use grove_core::*;
use serde_json::Value;
use std::path::PathBuf;

fn tmpdir(tag: &str) -> PathBuf {
    let directory = std::env::temp_dir().join(format!(
        "grove-core-packet-{}-{}-{}",
        std::process::id(),
        tag,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    directory
}

fn ctx_with_state(tag: &str, state: &State, json: bool) -> CliCtx {
    let directory = tmpdir(tag);
    let mut context = CliCtx::new(directory.to_string_lossy().into_owned());
    context.json = json;
    std::fs::create_dir_all(context.devdir()).unwrap();
    std::fs::write(context.lockpath(), serialize(state)).unwrap();
    context
}

fn dictionary(value: &CommandValue) -> &[(String, CommandValue)] {
    match value {
        CommandValue::Dictionary(entries) => entries,
        other => panic!("expected dictionary, got {other:?}"),
    }
}

fn field<'a>(value: &'a CommandValue, name: &str) -> &'a CommandValue {
    dictionary(value)
        .iter()
        .find_map(|(key, value)| (key == name).then_some(value))
        .unwrap_or_else(|| panic!("missing field {name}"))
}

fn list(value: &CommandValue) -> &[CommandValue] {
    match value {
        CommandValue::List(values) => values,
        other => panic!("expected list, got {other:?}"),
    }
}

fn string(value: &CommandValue) -> &str {
    match value {
        CommandValue::String(value) => value,
        other => panic!("expected string, got {other:?}"),
    }
}

macro_rules! packet_state {
    ($work_type:expr, $status:expr) => {{
        let mut state = State::default();
        put(&mut state, plain(Kind::G, "G-01", "unverified"));
        let mut work = work("W-01", $work_type, $status, "clear");
        work.title = "Deliver".to_string();
        reflist(&mut work, "goals", &["G-01"]);
        fitness(&mut work, &[("G-01", 2)]);
        prose(&mut work, "why", &["needed"]);
        prose(&mut work, "repro", &["reproduce"]);
        prose(&mut work, "hypothesis", &["predict"]);
        prose(&mut work, "exit", &["learn"]);
        prose(&mut work, "ac", &["accepted"]);
        prose(&mut work, "evidence_strategy", &["verify"]);
        prose(&mut work, "plan", &["build"]);
        prose(&mut work, "evidence", &["observed"]);
        put(&mut state, work);
        state
    }};
}

#[test]
fn packet_structures_work_fields_for_each_work_type_and_status() {
    for (work_type, field_name) in [
        ("feature", "hypothesis"),
        ("bug", "repro"),
        ("refactor", "hypothesis"),
        ("spike", "exit"),
    ] {
        for status in ["ready", "blocked", "done"] {
            let state = packet_state!(work_type, status);
            let data = packet(&state, state.nodes.get("W-01").unwrap());
            assert_eq!(string(field(field(&data, "work"), "type")), work_type);
            assert_eq!(string(field(field(&data, "work"), "status")), status);
            assert_eq!(
                string(&list(field(&data, field_name))[0]),
                match field_name {
                    "repro" => "reproduce",
                    "exit" => "learn",
                    _ => "predict",
                }
            );
            assert_eq!(string(&list(field(&data, "acceptance"))[0]), "accepted");
            assert_eq!(
                string(&list(field(&data, "evidence_strategy"))[0]),
                "verify"
            );
        }
    }
}

#[test]
fn packet_structures_decisions_dependencies_and_readiness() {
    let mut state = packet_state!("feature", "proposed");
    let mut decision = plain(Kind::D, "D-01", "accepted");
    decision.title = "Choose".to_string();
    prose(&mut decision, "context", &["context"]);
    prose(&mut decision, "decision", &["choice"]);
    put(&mut state, decision);
    let mut assumption = plain(Kind::B, "B-01", "validated");
    assumption.cynefin = Some("clear".to_string());
    prose(&mut assumption, "vm", &["measure"]);
    put(&mut state, assumption);
    let mut question = plain(Kind::Q, "Q-01", "answered");
    prose(&mut question, "outcome", &["answer"]);
    put(&mut state, question);
    edge(&mut state, "W-01", "implements", "D-01");
    edge(&mut state, "B-01", "targets", "W-01");
    edge(&mut state, "Q-01", "asks", "W-01");

    let data = packet(&state, state.nodes.get("W-01").unwrap());
    assert_eq!(
        string(field(&list(field(&data, "linked_decisions"))[0], "id")),
        "D-01"
    );
    let dependencies = field(&data, "dependencies");
    assert_eq!(
        string(
            &list(field(
                &list(field(dependencies, "assumptions"))[0],
                "validation_method"
            ))[0]
        ),
        "measure"
    );
    assert_eq!(
        string(&list(field(&list(field(dependencies, "questions"))[0], "outcome"))[0]),
        "answer"
    );
    assert_eq!(
        list(field(field(&data, "readiness"), "conjuncts")).len(),
        12
    );
}

#[test]
fn packet_cone_structures_nodes_order_limits_fragility_and_discoveries() {
    let mut state = packet_state!("feature", "proposed");
    put(&mut state, work("W-02", "feature", "done", "clear"));
    let mut discovery = plain(Kind::Y, "Y-01", "active");
    discovery.title = "Finding".to_string();
    put(&mut state, discovery);
    edge(&mut state, "W-02", "blocks", "W-01");
    edge(&mut state, "Y-01", "informs", "W-02");
    let cone = packet_cone(&state, state.nodes.get("W-01").unwrap(), 4, 50);

    assert_eq!(
        string(field(&list(field(&cone, "backward"))[0], "id")),
        "W-02"
    );
    assert_eq!(string(&list(field(&cone, "order"))[0]), "W-02");
    assert!(list(field(&cone, "forward")).is_empty());
    assert_eq!(field(&cone, "depth"), &CommandValue::Integer(4));
    assert_eq!(field(&cone, "max"), &CommandValue::Integer(50));
    assert_eq!(
        string(field(&list(field(&cone, "relevant_discoveries"))[0], "id")),
        "Y-01"
    );
    assert_eq!(
        field(&list(field(&cone, "fragility"))[0], "paths"),
        &CommandValue::Integer(0)
    );
}

#[test]
fn packet_cone_reports_empty_and_truncated_cones() {
    let state = packet_state!("feature", "proposed");
    let empty = packet_cone(&state, state.nodes.get("W-01").unwrap(), 4, 50);
    assert!(list(field(&empty, "backward")).is_empty());
    assert!(list(field(&empty, "forward")).is_empty());
    assert_eq!(field(&empty, "truncated"), &CommandValue::Bool(false));

    let mut wide = state;
    for index in 0..10 {
        let id = format!("W-1{index:02}");
        put(&mut wide, work(&id, "feature", "proposed", "clear"));
        edge(&mut wide, &id, "blocks", "W-01");
    }
    let truncated = packet_cone(&wide, wide.nodes.get("W-01").unwrap(), 4, 3);
    assert_eq!(list(field(&truncated, "backward")).len(), 3);
    assert_eq!(field(&truncated, "truncated"), &CommandValue::Bool(true));
}

#[test]
fn packet_and_next_render_canonical_json_envelopes_and_nested_text() {
    let mut state = packet_state!("feature", "ready");
    let work = state.nodes.get_mut("W-01").unwrap();
    prose(work, "ac", &["accepted"]);
    prose(work, "evidence_strategy", &["verify"]);

    let json_context = ctx_with_state("json", &state, true);
    let result = cmd_packet(&json_context, &["W-01".to_string()], &[]);
    let json: Value = serde_json::from_str(&result.out).unwrap();
    assert_eq!(json["version"], 1);
    assert_eq!(json["command"], "packet");
    assert_eq!(json["exitCode"], 0);
    assert_eq!(json["data"]["work"]["id"], "W-01");
    assert!(json["diagnostics"].as_array().unwrap().is_empty());
    assert!(json["data"].get("work").is_some());

    let result = cmd_ready(&json_context, &[], &[]);
    let json: Value = serde_json::from_str(&result.out).unwrap();
    assert!(json["data"].get("rows").is_some());
    assert!(json["data"].get("items").is_none());

    let text_context = ctx_with_state("text", &state, false);
    let result = cmd_packet(
        &text_context,
        &["W-01".to_string()],
        &[("cone".to_string(), "true".to_string())],
    );
    assert!(result.out.starts_with("Work:\n    ID: W-01\n"));
    assert!(result
        .out
        .contains("Acceptance criteria:\n    - accepted\n"));
    assert!(result.out.contains("Evidence strategy:\n    - verify\n"));
    assert!(result.out.contains("Fitness contribution:"));
    assert!(result.out.contains("Linked decisions: []\n"));
    assert!(result
        .out
        .contains("Definition of Ready:\n    Conjuncts:\n        - ⊤ [goals(w) ≠ ∅ (G-01)]\n"));
    assert!(result.out.contains("        - ⊤ [BChain validated]\n"));
    assert!(result.out.contains("    Ready: ⊤ (true)\n"));
    assert!(!result.out.contains("\nevidence_strategy:"));
    assert!(!result.out.contains("\nlinked_decisions:"));
    assert!(!result.out.contains("\nconjuncts:"));
    assert!(result.out.contains("Cone:\n    Backward: []\n"));
    assert!(!result.out.contains('#'));

    let result = cmd_next(&text_context, &[], &[]);
    assert!(result.out.contains("Definition of Ready:\n"));
    assert!(result.out.contains("    Ready: ⊤ (true)\n"));

    let result = cmd_next(&json_context, &[], &[]);
    let json: Value = serde_json::from_str(&result.out).unwrap();
    assert_eq!(json["command"], "next");
    assert_eq!(json["data"]["work"]["id"], "W-01");
}

#[test]
fn cmd_next_no_ready_items_returns_canonical_diagnostic() {
    let state = State::default();
    let context = ctx_with_state("empty", &state, true);
    let result = cmd_next(&context, &[], &[]);
    let json: Value = serde_json::from_str(&result.out).unwrap();
    assert!(json["data"].is_null());
    assert_eq!(json["diagnostics"][0]["code"], "OPERATIONAL");
    assert_eq!(result.err_rendered(false), "");
}

#[test]
fn cmd_packet_error_paths_remain_guarded() {
    let state = packet_state!("feature", "proposed");
    let context = ctx_with_state("errors", &state, false);
    let position = |value: &str| vec![value.to_string()];
    let keyword = |key: &str, value: &str| vec![(key.to_string(), value.to_string())];

    assert_eq!(cmd_packet(&context, &[], &[]).code, EXIT_ERR);
    assert_eq!(
        cmd_packet(&context, &position("W-99"), &[]).code,
        EXIT_NOTFOUND
    );
    assert_eq!(
        cmd_packet(&context, &position("W-01"), &keyword("cone-depth", "0")).code,
        EXIT_ERR
    );
    assert_eq!(
        cmd_packet(&context, &position("W-01"), &keyword("cone-max", "x")).code,
        EXIT_ERR
    );
}
