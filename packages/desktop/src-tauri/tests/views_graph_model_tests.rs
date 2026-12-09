use grove_core::parse_fixture;
use grove_desktop_lib::views::graph;

mod views_support;

use views_support::{fixture_state, templates};

#[test]
fn graph_model_excludes_archived_by_default() {
    let st = fixture_state();
    let m = graph::model(&st, false, graph::ROOT_TITLE);
    assert_eq!(m["node_count"], 15);
    assert_eq!(m["edge_count"], 6);
    let nodes = m["graph"]["nodes"].as_array().unwrap();
    assert!(nodes.iter().all(|n| n["id"] != "W-09"));
    assert!(nodes.iter().all(|n| n["archived"] == false));
    let edges = m["graph"]["edges"].as_array().unwrap();
    assert!(edges
        .iter()
        .all(|e| e["from"] != "W-09" && e["to"] != "W-09"));

    let w1 = nodes.iter().find(|n| n["id"] == "W-01").unwrap();
    assert_eq!(w1["kind"], "w");
    assert_eq!(w1["status"], "proposed");
    assert_eq!(w1["title"], "Themed alpha");
    assert_eq!(w1["wtype"], "feature");

    let labels: Vec<&str> = edges.iter().map(|e| e["label"].as_str().unwrap()).collect();
    assert!(labels.contains(&"blocks"));
    assert!(labels.contains(&"targets"));
}

#[test]
fn graph_model_includes_archived_on_request() {
    let st = fixture_state();
    let m = graph::model(&st, true, graph::ROOT_TITLE);
    assert_eq!(m["node_count"], 16);
    assert_eq!(m["edge_count"], 7);
    assert_eq!(m["include_archived"], true);
    let nodes = m["graph"]["nodes"].as_array().unwrap();
    let w9 = nodes.iter().find(|n| n["id"] == "W-09").unwrap();
    assert_eq!(w9["archived"], true);
    assert_eq!(w9["status"], "done");
}

