use grove_core::parse_fixture;
use grove_desktop_lib::views::graph;

mod views_support;

use views_support::{fixture_state, templates};

fn contains_edges(m: &serde_json::Value) -> Vec<(String, String)> {
    m["graph"]["edges"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|edge| edge["virtual"] == true)
        .map(|edge| {
            assert_eq!(edge["label"], "contains");
            (
                edge["from"].as_str().unwrap().to_string(),
                edge["to"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn graph_clusters(m: &serde_json::Value) -> std::collections::BTreeMap<String, String> {
    m["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            (
                n["id"].as_str().unwrap().to_string(),
                n["cluster"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

#[test]
fn graph_root_node_keeps_id_and_uses_given_project_title() {
    let st = fixture_state();
    let m = graph::model(&st, false, "g14-lock");
    let nodes = m["graph"]["nodes"].as_array().unwrap();
    let root = nodes
        .iter()
        .find(|n| n["id"] == "Project")
        .expect("root node");
    assert_eq!(root["id"], "Project", "ROOT_ID unchanged");
    assert_eq!(
        root["title"], "g14-lock",
        "root title follows the project name"
    );
    let m = graph::model(&st, false, graph::ROOT_TITLE);
    let nodes = m["graph"]["nodes"].as_array().unwrap();
    let root = nodes
        .iter()
        .find(|n| n["id"] == "Project")
        .expect("root node");
    assert_eq!(root["title"], graph::ROOT_TITLE, "default title fallback");
}

const GRAPH_CLUSTER_LOCK: &str = r#"@grove 1
# AUTO-GENERATED. Do not edit. Use `grove` CLI.
# checksum: sha256:fixture
a A-01 status=present t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Area one"
  surface: src/a.rs

a A-02 status=present t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Area two"

g G-01 status=unverified fitness_kind=count t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Goal one"
  area: A-01

g G-02 status=unverified fitness_kind=count t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Goal two"
  area: A-01

g G-03 status=unverified fitness_kind=count t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Goal three"
  area: A-02

g G-04 status=unverified fitness_kind=count t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Orphan goal"

t T-01 status=open t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Theme"

w W-01 type=feature status=proposed cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Work one"
  goals: G-01

w W-02 type=feature status=proposed cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Two goals"
  goals: G-01, G-02

w W-03 type=feature status=proposed cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Theme only"
  theme: T-01

w W-04 type=feature status=proposed cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Orphan work"

y Y-01 status=active t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Matching probe"
  surface: src/a.rs

y Y-02 status=active t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Unmatched probe"
  surface: src/zzz.rs

q Q-01 status=open cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Edgeless question"
"#;

#[test]
fn graph_model_cluster_groups_area_subtrees() {
    let st = parse_fixture(GRAPH_CLUSTER_LOCK).expect("fixture parses");
    let clusters = graph_clusters(&graph::model(&st, false, graph::ROOT_TITLE));
    for id in ["A-01", "G-01", "G-02", "W-01", "W-02", "Y-01"] {
        assert_eq!(clusters[id], "A-01", "{id} belongs to the A-01 subtree");
    }
    for id in ["A-02", "G-03"] {
        assert_eq!(clusters[id], "A-02", "{id} belongs to the A-02 subtree");
    }
}

#[test]
fn graph_model_cluster_sends_root_attached_nodes_to_root() {
    let st = parse_fixture(GRAPH_CLUSTER_LOCK).expect("fixture parses");
    let clusters = graph_clusters(&graph::model(&st, false, graph::ROOT_TITLE));
    for id in ["Project", "G-04", "W-03", "W-04", "T-01", "Y-02", "Q-01"] {
        assert_eq!(
            clusters[id],
            graph::ROOT_CLUSTER,
            "{id} hangs directly off Project"
        );
    }
}

const GRAPH_CLUSTER_MULTI_LOCK: &str = r#"@grove 1
# AUTO-GENERATED. Do not edit. Use `grove` CLI.
# checksum: sha256:fixture
a A-01 status=present t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Area one"

a A-02 status=present t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Area two"

g G-01 status=unverified fitness_kind=count t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Goal in area two"
  area: A-02

g G-02 status=unverified fitness_kind=count t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Goal in area one"
  area: A-01

w W-01 type=feature status=proposed cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Cross-area work"
  goals: G-01, G-02
"#;

#[test]
fn graph_model_cluster_work_follows_smallest_goal() {
    let st = parse_fixture(GRAPH_CLUSTER_MULTI_LOCK).expect("fixture parses");
    let clusters = graph_clusters(&graph::model(&st, false, graph::ROOT_TITLE));
    assert_eq!(clusters["W-01"], "A-02");
    assert_eq!(clusters["G-01"], "A-02");
    assert_eq!(clusters["G-02"], "A-01");
}

#[test]
fn graph_model_cluster_stable_under_kind_filter() {
    let st = parse_fixture(GRAPH_CLUSTER_LOCK).expect("fixture parses");
    let all = graph_clusters(&graph::model(&st, false, graph::ROOT_TITLE));
    for kind in ["a", "g", "w", "y"] {
        let filtered = graph_clusters(&graph::model_filtered(
            &st,
            false,
            kind,
            "",
            graph::ROOT_TITLE,
        ));
        for (id, cluster) in &filtered {
            assert_eq!(all[id], *cluster, "{id} changed cluster under kind={kind}");
        }
    }
}

#[test]
fn graph_model_cluster_stable_under_focus() {
    let st = parse_fixture(GRAPH_CLUSTER_LOCK).expect("fixture parses");
    let all = graph_clusters(&graph::model(&st, false, graph::ROOT_TITLE));
    let focused = graph_clusters(&graph::model_filtered(
        &st,
        false,
        "all",
        "G-01",
        graph::ROOT_TITLE,
    ));
    assert!(focused.len() > 2);
    for (id, cluster) in &focused {
        assert_eq!(all[id], *cluster, "{id} changed cluster under focus");
    }
}

fn graph_node_ids(m: &serde_json::Value) -> Vec<String> {
    let mut ids: Vec<String> = m["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect();
    ids.sort();
    ids
}

#[test]
fn graph_model_kind_filter_keeps_containment_ancestors() {
    let st = fixture_state();
    let m = graph::model_filtered(&st, false, "g", "", graph::ROOT_TITLE);
    assert_eq!(m["kind"], "g");
    assert_eq!(m["node_count"], 3);
    assert_eq!(m["edge_count"], 0);
    assert_eq!(m["virtual_edge_count"], 3);
    assert_eq!(graph_node_ids(&m), ["A-01", "G-01", "G-02", "Project"]);
    let contains = contains_edges(&m);
    for expected in [("Project", "A-01"), ("A-01", "G-01"), ("A-01", "G-02")] {
        assert!(
            contains.contains(&(expected.0.to_string(), expected.1.to_string())),
            "missing contains edge {} -> {}",
            expected.0,
            expected.1
        );
    }
    let filters = m["filters"].as_array().unwrap();
    let g_tab = filters.iter().find(|f| f["status"] == "g").unwrap();
    assert_eq!(g_tab["active"], true);
    assert_eq!(g_tab["count"], 2);
    assert_eq!(g_tab["label"], "Goals (G)");
    let all_tab = filters.iter().find(|f| f["status"] == "all").unwrap();
    assert_eq!(all_tab["active"], false);
    assert_eq!(all_tab["count"], 15);
    assert_eq!(all_tab["label"], "All");
}

#[test]
fn graph_model_filter_labels_follow_status_bar_names() {
    let st = parse_fixture(
        r#"@grove 1
# AUTO-GENERATED. Do not edit. Use `grove` CLI.
# checksum: sha256:fixture
a A-01 status=present t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Area"
g G-01 status=unverified fitness_kind=count t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Goal"
w W-01 type=feature status=ready cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Work"
t T-01 status=open t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Theme"
q Q-01 status=open cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Question"
b B-01 status=proposed cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Bet"
y Y-01 status=active t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Probe"
d D-01 status=accepted t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Decision"
"#,
    )
    .expect("fixture parses");
    let m = graph::model(&st, false, graph::ROOT_TITLE);
    let filters = m["filters"].as_array().unwrap();
    let labels: Vec<(&str, &str)> = filters
        .iter()
        .map(|f| (f["status"].as_str().unwrap(), f["label"].as_str().unwrap()))
        .collect();
    assert_eq!(
        labels,
        [
            ("all", "All"),
            ("a", "Areas (A)"),
            ("g", "Goals (G)"),
            ("w", "Work (W)"),
            ("t", "Themes (T)"),
            ("q", "Questions (Q)"),
            ("b", "Assumptions (B)"),
            ("y", "Discovery (Y)"),
            ("d", "Decisions (D)"),
        ]
    );
}

#[test]
fn graph_model_kind_filter_work_keeps_goal_theme_area_chain() {
    let st = fixture_state();
    let m = graph::model_filtered(&st, false, "w", "", graph::ROOT_TITLE);
    assert_eq!(m["node_count"], 8);
    assert_eq!(m["edge_count"], 2);
    assert_eq!(m["virtual_edge_count"], 9);
    assert_eq!(
        graph_node_ids(&m),
        ["A-01", "G-01", "G-02", "Project", "T-01", "W-01", "W-02", "W-03", "W-04"]
    );
    let filters = m["filters"].as_array().unwrap();
    let statuses: Vec<&str> = filters
        .iter()
        .map(|f| f["status"].as_str().unwrap())
        .collect();
    assert_eq!(statuses, ["all", "a", "g", "w", "t", "q", "b", "y"]);
}

#[test]
fn graph_model_focus_keeps_subtree_neighbors_ancestors() {
    let st = fixture_state();
    let m = graph::model_filtered(&st, false, "all", "G-01", graph::ROOT_TITLE);
    assert_eq!(m["focus"], "G-01");
    assert_eq!(m["focus_label"], "G-01 - Ship the API (g)");
    assert_eq!(m["node_count"], 8);
    assert_eq!(m["edge_count"], 3);
    assert_eq!(m["virtual_edge_count"], 7);
    assert_eq!(
        graph_node_ids(&m),
        ["A-01", "B-01", "G-01", "Project", "Q-01", "T-01", "W-01", "W-02", "W-04"]
    );
}

#[test]
fn graph_model_kind_tabs_reflect_archived_toggle() {
    let st = fixture_state();
    let m = graph::model_filtered(&st, true, "all", "", graph::ROOT_TITLE);
    let filters = m["filters"].as_array().unwrap();
    let w_tab = filters.iter().find(|f| f["status"] == "w").unwrap();
    assert_eq!(w_tab["count"], 5);
    let all_tab = filters.iter().find(|f| f["status"] == "all").unwrap();
    assert_eq!(all_tab["count"], 16);
}

#[test]
fn graph_model_focus_outside_kind_resets_to_all() {
    let st = fixture_state();
    let m = graph::model_filtered(&st, false, "y", "G-01", graph::ROOT_TITLE);
    assert_eq!(m["kind"], "all");
    assert_eq!(m["focus"], "G-01");
    assert_eq!(
        graph_node_ids(&m),
        ["A-01", "B-01", "G-01", "Project", "Q-01", "T-01", "W-01", "W-02", "W-04"]
    );
}

#[test]
fn graph_model_focus_unknown_id_ignored() {
    let st = fixture_state();
    let m = graph::model_filtered(&st, false, "all", "Z-99", graph::ROOT_TITLE);
    assert_eq!(m["focus"], "");
    assert_eq!(m["node_count"], 15);
    assert_eq!(m["virtual_edge_count"], 12);
}

#[test]
fn graph_fragment_shows_kind_tabs_and_focus_select() {
    let st = fixture_state();
    let html = templates()
        .render("graph", &graph::model(&st, false, graph::ROOT_TITLE))
        .unwrap();
    assert!(html.contains(r#"role="tablist""#));
    assert!(html.contains(r#"data-action="filter" data-status="all""#));
    for kind in ["a", "g", "w", "t", "q", "b", "y"] {
        assert!(
            html.contains(&format!(r#"data-action="filter" data-status="{kind}""#)),
            "missing {kind} tab"
        );
    }
    assert!(
        !html.contains(r#"data-action="filter" data-status="d""#),
        "no d nodes in the fixture, so no d tab"
    );
    assert!(html.contains(
        r#"data-action="filter" data-status="all" aria-selected="true">All<span class="filter-tab-count">15</span>"#
    ));
    for (kind, label) in [
        ("a", "Areas (A)"),
        ("g", "Goals (G)"),
        ("w", "Work (W)"),
        ("t", "Themes (T)"),
        ("q", "Questions (Q)"),
        ("b", "Assumptions (B)"),
        ("y", "Discovery (Y)"),
    ] {
        assert!(
            html.contains(&format!(
                r#"data-status="{kind}" aria-selected="false">{label}<span"#
            )),
            "missing label {label}"
        );
    }
    assert!(html.contains(r#">Work (W)<span class="filter-tab-count">4</span>"#));
    assert!(html.contains(r#"id="graph-focus""#));
    assert!(html.contains("Focus a node..."));
    assert!(html.contains("W-01 - Themed alpha (w)"));
    assert!(
        !html.contains("titled Project"),
        "verbose legend caption removed from the copy pass"
    );
    assert!(!html.contains("the project name"));
    assert!(!html.contains('\u{b7}'));
    assert!(!html.contains('\u{2013}'));
    assert!(!html.contains('\u{2014}'));
}

#[test]
fn graph_fragment_focus_shows_selected_label_and_clear() {
    let st = fixture_state();
    let html = templates()
        .render(
            "graph",
            &graph::model_filtered(&st, false, "all", "G-01", graph::ROOT_TITLE),
        )
        .unwrap();
    assert!(html.contains(r#"id="graph-focus-clear""#));
    assert!(html.contains("G-01 - Ship the API (g)"));
    assert!(html.contains(r#"data-kind="all" data-focus="G-01""#));
}
