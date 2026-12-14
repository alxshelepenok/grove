use grove_core::{
    abspath, emit_jval, CliCtx, Code, Diagnostic, FieldValue, JVal, JuliaDict, Kind, Node,
    Severity, State, DIAG_FORBIDDEN_CHARS,
};

#[test]
fn pre_refactor_public_surface_compiles_and_runs() {
    let context = CliCtx::new(".".to_string());
    let absolute = abspath(&context.root);
    assert!(!absolute.is_empty());

    let mut dictionary = JuliaDict::new();
    dictionary.insert("ok".to_string(), JVal::Bool(true));
    assert_eq!(emit_jval(&JVal::Obj(dictionary)), r#"{"ok":true}"#);

    let diagnostic = Diagnostic::new(Severity::Info, Code::Operational, "ok").unwrap();
    assert_eq!(diagnostic.issue, "ok");
    assert!(DIAG_FORBIDDEN_CHARS.contains(&':'));

    let mut node = Node::new(Kind::W, "W-01".to_string());
    node.fields.insert(
        "why".to_string(),
        FieldValue::Prose(vec!["Compatibility".to_string()]),
    );
    let mut state = State::default();
    state.nodes.insert(node.id.clone(), node);
    assert!(state.nodes.contains_key("W-01"));
}
