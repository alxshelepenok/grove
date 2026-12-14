use grove_core::{
    Code, CommandResult, CommandValue, Diagnostic, JsonResultRenderer, NestedTextResultRenderer,
    Severity,
};
use serde_json::Value;

const FIXTURES: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../grove/conformance/fixtures/result-renderers.json"
));

#[test]
fn shared_renderer_fixtures_match_canonical_bytes() {
    let fixtures: Value = serde_json::from_str(FIXTURES).unwrap();
    for case in fixtures["cases"].as_array().unwrap() {
        let result = parse_result(case);
        assert_eq!(
            result.render(&JsonResultRenderer),
            case["json"].as_str().unwrap(),
            "{} JSON",
            case["name"].as_str().unwrap()
        );
        assert_eq!(
            result.render(&NestedTextResultRenderer),
            case["nestedText"].as_str().unwrap(),
            "{} NestedText",
            case["name"].as_str().unwrap()
        );
    }
}

#[test]
fn result_model_rejects_invalid_trees() {
    let duplicate = CommandValue::dictionary(vec![
        ("key".to_string(), CommandValue::Null),
        ("key".to_string(), CommandValue::Null),
    ]);
    assert!(CommandResult::new("show", 0, duplicate, Vec::new()).is_err());

    let non_finite = CommandValue::dictionary(vec![(
        "value".to_string(),
        CommandValue::Float(f64::INFINITY),
    )]);
    assert!(CommandResult::new("show", 0, non_finite, Vec::new()).is_err());

    assert!(CommandResult::new("show", 0, CommandValue::Bool(true), Vec::new()).is_err());
}

fn parse_result(case: &Value) -> CommandResult {
    let diagnostics = case["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .map(parse_diagnostic)
        .collect();
    CommandResult::new(
        case["command"].as_str().unwrap(),
        i32::try_from(case["exitCode"].as_i64().unwrap()).unwrap(),
        parse_value(&case["data"]),
        diagnostics,
    )
    .unwrap()
}

fn parse_value(value: &Value) -> CommandValue {
    match value["kind"].as_str().unwrap() {
        "null" => CommandValue::Null,
        "bool" => CommandValue::Bool(value["value"].as_bool().unwrap()),
        "integer" => CommandValue::Integer(value["value"].as_i64().unwrap()),
        "float" => CommandValue::Float(value["value"].as_f64().unwrap()),
        "string" => CommandValue::String(value["value"].as_str().unwrap().to_string()),
        "list" => CommandValue::List(
            value["values"]
                .as_array()
                .unwrap()
                .iter()
                .map(parse_value)
                .collect(),
        ),
        "dictionary" => CommandValue::dictionary(
            value["entries"]
                .as_array()
                .unwrap()
                .iter()
                .map(|entry| {
                    (
                        entry[0].as_str().unwrap().to_string(),
                        parse_value(&entry[1]),
                    )
                })
                .collect(),
        ),
        kind => panic!("unknown fixture value kind {kind}"),
    }
}

fn parse_diagnostic(value: &Value) -> Diagnostic {
    let severity = Severity::parse(value["severity"].as_str().unwrap()).unwrap();
    let code = Code::parse(value["code"].as_str().unwrap()).unwrap();
    let details = value["details"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            (
                entry[0].as_str().unwrap().to_string(),
                entry[1].as_str().unwrap().to_string(),
            )
        })
        .collect();
    Diagnostic::with_details(severity, code, value["issue"].as_str().unwrap(), details).unwrap()
}
