use grove_core::parse_fixture;
use grove_desktop_lib::templates::ui_dir;
use grove_desktop_lib::views::{discovery, goals, overview};

mod common;
mod views_support;

use views_support::{fixture_state, templates, FIXTURE};

#[test]
fn icon_helper_inlines_svg_with_size() {
    let st = parse_fixture(
        r#"@grove 1
# AUTO-GENERATED. Do not edit. Use `grove` CLI.
# checksum: sha256:fixture

a A-01 status=present t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Area"
"#,
    )
    .expect("fixture parses");
    let tpl = templates();
    let html = tpl.render("discovery", &discovery::model(&st, "")).unwrap();
    assert!(html.contains("No active discoveries"));
    assert!(
        !html.contains("No glossary terms"),
        "glossary empty-state removed from the copy pass"
    );
    assert!(html.contains("class=\"icon empty-state-icon\""));
    assert!(html.contains("width=\"48\""));
    assert!(html.contains("height=\"48\""));
}

#[test]
fn packet_fragment_renders_mutation_forms() {
    let model = serde_json::json!({
        "works": [],
        "selected": "W-01",
        "packet": {
            "id": "W-01",
            "title": "Themed alpha",
            "status": "ready",
            "text": "Work:\n    ID: W-01\n    Title: <hostile & authored>\n",
        },
    });
    let html = templates().render("packet", &model).unwrap();
    assert!(html.contains("Work:\n    ID: W-01\n    Title: &lt;hostile &amp; authored&gt;\n"));
    assert!(!html.contains("<hostile & authored>"));
    assert!(!html.contains("```json"));
    assert!(!html.contains("markdown"));
    assert!(html.contains(r#"data-packet-id="W-01""#));
    assert!(html.contains(r#"id="packet-evidence-text""#));
    assert!(html.contains(r#"id="packet-evidence-submit""#));
    assert!(html.contains(r#"id="packet-evidence-error""#));
    assert!(html.contains(r#"id="packet-status-select""#));
    assert!(html.contains(r#"<option value="ready" selected>ready</option>"#));
    assert!(html.contains(r#"id="packet-status-submit""#));
    assert!(html.contains(r#"id="packet-link-label""#));
    assert!(html.contains(r#"<option value="blocks" selected>blocks</option>"#));
    assert!(html.contains("distills"));
    assert!(html.contains(r#"id="packet-link-target""#));
    assert!(html.contains(r#"id="packet-link-add""#));
    assert!(html.contains(r#"id="packet-link-remove""#));
    assert!(html.contains(r#"id="add-node-modal""#));
}

#[test]
fn packet_fragment_trigger_shows_selected_text_or_placeholder() {
    let selected = serde_json::json!({
        "works": [{"id": "W-01", "label": "W-01 - Themed alpha"}],
        "selected": "W-01",
        "selectedText": "W-01 - Themed alpha",
    });
    let html = templates().render("packet", &selected).unwrap();
    assert!(html.contains(r#"<div class="searchable-select-trigger">W-01 - Themed alpha</div>"#));
    assert!(!html.contains("Select a work item..."));

    let bare = serde_json::json!({
        "works": [{"id": "W-01", "label": "W-01 - Themed alpha"}],
        "selected": "",
    });
    let html = templates().render("packet", &bare).unwrap();
    assert!(html.contains(r#"<div class="searchable-select-trigger">Select a work item...</div>"#));
    assert!(html.contains(r#"<div class="empty-state">"#));
    assert!(html.contains(r#"class="icon empty-state-icon""#));
    assert!(html.contains("Pick a work item to render its execution packet."));
    assert!(
        !html.contains(r#"<p class="empty-state-title">"#),
        "prompt keeps no title"
    );
}

fn packet_temp_root() -> (std::sync::MutexGuard<'static, ()>, std::path::PathBuf) {
    let (guard, _home) = common::isolated_grove_home("packet");
    let dir = std::env::temp_dir().join(format!(
        "grove-desktop-packet-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(dir.join(".grove")).unwrap();
    std::fs::write(
        dir.join(".grove").join("state.lock"),
        FIXTURE.replace(
            "sha256:fixture",
            "sha256:0000000000000000000000000000000000000000000000000000000000000000",
        ),
    )
    .unwrap();
    let r = grove_core::run_cli(&[
        "repair".to_string(),
        "--confirm".to_string(),
        format!("--root={}", dir.display()),
    ]);
    assert_eq!(
        r.code,
        grove_core::EXIT_OK,
        "repair failed: {}",
        r.err_rendered(false)
    );
    (guard, dir)
}

#[test]
fn packet_view_trigger_shows_routed_work() {
    let (guard, dir) = packet_temp_root();
    let root = dir.to_string_lossy().into_owned();
    let html = grove_desktop_lib::views::render_view(
        &templates(),
        &root,
        "packet",
        &serde_json::json!({ "id": "W-01" }),
    )
    .unwrap();
    assert!(html.contains(r#"<div class="searchable-select-trigger">W-01 - Themed alpha</div>"#));
    assert!(!html.contains("Select a work item..."));

    let html = grove_desktop_lib::views::render_view(
        &templates(),
        &root,
        "packet",
        &serde_json::json!({}),
    )
    .unwrap();
    assert!(html.contains(r#"<div class="searchable-select-trigger">Select a work item...</div>"#));
    drop(guard);
}

#[test]
fn add_modal_markup_covers_all_kinds() {
    let html = templates()
        .render("add-modal", &serde_json::json!({}))
        .unwrap();
    assert!(html.contains(r#"id="add-node-modal""#));
    assert!(html.contains(r#"id="add-node-kind""#));
    assert!(html.contains(r#"id="add-node-title""#));
    assert!(html.contains(r#"id="add-node-submit""#));
    assert!(html.contains(r#"id="add-node-cancel""#));
    assert!(html.contains(r#"id="add-node-error""#));
    for kind in ["w", "q", "b", "d", "y", "g", "t", "a"] {
        assert!(
            html.contains(&format!(r#"value="{kind}""#)),
            "kind option {kind}"
        );
        assert!(
            html.contains(&format!(r#"data-add-kind="{kind}""#)),
            "kind section {kind}"
        );
    }
    assert!(html.contains(r#"id="add-w-type""#));
    assert!(html.contains(r#"id="add-w-cynefin""#));
    assert!(html.contains(r#"id="add-w-goals""#));
    assert!(html.contains(r#"id="add-w-goal-deltas""#));
    assert!(html.contains(r#"id="add-w-tags""#));
    assert!(html.contains(r#"id="add-y-from""#));
    assert!(html.contains(r#"id="add-g-area""#));
    assert!(html.contains(r#"id="add-a-surface""#));

    let st = fixture_state();
    let goals_html = templates().render("goals", &goals::model(&st)).unwrap();
    assert!(goals_html.contains(r#"id="add-node-modal""#));
}

const OVERVIEW_LOCK: &str = r#"@grove 1
# AUTO-GENERATED. Do not edit. Use `grove` CLI.
# checksum: sha256:0000000000000000000000000000000000000000000000000000000000000000
a A-01 status=present t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Area"

g G-01 status=unverified fitness_kind=count t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Goal one"
  area: A-01
  fitness_target: 4
  fitness_current: 1

g G-02 status=verified fitness_kind=boolean t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Goal two"
  area: A-01
  fitness_current: true

w W-01 type=feature status=proposed cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Work one"
  goals: G-01

w W-02 type=bug status=ready cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Work two"

w W-03 type=bug status=progress cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Work three"

w W-04 type=bug status=done cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Work four"

w W-05 type=bug status=rejected cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Work five"

q Q-01 status=open cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Question one"
q Q-02 status=answered cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Question two"

b B-01 status=proposed cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Bet one"
b B-02 status=testing cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Bet two"
b B-03 status=validated cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Bet three"
b B-04 status=invalidated_blocking cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Bet four"

y Y-01 status=active t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Probe one"
y Y-02 status=stale t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Probe two"

:archive
w W-09 type=bug status=done cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Archived work"
"#;

fn overview_fixture_model() -> serde_json::Value {
    let st = fixture_state();
    overview::model(&st, &[], "2026-07-27T00:00:00Z")
}

fn overview_temp_root(tag: &str) -> (std::sync::MutexGuard<'static, ()>, std::path::PathBuf) {
    let (guard, _home) = common::isolated_grove_home(tag);
    let dir = std::env::temp_dir().join(format!(
        "grove-desktop-overview-{}-{}-{}",
        std::process::id(),
        tag,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(dir.join(".grove")).unwrap();
    std::fs::write(dir.join(".grove").join("state.lock"), OVERVIEW_LOCK).unwrap();
    let r = grove_core::run_cli(&[
        "repair".to_string(),
        "--confirm".to_string(),
        format!("--root={}", dir.display()),
    ]);
    assert_eq!(
        r.code,
        grove_core::EXIT_OK,
        "repair failed: {}",
        r.err_rendered(false)
    );
    (guard, dir)
}

fn work_segment(m: &serde_json::Value, status: &str) -> serde_json::Value {
    m["work"]["segments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["status"] == status)
        .unwrap_or_else(|| panic!("work segment {status}"))
        .clone()
}

#[test]
fn overview_model_content_health_and_flat_trend() {
    let m = overview_fixture_model();
    assert_eq!(m["content"]["c"], 3);
    assert_eq!(m["content"]["v"], 6);
    assert_eq!(m["content"]["ratio"], "0.50");
    assert_eq!(m["content"]["trend_points"], 1);
    assert_eq!(m["content"]["trend_delta"], 0);
    assert_eq!(m["content"]["trend_dir"], "flat");
    assert_eq!(m["content"]["trend_variant"], "neutral");
    assert_eq!(m["content"]["trend_label"], "0 over last 1 point");
    assert_eq!(m["content"]["spark_c"], "0.0,14.0 120.0,14.0");
    assert_eq!(m["content"]["spark_v"], "0.0,1.0 120.0,1.0");
}

#[test]
fn overview_model_work_segments() {
    let m = overview_fixture_model();
    assert_eq!(m["work"]["open"], 3);
    let segs = m["work"]["segments"].as_array().unwrap();
    let order: Vec<&str> = segs.iter().map(|s| s["status"].as_str().unwrap()).collect();
    assert_eq!(order, ["proposed", "ready", "progress", "done", "rejected"]);
    assert_eq!(work_segment(&m, "proposed")["count"], 1);
    assert_eq!(work_segment(&m, "proposed")["valueText"], "1");
    assert_eq!(work_segment(&m, "proposed")["variant"], "neutral");
    assert_eq!(work_segment(&m, "ready")["count"], 1);
    assert_eq!(work_segment(&m, "ready")["variant"], "info");
    assert_eq!(work_segment(&m, "progress")["count"], 1);
    assert_eq!(work_segment(&m, "progress")["variant"], "accent");
    assert_eq!(work_segment(&m, "done")["count"], 1);
    assert_eq!(work_segment(&m, "done")["variant"], "success");
    assert_eq!(work_segment(&m, "rejected")["count"], 0);
    assert_eq!(work_segment(&m, "rejected")["variant"], "danger");
    assert_eq!(work_segment(&m, "rejected")["widthPct"], 0);
    let pct = work_segment(&m, "done")["widthPct"].as_f64().unwrap();
    assert!((pct - 25.0).abs() < 1e-9, "done widthPct {pct}");
    assert!(m["work"].get("rows").is_none());
    assert!(m["work"].get("wip").is_none());
}

#[test]
fn overview_model_goal_rows() {
    let m = overview_fixture_model();
    let goals = m["goals"].as_array().unwrap();
    assert_eq!(goals.len(), 2);
    assert_eq!(goals[0]["id"], "G-01");
    assert_eq!(goals[0]["title"], "Ship the API");
    assert_eq!(goals[0]["fitness_label"], "1 / 4");
    assert_eq!(goals[1]["id"], "G-02");
    assert_eq!(goals[1]["title"], "Dogfood the loop");
    assert_eq!(goals[1]["fitness_label"], "3 / 3");
    for g in goals {
        for dropped in ["status", "status_variant", "has_bar", "percent"] {
            assert!(g.get(dropped).is_none(), "goal still exposes {dropped}");
        }
    }
    assert_eq!(m["goals_count"], 2);
    assert_eq!(m["goals_empty"], false);
}

#[test]
fn overview_model_recent_discoveries_capped_and_sorted() {
    let m = overview_fixture_model();
    let items = m["discovery_items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["id"], "Y-01");
    assert_eq!(items[0]["title"], "Active probe");
    assert_eq!(items[1]["id"], "Y-02");
    assert_eq!(m["discovery_empty"], false);
    assert!(m["discovery"].is_null(), "old discovery counts gone");

    let lock = r#"@grove 1
# AUTO-GENERATED. Do not edit. Use `grove` CLI.
# checksum: sha256:fixture
y Y-01 status=active t_created=2026-07-27T00:00:00Z t_updated=2026-07-20T00:00:00Z "P1"
y Y-02 status=active t_created=2026-07-27T00:00:00Z t_updated=2026-07-21T00:00:00Z "P2"
y Y-03 status=stale t_created=2026-07-27T00:00:00Z t_updated=2026-07-22T00:00:00Z "P3"
y Y-04 status=active t_created=2026-07-27T00:00:00Z t_updated=2026-07-23T00:00:00Z "P4"
y Y-05 status=active t_created=2026-07-27T00:00:00Z t_updated=2026-07-24T00:00:00Z "P5"
y Y-06 status=active t_created=2026-07-27T00:00:00Z t_updated=2026-07-25T00:00:00Z "P6"
y Y-07 status=active t_created=2026-07-27T00:00:00Z t_updated=2026-07-26T00:00:00Z "P7"
"#;
    let st = parse_fixture(lock).expect("fixture parses");
    let m = overview::model(&st, &[], "2026-07-27T00:00:00Z");
    let ids: Vec<&str> = m["discovery_items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["Y-07", "Y-06", "Y-05", "Y-04", "Y-03", "Y-02"]);
}

#[test]
fn overview_model_nav_cards() {
    let m = overview_fixture_model();
    let cards = m["nav_cards"].as_array().unwrap();
    assert_eq!(cards.len(), 7);
    let routes: Vec<&str> = cards.iter().map(|c| c["route"].as_str().unwrap()).collect();
    assert_eq!(
        routes,
        [
            "areas",
            "discovery",
            "goals",
            "work",
            "themes",
            "graph",
            "packet"
        ]
    );
    let icons = ui_dir().join("icons");
    for c in cards {
        assert!(!c["title"].as_str().unwrap().is_empty());
        assert!(!c["description"].as_str().unwrap().is_empty());
        let icon = c["icon_name"].as_str().unwrap();
        assert!(
            icons.join(format!("{icon}.svg")).exists(),
            "missing icon {icon}.svg"
        );
    }
}

#[test]
fn overview_status_bar_model_counts() {
    let st = fixture_state();
    let m = overview::status_bar_model(&st, Some(std::time::SystemTime::now()), Some(2048));
    assert_eq!(m["c"], 3);
    assert_eq!(m["v"], 6);
    assert_eq!(m["g"], 2);
    assert_eq!(m["ready"], 1);
    assert_eq!(m["done"], 1);
    assert_eq!(m["lock"], "2.0 KB");
    assert_eq!(m["updated"], "just now");
}

#[test]
fn overview_status_bar_lock_size_label() {
    assert_eq!(overview::lock_size_label(None), "n/a");
    assert_eq!(overview::lock_size_label(Some(512)), "512 B");
    assert_eq!(overview::lock_size_label(Some(1024)), "1.0 KB");
    assert_eq!(overview::lock_size_label(Some(1536)), "1.5 KB");
    assert_eq!(overview::lock_size_label(Some(3 * 1024 * 1024)), "3.0 MB");
}

#[test]
fn overview_status_bar_updated_label_edges() {
    let now = std::time::SystemTime::now();
    let at = |secs: u64| Some(now - std::time::Duration::from_secs(secs));
    assert_eq!(overview::updated_label(now, at(5)), "just now");
    assert_eq!(overview::updated_label(now, at(45)), "45s ago");
    assert_eq!(overview::updated_label(now, at(12 * 60)), "12m ago");
    assert_eq!(overview::updated_label(now, at(3 * 3600)), "3h ago");
    assert_eq!(overview::updated_label(now, at(2 * 86400)), "2d ago");
    assert_eq!(overview::updated_label(now, None), "n/a");

    let st = fixture_state();
    assert_eq!(
        overview::status_bar_model(&st, None, None)["updated"],
        "n/a"
    );
    assert_eq!(overview::status_bar_model(&st, None, None)["lock"], "n/a");
}

#[test]
fn overview_trend_windows_last_30_and_direction() {
    let series: Vec<(String, i64, i64)> = (0..35)
        .map(|i| (format!("2026-07-{:02}T00:00:00Z", i + 1), i, 0))
        .collect();
    let t = overview::trend_from_series(&series);
    assert_eq!(t.points, 30);
    assert_eq!(t.delta, 29);
    assert_eq!(t.dir, "up");
    assert_eq!(t.variant, "success");
    assert_eq!(t.label, "+29 over last 30 points");
    assert_eq!(t.spark_c.split(' ').count(), 30);
    assert!(t.spark_c.starts_with("0.0,23.2"), "{}", t.spark_c);
    assert!(t.spark_c.ends_with("120.0,1.0"), "{}", t.spark_c);

    let down: Vec<(String, i64, i64)> = (0..5).map(|i| ("t".to_string(), 10 - i, 0)).collect();
    let t = overview::trend_from_series(&down);
    assert_eq!(t.delta, -4);
    assert_eq!(t.dir, "down");
    assert_eq!(t.variant, "danger");
    assert_eq!(t.label, "-4 over last 5 points");

    let single = overview::trend_from_series(&[("t".to_string(), 2, 2)]);
    assert_eq!(single.points, 1);
    assert_eq!(single.dir, "flat");
    assert_eq!(single.label, "0 over last 1 point");
    assert_eq!(single.spark_c, "0.0,1.0 120.0,1.0");

    let empty = overview::trend_from_series(&[]);
    assert_eq!(empty.points, 0);
    assert_eq!(empty.label, "no history");
}

#[test]
fn overview_fragment_renders_cards_and_deep_links() {
    let m = overview_fixture_model();
    let html = templates().render("overview", &m).unwrap();
    assert!(html.contains(r#"class="view view-overview""#));
    for id in [
        "overview-content",
        "overview-work",
        "overview-goals",
        "overview-discovery",
    ] {
        assert!(html.contains(&format!(r#"id="{id}""#)), "card {id}");
    }
    let order: Vec<usize> = [
        r#"class="overview-grid""#,
        r#"id="overview-content""#,
        r#"id="overview-work""#,
        r#"id="overview-goals""#,
        r#"id="overview-discovery""#,
        r#"class="nav-cards""#,
    ]
    .iter()
    .map(|n| html.find(n).unwrap_or_else(|| panic!("missing {n}")))
    .collect();
    assert!(
        order.windows(2).all(|w| w[0] < w[1]),
        "bento 2x2 grid: content+work row 1, goals+discovery row 2, nav-cards last"
    );
    assert!(
        !html.contains("overview-col"),
        "column wrappers removed in favor of the 2x2 grid"
    );
    for level in ["discovery", "goals", "themes"] {
        assert!(
            html.contains(&format!(r#"data-action="goto" data-level="{level}""#)),
            "goto {level}"
        );
    }
    assert!(html.contains(r#"class="overview-spark""#));
    assert!(html.contains("Content (C)"));
    assert!(html.contains("Uncertainty (V)"));
    assert!(html.contains("Content (C) / Uncertainty (V) ratio"));
    assert!(
        html.contains(r#"<span class="overview-k">Content (C) trend</span><span class="overview-v">0 over last 1 point</span>"#),
        "trend renders as plain text"
    );
    assert!(
        !html.contains(r#">0 over last 1 point</span></span>"#),
        "no trend badge"
    );
    assert!(
        html.contains(r#"<span class="overview-figure-label"><span class="overview-swatch overview-swatch-c" aria-hidden="true"></span>Content (C)</span>"#),
        "C label carries decorative spark-c swatch"
    );
    assert!(
        html.contains(r#"<span class="overview-k"><span class="overview-swatch overview-swatch-v" aria-hidden="true"></span>Uncertainty (V)</span>"#),
        "V label carries decorative spark-v swatch"
    );
    assert_eq!(
        html.matches("overview-swatch ").count(),
        2,
        "exactly two swatches"
    );
    assert!(
        html.contains(r#"<span class="overview-k">Content (C) / Uncertainty (V) ratio</span>"#),
        "ratio row has no swatch"
    );
    assert!(html.contains("0.50"));
    assert_eq!(
        html.matches("segmented-bar-legend-item").count(),
        5,
        "legend keeps zero-count statuses"
    );
    assert_eq!(
        html.matches("segmented-bar-segment").count(),
        4,
        "zero-count status gets no track segment"
    );
    assert!(html.contains("segmented-bar-c-accent"));
    assert!(html.contains("Ship the API"));
    assert!(html.contains("(1 / 4)"));
    assert!(!html.contains("fitness-bar"), "goal progress bars removed");
    assert!(!html.contains(r#"<span class="badge badge-warning">unverified</span>"#));
    assert!(html.contains("Active probe"));
    assert!(html.contains("Stale probe"));
    assert!(!html.contains("invalidated blocking B"));
    assert_eq!(html.matches(r#"class="nav-card""#).count(), 7, "nav cards");
    for route in [
        "areas",
        "discovery",
        "goals",
        "work",
        "themes",
        "graph",
        "packet",
    ] {
        assert!(
            html.contains(r#"class="nav-card" title="#)
                && html.contains(&format!(r#"data-level="{route}""#)),
            "nav card {route}"
        );
    }
    assert!(html.contains("Coverage and health per knowledge area."));
    assert!(html.contains(r#"id="add-node-modal""#));
}

#[test]
fn overview_fragment_discovery_empty_state() {
    let mut m = overview_fixture_model();
    m["discovery_items"] = serde_json::json!([]);
    m["discovery_empty"] = serde_json::json!(true);
    let html = templates().render("overview", &m).unwrap();
    assert!(html.contains(r#"<div class="empty-state empty-state-compact">"#));
    assert!(
        html.contains(r#"width="32" height="32""#),
        "compact ghost icon"
    );
    assert!(html.contains("No discoveries yet."));
    assert!(!html.contains('\u{b7}'));
    assert!(!html.contains('\u{2013}'));
    assert!(!html.contains('\u{2014}'));
}

#[test]
fn overview_fragment_goals_empty_state() {
    let mut m = overview_fixture_model();
    m["goals"] = serde_json::json!([]);
    m["goals_empty"] = serde_json::json!(true);
    let html = templates().render("overview", &m).unwrap();
    assert!(html.contains(r#"<div class="empty-state empty-state-compact">"#));
    assert!(html.contains("No goals in the lock."));
}

#[test]
fn overview_render_on_temp_root_matches_hand_built_lock() {
    let (guard, dir) = overview_temp_root("render");
    let root = dir.to_string_lossy().into_owned();
    let st = grove_desktop_lib::views::load_state(&root).unwrap();
    let m = overview::model(&st, &[], "2026-07-27T00:00:00Z");

    assert_eq!(m["content"]["c"], 3);
    assert_eq!(m["content"]["v"], 6);
    assert_eq!(m["content"]["ratio"], "0.50");
    assert_eq!(m["work"]["open"], 3);
    assert_eq!(work_segment(&m, "proposed")["count"], 1);
    assert_eq!(work_segment(&m, "ready")["count"], 1);
    assert_eq!(work_segment(&m, "progress")["count"], 1);
    assert_eq!(work_segment(&m, "done")["count"], 1);
    assert_eq!(work_segment(&m, "rejected")["count"], 1);

    let goals = m["goals"].as_array().unwrap();
    assert_eq!(goals.len(), 2);
    assert_eq!(goals[0]["id"], "G-01");
    assert_eq!(goals[0]["fitness_label"], "1 / 4");
    assert_eq!(goals[1]["id"], "G-02");
    assert_eq!(goals[1]["fitness_label"], "boolean: true");

    let items = m["discovery_items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["id"], "Y-01");
    assert_eq!(items[1]["id"], "Y-02");

    let sb = overview::status_bar_model(&st, Some(std::time::SystemTime::now()), Some(100));
    assert_eq!(sb["c"], 3);
    assert_eq!(sb["v"], 6);
    assert_eq!(sb["g"], 2);
    assert_eq!(sb["ready"], 1);
    assert_eq!(sb["done"], 1);
    assert_eq!(sb["updated"], "just now");

    let html = grove_desktop_lib::views::render_view(
        &templates(),
        &root,
        "overview",
        &serde_json::json!({}),
    )
    .unwrap();
    assert!(html.contains(r#"class="view view-overview""#));
    assert!(html.contains("Goal one"));
    assert!(html.contains("Goal two"));
    assert!(html.contains("Probe one"));
    assert!(html.contains("Probe two"));
    assert!(!html.contains("Archived work"));
    drop(guard);
}