#[test]
fn graph_fragment_carries_canvas_and_json_model() {
    let st = fixture_state();
    let html = templates()
        .render("graph", &graph::model(&st, false, graph::ROOT_TITLE))
        .unwrap();
    assert!(html.contains(r#"<canvas id="graph-canvas">"#));
    assert!(html.contains(r#"type="application/json" id="graph-data""#));
    assert!(html.contains("W-01"));
    assert!(html.contains("Reheat"));
    assert!(html.contains(r#"<button type="button" id="graph-options-btn""#));
    assert!(html.contains(r#"id="graph-options-menu" hidden"#));
    assert!(html.contains(r#"<input type="checkbox" id="graph-3d" />"#));
    assert!(html.contains(r#"<input type="checkbox" id="graph-raytrace" />"#));
    assert!(html.contains("3D view"));
    assert!(html.contains("Ray tracing"));
    assert!(html.contains("Explore nodes and edges as an interactive graph."));
    assert!(
        !html.contains("15 of 16 nodes"),
        "node and edge counters removed from the static description"
    );
}

fn contains_edges(m: &serde_json::Value) -> Vec<(String, String)> {
    m["graph"]["edges"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["virtual"] == true)
        .map(|e| {
            assert_eq!(e["label"], "contains");
            (
                e["from"].as_str().unwrap().to_string(),
                e["to"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

#[test]
fn graph_model_synthesizes_root_and_contains_edges() {
    let st = fixture_state();
    let m = graph::model(&st, false, graph::ROOT_TITLE);
    assert_eq!(m["node_count"], 15);
    assert_eq!(m["edge_count"], 6);
    assert_eq!(m["virtual_node_count"], 1);
    assert_eq!(m["virtual_edge_count"], 12);

    let nodes = m["graph"]["nodes"].as_array().unwrap();
    assert_eq!(nodes.len(), 16);
    let root = nodes.iter().find(|n| n["id"] == "Project").unwrap();
    assert_eq!(root["kind"], "root");
    assert_eq!(root["title"], "Project");
    assert_eq!(root["archived"], false);
    assert_eq!(root["virtual"], true);

    let edges = m["graph"]["edges"].as_array().unwrap();
    assert_eq!(edges.len(), 18);
    let real: Vec<&serde_json::Value> = edges
        .iter()
        .filter(|e| e.get("virtual").is_none())
        .collect();
    assert_eq!(real.len(), 6);
    let labels: Vec<&str> = real.iter().map(|e| e["label"].as_str().unwrap()).collect();
    assert!(labels.contains(&"blocks"));
    assert!(labels.contains(&"targets"));

    let contains = contains_edges(&m);
    for expected in [
        ("Project", "A-01"),
        ("A-01", "G-01"),
        ("A-01", "G-02"),
        ("G-01", "W-01"),
        ("G-01", "W-02"),
        ("G-01", "W-04"),
        ("G-02", "W-03"),
    ] {
        assert!(
            contains.contains(&(expected.0.to_string(), expected.1.to_string())),
            "missing contains edge {} -> {}",
            expected.0,
            expected.1
        );
    }
    for n in nodes
        .iter()
        .filter(|n| ["a", "g", "w"].contains(&n["kind"].as_str().unwrap()))
    {
        let id = n["id"].as_str().unwrap();
        assert!(
            contains.iter().any(|(_, to)| to == id),
            "{id} has no containment parent"
        );
    }
}

#[test]
fn graph_model_root_titled_project() {
    let st = fixture_state();
    let m = graph::model(&st, false, graph::ROOT_TITLE);
    let nodes = m["graph"]["nodes"].as_array().unwrap();
    let root = nodes.iter().find(|n| n["id"] == "Project").unwrap();
    assert_eq!(root["id"], "Project");
    assert_eq!(root["kind"], "root");
    assert_eq!(root["title"], "Project");
}

const GRAPH_ORPHAN_LOCK: &str = r#"@grove 1
# AUTO-GENERATED. Do not edit. Use `grove` CLI.
# checksum: sha256:fixture
a A-01 status=present t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Area"

g G-01 status=unverified fitness_kind=count t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Owned goal"
  area: A-01

g G-02 status=unverified fitness_kind=count t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Orphan goal"

g G-03 status=unverified fitness_kind=count t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Lost goal"
  area: A-99

w W-01 type=feature status=proposed cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Owned work"
  goals: G-01

w W-02 type=feature status=proposed cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Orphan work"

w W-03 type=feature status=proposed cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Lost work"
  goals: G-88
"#;

#[test]
fn graph_model_orphans_attach_to_root() {
    let st = parse_fixture(GRAPH_ORPHAN_LOCK).expect("fixture parses");
    let m = graph::model(&st, false, graph::ROOT_TITLE);
    assert_eq!(m["virtual_edge_count"], 7);
    let contains = contains_edges(&m);
    for expected in [
        ("Project", "A-01"),
        ("A-01", "G-01"),
        ("Project", "G-02"),
        ("Project", "G-03"),
        ("G-01", "W-01"),
        ("Project", "W-02"),
        ("Project", "W-03"),
    ] {
        assert!(
            contains.contains(&(expected.0.to_string(), expected.1.to_string())),
            "missing contains edge {} -> {}",
            expected.0,
            expected.1
        );
    }
}

const GRAPH_ARCHIVE_LOCK: &str = r#"@grove 1
# AUTO-GENERATED. Do not edit. Use `grove` CLI.
# checksum: sha256:fixture
a A-01 status=present t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Live area"

g G-01 status=unverified fitness_kind=count t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Live goal"
  area: A-01

g G-02 status=unverified fitness_kind=count t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Goal of gone area"
  area: A-02

w W-01 type=feature status=proposed cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Live work"
  goals: G-01

w W-02 type=feature status=proposed cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Work of gone goal"
  goals: G-03

:archive
a A-02 status=present t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Gone area"

g G-03 status=unverified fitness_kind=count t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Gone goal"
  area: A-02

w W-03 type=feature status=done cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Gone work"
  goals: G-01
"#;

#[test]
fn graph_model_archived_filter_moves_virtual_edges() {
    let st = parse_fixture(GRAPH_ARCHIVE_LOCK).expect("fixture parses");

    let m = graph::model(&st, false, graph::ROOT_TITLE);
    assert_eq!(m["node_count"], 5);
    assert_eq!(m["virtual_edge_count"], 5);
    let contains = contains_edges(&m);
    for expected in [
        ("Project", "A-01"),
        ("A-01", "G-01"),
        ("Project", "G-02"),
        ("G-01", "W-01"),
        ("Project", "W-02"),
    ] {
        assert!(
            contains.contains(&(expected.0.to_string(), expected.1.to_string())),
            "missing contains edge {} -> {}",
            expected.0,
            expected.1
        );
    }
    for hidden in ["A-02", "G-03", "W-03"] {
        assert!(
            contains
                .iter()
                .all(|(from, to)| from != hidden && to != hidden),
            "contains edge touches hidden {hidden}"
        );
    }
    let nodes = m["graph"]["nodes"].as_array().unwrap();
    assert!(nodes.iter().any(|n| n["id"] == "Project"));

    let m = graph::model(&st, true, graph::ROOT_TITLE);
    assert_eq!(m["node_count"], 8);
    assert_eq!(m["virtual_edge_count"], 8);
    let contains = contains_edges(&m);
    for expected in [
        ("Project", "A-01"),
        ("Project", "A-02"),
        ("A-01", "G-01"),
        ("A-02", "G-02"),
        ("A-02", "G-03"),
        ("G-01", "W-01"),
        ("G-03", "W-02"),
        ("G-01", "W-03"),
    ] {
        assert!(
            contains.contains(&(expected.0.to_string(), expected.1.to_string())),
            "missing contains edge {} -> {}",
            expected.0,
            expected.1
        );
    }
    assert_eq!(
        contains
            .iter()
            .filter(|(from, _)| from == "Project")
            .count(),
        2
    );
}

#[test]
fn graph_model_theme_contains_themed_work() {
    let st = fixture_state();
    let m = graph::model(&st, false, graph::ROOT_TITLE);
    let contains = contains_edges(&m);
    for expected in [("T-01", "W-01"), ("T-01", "W-02")] {
        assert!(
            contains.contains(&(expected.0.to_string(), expected.1.to_string())),
            "missing contains edge {} -> {}",
            expected.0,
            expected.1
        );
    }
    assert!(
        contains
            .iter()
            .all(|(from, to)| from != "Project" || to != "T-01"),
        "T-01 has works and must not attach to Project"
    );
}

const GRAPH_THEME_LOCK: &str = r#"@grove 1
# AUTO-GENERATED. Do not edit. Use `grove` CLI.
# checksum: sha256:fixture
t T-01 status=open t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Alone theme"

w W-01 type=feature status=proposed cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Ghost themed work"
  theme: T-99
"#;

#[test]
fn graph_model_workless_theme_attaches_to_root() {
    let st = parse_fixture(GRAPH_THEME_LOCK).expect("fixture parses");
    let m = graph::model(&st, false, graph::ROOT_TITLE);
    assert_eq!(m["virtual_edge_count"], 2);
    let contains = contains_edges(&m);
    for expected in [("Project", "T-01"), ("Project", "W-01")] {
        assert!(
            contains.contains(&(expected.0.to_string(), expected.1.to_string())),
            "missing contains edge {} -> {}",
            expected.0,
            expected.1
        );
    }
    assert!(
        contains.iter().all(|(from, _)| from != "T-99"),
        "ghost theme T-99 gets no contains edge"
    );
}

const GRAPH_DISCOVERY_LOCK: &str = r#"@grove 1
# AUTO-GENERATED. Do not edit. Use `grove` CLI.
# checksum: sha256:fixture
a A-01 status=present t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Area one"
  surface: src/a.rs

a A-02 status=present t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Area two"
  surface: src/b.rs

y Y-01 status=active t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Both areas"
  surface: src/a.rs, src/b.rs

y Y-02 status=active t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Area two only"
  surface: src/b.rs

y Y-03 status=active t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "No match"
  surface: src/zzz.rs

y Y-04 status=stale t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Stale match"
  surface: src/a.rs
"#;

#[test]
fn graph_model_discovery_matches_area_or_root() {
    let st = parse_fixture(GRAPH_DISCOVERY_LOCK).expect("fixture parses");
    let m = graph::model(&st, false, graph::ROOT_TITLE);
    assert_eq!(m["virtual_edge_count"], 6);
    let contains = contains_edges(&m);
    for expected in [
        ("Project", "A-01"),
        ("Project", "A-02"),
        ("A-01", "Y-01"),
        ("A-02", "Y-02"),
        ("Project", "Y-03"),
        ("Project", "Y-04"),
    ] {
        assert!(
            contains.contains(&(expected.0.to_string(), expected.1.to_string())),
            "missing contains edge {} -> {}",
            expected.0,
            expected.1
        );
    }
}

const GRAPH_EDGELESS_LOCK: &str = r#"@grove 1
# AUTO-GENERATED. Do not edit. Use `grove` CLI.
# checksum: sha256:fixture
q Q-01 status=open cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Alone question"

b B-01 status=proposed cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Alone bet"

d D-01 status=accepted t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Alone decision"

q Q-02 status=open cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Linked question"

b B-02 status=proposed cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Linked bet"

e Q-02 targets B-02 t_created=2026-07-27T00:00:00Z
"#;

#[test]
fn graph_model_edgeless_qbd_attach_to_root() {
    let st = parse_fixture(GRAPH_EDGELESS_LOCK).expect("fixture parses");
    let m = graph::model(&st, false, graph::ROOT_TITLE);
    assert_eq!(m["virtual_edge_count"], 3);
    let contains = contains_edges(&m);
    for expected in [
        ("Project", "Q-01"),
        ("Project", "B-01"),
        ("Project", "D-01"),
    ] {
        assert!(
            contains.contains(&(expected.0.to_string(), expected.1.to_string())),
            "missing contains edge {} -> {}",
            expected.0,
            expected.1
        );
    }
    for linked in ["Q-02", "B-02"] {
        assert!(
            contains.iter().all(|(_, to)| to != linked),
            "{linked} has a real edge and must not attach to Project"
        );
    }
}

const GRAPH_VIEW_ORPHAN_LOCK: &str = r#"@grove 1
# AUTO-GENERATED. Do not edit. Use `grove` CLI.
# checksum: sha256:fixture
a A-01 status=present t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Area"

g G-01 status=unverified fitness_kind=count t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Goal"
  area: A-01

w W-01 type=feature status=proposed cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Themed work"
  goals: G-01
  theme: T-01

t T-01 status=open t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Membered theme"

q Q-01 status=open cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Asking question"

b B-01 status=proposed cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Testing bet"

d D-01 status=accepted t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Implemented decision"

e Q-01 asks W-01 t_created=2026-07-27T00:00:00Z
e B-01 tests Q-01 t_created=2026-07-27T00:00:00Z
e W-01 implements D-01 t_created=2026-07-27T00:00:00Z
"#;

fn incident_ids(m: &serde_json::Value) -> std::collections::BTreeSet<String> {
    m["graph"]["edges"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|e| {
            [
                e["from"].as_str().unwrap().to_string(),
                e["to"].as_str().unwrap().to_string(),
            ]
        })
        .collect()
}

#[test]
fn graph_model_kind_filter_attaches_view_orphans_to_root() {
    let st = parse_fixture(GRAPH_VIEW_ORPHAN_LOCK).expect("fixture parses");
    for (kind, id) in [("q", "Q-01"), ("b", "B-01"), ("d", "D-01"), ("t", "T-01")] {
        let m = graph::model_filtered(&st, false, kind, "", graph::ROOT_TITLE);
        let nodes = m["graph"]["nodes"].as_array().unwrap();
        assert!(
            nodes.iter().any(|n| n["id"] == "Project"),
            "kind={kind}: root node present"
        );
        let contains = contains_edges(&m);
        assert!(
            contains.contains(&("Project".to_string(), id.to_string())),
            "kind={kind}: missing contains edge Project -> {id}"
        );
        let incident = incident_ids(&m);
        for n in nodes {
            let node_id = n["id"].as_str().unwrap();
            assert!(
                incident.contains(node_id),
                "kind={kind}: {node_id} has no visible incident edge"
            );
        }
    }
}

#[test]
fn graph_model_all_view_adds_no_duplicate_contains_edges() {
    let st = parse_fixture(GRAPH_VIEW_ORPHAN_LOCK).expect("fixture parses");
    let m = graph::model(&st, false, graph::ROOT_TITLE);
    let contains = contains_edges(&m);
    let mut unique = contains.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(
        contains.len(),
        unique.len(),
        "all view gains no duplicate contains edges from the view-relative fallback"
    );
}
