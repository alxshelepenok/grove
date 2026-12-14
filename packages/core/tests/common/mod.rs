#![allow(dead_code)]

use grove_core::{validate_diag_issue, Code, Edge, FieldValue, Kind, Node, State};
use std::collections::BTreeMap;

pub fn corpus_json(name: &str) -> serde_json::Value {
    let p = format!("../grove/conformance/corpus/{name}.json");
    let text = std::fs::read_to_string(&p)
        .or_else(|_| std::fs::read_to_string(format!("tests/fixtures/{name}.json")))
        .unwrap_or_else(|_| panic!("corpus fixture not found: {name}"));
    serde_json::from_str(&text).unwrap()
}

pub fn step_field(sc: &serde_json::Value, i: usize, field: &str) -> String {
    sc["steps"][i][field].as_str().unwrap_or("").to_string()
}

pub fn step_args(sc: &serde_json::Value, i: usize) -> Vec<String> {
    sc["steps"][i]["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap().to_string())
        .collect()
}

pub fn step_exit(sc: &serde_json::Value, i: usize) -> i64 {
    sc["steps"][i]["exit"].as_i64().unwrap()
}

pub fn assert_rendered_diagnostics(text: &str, allow_raw: bool) {
    let mut diagnostic_open = false;
    for line in text.lines() {
        let mut tokens = line.split_whitespace();
        let first = tokens.next().unwrap_or("");
        if matches!(first, "error" | "warning" | "info") {
            let code = tokens.next().expect("diagnostic code must be present");
            assert!(
                Code::parse(code).is_some(),
                "bad diagnostic code {code} in {line}"
            );
            let authored = tokens.collect::<Vec<_>>().join(" ");
            assert!(
                !authored.is_empty(),
                "diagnostic issue is missing in {line}"
            );
            validate_diag_issue(&authored).unwrap_or_else(|e| panic!("{e} in {line}"));
            diagnostic_open = true;
        } else if line.starts_with("  ") && line.contains('=') && diagnostic_open {
            continue;
        } else if line.starts_with("usage:") || allow_raw {
            diagnostic_open = false;
        } else {
            panic!("unstructured stderr line {line:?}");
        }
    }
}

pub fn assert_rendered_diag_codes(text: &str) {
    assert_rendered_diagnostics(text, true);
}

pub fn assert_json_diag_codes(value: &serde_json::Value) {
    match value {
        serde_json::Value::Object(obj) => {
            if obj.contains_key("severity") && obj.contains_key("code") && obj.contains_key("issue")
            {
                assert!(obj
                    .keys()
                    .all(|k| matches!(k.as_str(), "severity" | "code" | "issue" | "details")));
                let severity = obj["severity"]
                    .as_str()
                    .expect("diagnostic severity must be a string");
                assert!(matches!(severity, "error" | "warning" | "info"));
                let code = obj["code"]
                    .as_str()
                    .expect("diagnostic code must be a string");
                assert!(Code::parse(code).is_some(), "bad diagnostic code {code}");
                let issue = obj["issue"]
                    .as_str()
                    .expect("diagnostic issue must be a string");
                validate_diag_issue(issue).unwrap();
                if let Some(details) = obj.get("details") {
                    let details = details.as_object().expect("details must be an object");
                    assert!(details.values().all(|v| v.is_string()));
                }
            }
            for child in obj.values() {
                assert_json_diag_codes(child);
            }
        }
        serde_json::Value::Array(items) => {
            for child in items {
                assert_json_diag_codes(child);
            }
        }
        _ => {}
    }
}

pub fn assert_json_output_diag_codes(text: &str) {
    if !text.trim_start().starts_with('{') {
        return;
    }
    if let Ok(value) = serde_json::from_str(text) {
        assert_json_diag_codes(&value);
    }
}

pub fn scenario_len(sc: &serde_json::Value) -> usize {
    sc["steps"].as_array().unwrap().len()
}

pub fn normalize_path_suffixes(s: &str, ph: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(idx) = rest.find(ph) {
        let start = idx + ph.len();
        let end = rest[start..]
            .find(|c: char| !(c.is_ascii_alphanumeric() || "_.:/\\-".contains(c)))
            .map(|d| start + d)
            .unwrap_or(rest.len());
        out.push_str(&rest[..start]);
        out.push_str(&rest[start..end].replace("\\\\", "/").replace('\\', "/"));
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

pub fn node(kind: Kind, id: &str) -> Node {
    Node::new(kind, id.to_string())
}

pub fn work(id: &str, wtype: &str, status: &str, cynefin: &str) -> Node {
    let mut n = node(Kind::W, id);
    n.wtype = Some(wtype.to_string());
    n.status = status.to_string();
    n.cynefin = Some(cynefin.to_string());
    n
}

pub fn plain(kind: Kind, id: &str, status: &str) -> Node {
    let mut n = node(kind, id);
    n.status = status.to_string();
    n
}

pub fn prose(n: &mut Node, key: &str, lines: &[&str]) {
    n.fields.insert(
        key.to_string(),
        FieldValue::Prose(lines.iter().map(|s| s.to_string()).collect()),
    );
}

pub fn reflist(n: &mut Node, key: &str, items: &[&str]) {
    n.fields.insert(
        key.to_string(),
        FieldValue::RefList(items.iter().map(|s| s.to_string()).collect()),
    );
}

pub fn single(n: &mut Node, key: &str, v: &str) {
    n.fields
        .insert(key.to_string(), FieldValue::Single(v.to_string()));
}

pub fn fitness(n: &mut Node, pairs: &[(&str, i64)]) {
    let m: BTreeMap<String, i64> = pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect();
    n.fields
        .insert("fitness".to_string(), FieldValue::Fitness(m));
}

pub fn attr(n: &mut Node, key: &str, v: &str) {
    n.attrs.insert(key.to_string(), v.to_string());
}

pub fn edge(st: &mut State, from: &str, label: &str, to: &str) {
    st.edges.push(Edge::new(from, label, to));
}

pub fn put(st: &mut State, n: Node) {
    st.nodes.insert(n.id.clone(), n);
}

pub fn dor_ready_feature(id: &str, status: &str) -> Node {
    let mut w = work(id, "feature", status, "clear");
    reflist(&mut w, "goals", &["G-01"]);
    reflist(&mut w, "ac", &["a"]);
    reflist(&mut w, "hypothesis", &["h"]);
    reflist(&mut w, "evidence_strategy", &["e"]);
    fitness(&mut w, &[("G-01", 1)]);
    w
}
