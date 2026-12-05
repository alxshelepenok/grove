use grove_core::parse_fixture;
use grove_desktop_lib::templates::ui_dir;
use grove_desktop_lib::views::{areas, discovery, goals, themes};

mod common;
mod views_support;

use views_support::{fixture_state, templates};

const GLOSSARY: &str = r#"# Glossary

| Term | Definition | Source |
| --- | --- | --- |
| normalization | Masking volatile values at capture time | D-01 |
| causal inversion | Dependency opposing information flow | W-02 |
"#;

#[test]
fn goals_model_shapes_fitness_and_work() {
    let st = fixture_state();
    let m = goals::model(&st);
    let goals = m["goals"].as_array().unwrap();
    assert_eq!(goals.len(), 2);

    assert_eq!(goals[0]["id"], "G-01");
    assert_eq!(goals[0]["percent"], 25);
    assert_eq!(goals[0]["fitness_label"], "1 / 4");
    assert_eq!(goals[0]["has_bar"], true);
    assert_eq!(goals[0]["works"], 3);

    assert_eq!(goals[1]["id"], "G-02");
    assert_eq!(goals[1]["percent"], 100);
    assert_eq!(goals[1]["fitness_label"], "3 / 3");
    assert_eq!(goals[1]["works"], 1);

    for g in goals {
        assert!(g.get("chi").is_none(), "chi dropped from goal model");
    }
    assert!(
        m.get("chi_hint").is_none(),
        "chi_hint dropped from page model"
    );
}

#[test]
fn goals_fragment_contains_numbers_and_ids() {
    let st = fixture_state();
    let html = templates().render("goals", &goals::model(&st)).unwrap();
    assert!(html.contains("<th>ID</th>"));
    assert!(html.contains("<th>Title</th>"));
    assert!(!html.contains("<th>Goal</th>"), "merged goal column split");
    assert!(html.contains(r#"<td><span class="text-mono">G-01</span></td>"#));
    assert!(html.contains(r#"<td class="cell-title">Ship the API</td>"#));
    assert!(html.contains("1 / 4"));
    assert!(html.contains("width: 25%;"));
    assert!(html.contains("width: 100%;"));
    assert!(html.contains("badge-warning"));
    assert!(html.contains(r#"<td class="cell-works">3</td>"#));
    assert!(html.contains(r#"<td class="cell-works">1</td>"#));
    assert!(html.contains("Track fitness progress across all goals."));
    assert!(!html.contains("cell-chi"), "chi column removed");
    assert!(!html.contains('\u{3c7}'), "greek chi removed");
    assert!(!html.contains('\u{b7}'));
    assert!(!html.contains('\u{2013}'));
    assert!(!html.contains('\u{2014}'));
}

#[test]
fn goals_fragment_boolean_wording_and_bar_markup() {
    let st = parse_fixture(
        r#"@grove 1
# AUTO-GENERATED. Do not edit. Use `grove` CLI.
# checksum: sha256:fixture
g G-01 status=partial fitness_kind=boolean t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Boolean on"
  fitness_current: true

g G-02 status=partial fitness_kind=boolean t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Boolean off"
"#,
    )
    .expect("fixture parses");
    let m = goals::model(&st);
    assert_eq!(m["goals"][0]["fitness_label"], "boolean: true");
    assert_eq!(m["goals"][0]["percent"], 100);
    assert_eq!(m["goals"][1]["fitness_label"], "boolean: false");
    assert_eq!(m["goals"][1]["percent"], 0);
    let html = templates().render("goals", &m).unwrap();
    assert!(html.contains("boolean: true"));
    assert!(html.contains("boolean: false"));
    assert!(
        html.contains(r#"<span class="fitness-bar"><span class="fitness-bar-fill" style="width: 100%;"></span></span>"#),
        "full bar uses segmented-bar style classes"
    );
    assert!(
        html.contains(r#"<span class="fitness-bar"><span class="fitness-bar-fill" style="width: 0%;"></span></span>"#),
        "empty bar uses segmented-bar style classes"
    );
    assert!(!html.contains("progress-indicator"), "old bar classes gone");
}

#[test]
fn goals_fragment_empty_state() {
    let st = parse_fixture(
        r#"@grove 1
# AUTO-GENERATED. Do not edit. Use `grove` CLI.
# checksum: sha256:fixture

a A-01 status=present t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Area"
"#,
    )
    .expect("fixture parses");
    let m = goals::model(&st);
    assert_eq!(m["empty"], true);
    let html = templates().render("goals", &m).unwrap();
    assert!(html.contains(r#"<div class="empty-state">"#));
    assert!(html.contains(r#"class="icon empty-state-icon""#));
    assert!(
        html.contains(r#"viewBox="0 0 72 75""#),
        "ghost icon svg inlined"
    );
    assert!(html.contains(r#"<p class="empty-state-title">No goals</p>"#));
    assert!(html.contains("The lock has no goal nodes yet."));
    assert!(
        !html.contains("alert-info"),
        "alert replaced by empty-state"
    );
    assert!(html.contains(r#"id="add-node-modal""#));
    assert!(!html.contains('\u{b7}'));
    assert!(!html.contains('\u{2013}'));
    assert!(!html.contains('\u{2014}'));
}

#[test]
fn goals_rail_badge_markup_and_refresh_wiring() {
    let html = std::fs::read_to_string(ui_dir().join("index.html")).unwrap();
    let goals_item = html
        .split(r#"<li class="side-rail-item" data-level="goals">"#)
        .nth(1)
        .and_then(|rest| rest.split("</li>").next())
        .expect("goals rail item present");
    assert!(goals_item.contains(
        r#"<span class="badge badge-count goals-badge" id="goals-badge" hidden></span>"#
    ));
    assert!(goals_item.contains("nav-icon-target"));
    assert!(goals_item.contains("tooltip-bubble"), "tooltip kept");

    let js = std::fs::read_to_string(ui_dir().join("js").join("main.js")).unwrap();
    assert_eq!(
        js.matches("grove_status_metrics").count(),
        1,
        "badge reuses the status metrics payload, no second invoke"
    );
    assert!(js.contains(r#"document.getElementById("goals-badge")"#));
}

const AREAS_LOCK: &str = r#"@grove 1
# AUTO-GENERATED. Do not edit. Use `grove` CLI.
# checksum: sha256:0000000000000000000000000000000000000000000000000000000000000000
a A-01 status=present t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Evals"
  surface: src/evals.jl

a A-02 status=present t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "API"

g G-01 status=unverified fitness_kind=count t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Goal one"
  area: A-01
  fitness_target: 4
  fitness_current: 1

g G-02 status=partial fitness_kind=boolean t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Goal two"
  area: A-02
  fitness_current: true

w W-01 type=feature status=proposed cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Shared work"
  goals: G-01, G-02

w W-02 type=bug status=done cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Done evals work"
  goals: G-01

q Q-01 status=open cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Open question"
q Q-02 status=answered cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Answered question"

b B-01 status=validated cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Validated bet"
d D-01 status=accepted t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Accepted decision"

y Y-01 status=active t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Active probe"
  surface: src/evals.jl

e Q-01 targets W-01 t_created=2026-07-27T00:00:00Z
e Q-02 targets W-01 t_created=2026-07-27T00:00:00Z
e B-01 targets W-01 t_created=2026-07-27T00:00:00Z
e W-01 implements D-01 t_created=2026-07-27T00:00:00Z
"#;

fn areas_temp_root() -> (std::sync::MutexGuard<'static, ()>, std::path::PathBuf) {
    let (guard, _home) = common::isolated_grove_home("areas");
    let dir = std::env::temp_dir().join(format!(
        "grove-desktop-areas-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(dir.join(".grove")).unwrap();
    std::fs::write(dir.join(".grove").join("state.lock"), AREAS_LOCK).unwrap();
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

fn count_for(area: &serde_json::Value, status: &str) -> u64 {
    area["counts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["status"] == status)
        .map(|r| r["count"].as_u64().unwrap())
        .unwrap_or(0)
}

#[test]
fn areas_model_counts_shared_node_in_both() {
    let (guard, dir) = areas_temp_root();
    let root = dir.to_string_lossy().into_owned();
    let st = grove_desktop_lib::views::load_state(&root).unwrap();
    let m = areas::model(&st);
    let rows = m["areas"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(m["empty"], false);

    let a1 = &rows[0];
    assert_eq!(a1["id"], "A-01");
    assert_eq!(a1["title"], "Evals");
    assert_eq!(a1["status"], "present");
    assert_eq!(a1["status_variant"], "neutral");
    let a1_goals: Vec<&str> = a1["goals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["id"].as_str().unwrap())
        .collect();
    assert_eq!(a1_goals, ["G-01"]);
    assert_eq!(a1["goals"][0]["title"], "Goal one");
    assert_eq!(a1["goals"][0]["fitness_label"], "1 / 4");
    for dropped in ["status", "status_variant", "has_bar", "percent"] {
        assert!(
            a1["goals"][0].get(dropped).is_none(),
            "goal still exposes {dropped}"
        );
    }
    assert_eq!(count_for(a1, "proposed"), 1);
    assert_eq!(count_for(a1, "done"), 1);
    assert_eq!(a1["c"]["b"], 1);
    assert_eq!(a1["c"]["q"], 1);
    assert_eq!(a1["c"]["d"], 1);
    assert_eq!(a1["c"]["y"], 1);
    assert_eq!(a1["c_total"], 4);
    assert_eq!(a1["v"]["q"], 1);
    assert_eq!(a1["v"]["b"], 0);
    assert_eq!(a1["v"]["w"], 1);
    assert_eq!(a1["v"]["surf"], 0);
    assert_eq!(a1["v_total"], 2);
    assert_eq!(a1["has_y"], true);
    assert_eq!(a1["has_surf"], false);
    assert_eq!(a1["surface"][0], "src/evals.jl");
    assert_eq!(a1["has_surface"], true);
    assert_eq!(a1["has_tags"], false);

    let a2 = &rows[1];
    assert_eq!(a2["id"], "A-02");
    let a2_goals: Vec<&str> = a2["goals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["id"].as_str().unwrap())
        .collect();
    assert_eq!(a2_goals, ["G-02"]);
    assert_eq!(a2["goals"][0]["title"], "Goal two");
    assert_eq!(a2["goals"][0]["fitness_label"], "boolean: true");
    for dropped in ["status", "status_variant", "has_bar", "percent"] {
        assert!(
            a2["goals"][0].get(dropped).is_none(),
            "goal still exposes {dropped}"
        );
    }
    assert_eq!(count_for(a2, "proposed"), 1);
    assert_eq!(count_for(a2, "done"), 0);
    assert_eq!(a2["c"]["b"], 1);
    assert_eq!(a2["c"]["q"], 1);
    assert_eq!(a2["c"]["d"], 1);
    assert_eq!(a2["c"]["y"], 0);
    assert_eq!(a2["c_total"], 3);
    assert_eq!(a2["v"]["q"], 1);
    assert_eq!(a2["v"]["w"], 1);
    assert_eq!(a2["v_total"], 2);
    assert_eq!(a2["has_y"], false);
    assert_eq!(a2["has_surface"], false);
    assert_eq!(a2["has_tags"], false);

    assert_eq!(a1["v"]["w"], a2["v"]["w"]);
    assert_eq!(a1["v"]["q"], a2["v"]["q"]);

    let html =
        grove_desktop_lib::views::render_view(&templates(), &root, "areas", &serde_json::json!({}))
            .unwrap();
    assert!(html.contains(r#"class="view view-areas""#));
    assert!(html.contains(r#"id="area-A-01""#));
    assert!(html.contains(r#"id="area-A-02""#));
    drop(guard);
}

#[test]
fn areas_fragment_renders_cards_health_and_links() {
    let st = parse_fixture(AREAS_LOCK).expect("areas fixture parses");
    let html = templates().render("areas", &areas::model(&st)).unwrap();
    assert!(html.contains(r#"class="view view-areas""#));
    assert!(html.contains(r#"id="area-A-01""#));
    assert!(html.contains(r#"id="area-A-02""#));
    assert!(html.contains("Evals"));
    assert!(html.contains("API"));
    assert!(
        html.contains(r#"<span class="badge badge-neutral capitalize" id="A-01">present</span>"#)
    );
    assert!(html.contains(r#"<span class="overview-row-title">Goal one</span>"#));
    assert!(html.contains(
        r#"<span class="text-muted overview-row-note word-spacing-tight">(1 / 4)</span>"#
    ));
    assert!(html.contains(
        r#"<span class="text-muted overview-row-note word-spacing-tight">(boolean: true)</span>"#
    ));
    assert!(!html.contains("fitness-bar"), "goal progress bars removed");
    assert!(
        !html.contains("area-goal-row"),
        "old goal row markup removed"
    );
    assert!(
        !html.contains(r#"<span class="badge badge-warning">unverified</span>"#),
        "goal status badges removed"
    );
    assert!(html.contains(r#"<span class="badge badge-neutral capitalize">proposed 1</span>"#));
    assert!(html.contains(r#"<span class="badge badge-success capitalize">done 1</span>"#));
    assert!(html.contains(
        r#"<span class="area-health-key">Content (C): <span class="area-health-total">4</span></span>"#
    ));
    assert!(html.contains(
        r#"<span class="area-health-key">Uncertainty (V): <span class="area-health-total">2</span></span>"#
    ));
    assert!(
        html.contains("Validated assumptions (1), answered questions (1), accepted decisions (1), active discoveries (1).</span>"),
        "A-01 content row includes conditional discoveries"
    );
    assert!(
        html.contains(
            "Validated assumptions (1), answered questions (1), accepted decisions (1).</span>"
        ),
        "A-02 content row omits discoveries when none active"
    );
    assert!(
        html.contains("Open questions (1), pending assumptions (0), work below DoR (1).</span>"),
        "uncertainty row omits surfaces when none uncovered"
    );
    assert!(!html.contains("uncovered surfaces"));
    assert!(html.contains(r#"<span class="area-health-total">4</span>"#));
    assert!(html.contains(r#"<span class="area-health-total">3</span>"#));
    assert!(html.contains(r#"<span class="area-health-total">2</span>"#));
    assert!(html.contains("src/evals.jl"));
    assert!(
        !html.contains("Relevance view, not a partition"),
        "verbose area note removed from the copy pass"
    );
    assert!(html.contains(r#"data-action="goto" data-level="goals""#));
    assert!(html.contains(r#"data-action="goto" data-level="themes""#));
    assert!(html.contains(r#"id="add-node-modal""#));
    assert!(!html.contains('\u{b7}'));
    assert!(!html.contains('\u{2013}'));
    assert!(!html.contains('\u{2014}'));
}

const AREAS_CHIP_LOCK: &str = r#"@grove 1
# AUTO-GENERATED. Do not edit. Use `grove` CLI.
# checksum: sha256:fixture
a A-01 status=present t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Deep scope"
  surface: packages/webview/src/modules/swap/services/bundle-chunk-builder.ts

g G-01 status=unverified fitness_kind=count t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Goal"
  area: A-01

w W-01 type=feature status=proposed cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Tagged work"
  goals: G-01
  tags: normalization
"#;

#[test]
fn areas_fragment_chips_carry_full_value_tooltip() {
    let st = parse_fixture(AREAS_CHIP_LOCK).expect("areas chip fixture parses");
    let html = templates().render("areas", &areas::model(&st)).unwrap();
    assert!(
        html.contains(
            r#"<span class="badge badge-neutral area-chip-mono" title="packages/webview/src/modules/swap/services/bundle-chunk-builder.ts">packages/webview/src/modules/swap/services/bundle-chunk-builder.ts</span>"#
        ),
        "surface chip exposes the full path via a title tooltip"
    );
    assert!(
        html.contains(
            r#"<span class="badge badge-neutral" title="normalization">normalization</span>"#
        ),
        "tag chip exposes the full value via a title tooltip"
    );
}

#[test]
fn areas_fragment_card_header_keeps_id_token_whole() {
    let st = parse_fixture(AREAS_LOCK).expect("areas fixture parses");
    let html = templates().render("areas", &areas::model(&st)).unwrap();
    assert!(
        html.contains(r#"<div class="card-title flex-between gap-8">"#),
        "card header carries an explicit gap between title and badge"
    );
    assert!(
        html.contains(r#"<span class="text-mono text-muted font-light text-nowrap">[A-01]</span>"#),
        "area id token marked nowrap so it never splits across lines"
    );
    let utilities = std::fs::read_to_string(ui_dir().join("css").join("utilities.css")).unwrap();
    assert!(utilities.contains(".text-nowrap"), "nowrap utility present");
    assert!(utilities.contains(".gap-8"), "8 px gap utility present");
}

#[test]
fn filter_tabs_partial_widens_count_badge_above_ninety_nine() {
    let html = templates()
        .render(
            "filter-tabs",
            &serde_json::json!({
                "tabs": [
                    {"status": "all", "label": "All", "count": 235, "active": true},
                    {"status": "t", "label": "Themes (T)", "count": 99, "active": false},
                ],
            }),
        )
        .unwrap();
    assert!(
        html.contains(r#"<span class="filter-tab-count filter-tab-count-wide">235</span>"#),
        "count above 99 switches to the wide pill style"
    );
    assert!(
        html.contains(r#"<span class="filter-tab-count">99</span>"#),
        "count of 99 keeps the circle style"
    );
}

#[test]
fn count_badge_wide_styles_and_goals_badge_wiring() {
    let ui = ui_dir();
    let filter_css =
        std::fs::read_to_string(ui.join("css").join("components").join("filter-tabs.css")).unwrap();
    assert!(
        filter_css.contains(".filter-tab-count-wide"),
        "wide filter tab count style present"
    );
    let badge_css =
        std::fs::read_to_string(ui.join("css").join("components").join("badge.css")).unwrap();
    assert!(
        badge_css.contains(".badge-count-wide"),
        "wide side-rail count style present"
    );
    let main_js = std::fs::read_to_string(ui.join("js").join("main.js")).unwrap();
    assert!(
        main_js.contains(r#"badge.classList.toggle("badge-count-wide", n > 99)"#),
        "goals badge toggles the wide style above 99"
    );
}

#[test]
fn areas_fragment_empty_state() {
    let st = parse_fixture(
        r#"@grove 1
# AUTO-GENERATED. Do not edit. Use `grove` CLI.
# checksum: sha256:fixture

g G-01 status=unverified t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Goal one"
  area: A-01
"#,
    )
    .expect("fixture parses");
    let m = areas::model(&st);
    assert_eq!(m["empty"], true);
    let html = templates().render("areas", &m).unwrap();
    assert!(html.contains(r#"<div class="empty-state">"#));
    assert!(html.contains(r#"class="icon empty-state-icon""#));
    assert!(
        html.contains(r#"viewBox="0 0 72 75""#),
        "ghost icon svg inlined"
    );
    assert!(html.contains(r#"<p class="empty-state-title">No areas</p>"#));
    assert!(html.contains("The lock has no area nodes yet."));
    assert!(
        !html.contains("alert-info"),
        "alert replaced by empty-state"
    );
    assert!(html.contains(r#"id="add-node-modal""#));
}

#[test]
fn areas_fragment_card_sections_render_compact_empty_states() {
    let st = parse_fixture(
        r#"@grove 1
# AUTO-GENERATED. Do not edit. Use `grove` CLI.
# checksum: sha256:fixture

a A-01 status=present t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Area"
"#,
    )
    .expect("fixture parses");
    let m = areas::model(&st);
    assert_eq!(m["empty"], false);
    assert_eq!(m["areas"][0]["goals_empty"], true);
    assert_eq!(m["areas"][0]["work_empty"], true);
    let html = templates().render("areas", &m).unwrap();
    assert_eq!(
        html.matches(r#"<div class="empty-state empty-state-compact">"#)
            .count(),
        2,
        "goals and work sections each render a compact empty-state"
    );
    assert!(
        html.contains(r#"width="32" height="32""#),
        "compact ghost icon"
    );
    assert!(html.contains("No goals in this area."));
    assert!(html.contains("No work linked to this area&#x27;s goals."));
    assert!(!html.contains('\u{b7}'));
    assert!(!html.contains('\u{2013}'));
    assert!(!html.contains('\u{2014}'));
}

#[test]
fn themes_model_clusters_and_finds_critical_path() {
    let st = fixture_state();
    let m = themes::model(&st);
    let themes = m["themes"].as_array().unwrap();
    assert_eq!(themes.len(), 2);

    assert_eq!(themes[0]["id"], "T-01");
    assert_eq!(themes[0]["title"], "Scaling");
    let themed: Vec<&str> = themes[0]["works"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["id"].as_str().unwrap())
        .collect();
    assert_eq!(themed, ["W-01", "W-02"]);

    assert_eq!(themes[1]["unthemed"], true);
    let unthemed: Vec<&str> = themes[1]["works"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["id"].as_str().unwrap())
        .collect();
    assert_eq!(unthemed, ["W-03", "W-04"]);

    let chain: Vec<&str> = m["critical_path"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap())
        .collect();
    assert_eq!(chain, ["W-01", "W-02", "W-03"]);
    assert_eq!(m["critical_len"], 3);

    let questions: Vec<&str> = m["questions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap())
        .collect();
    assert_eq!(questions, ["Q-01"]);
    let assumptions: Vec<&str> = m["assumptions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap())
        .collect();
    assert_eq!(assumptions, ["B-01", "B-02"]);
    assert_eq!(m["questions_count"], 1);
    assert_eq!(m["assumptions_count"], 2);
    assert_eq!(m["cloud_empty"], false);
}

#[test]
fn themes_fragment_shows_cloud_and_excludes_closed() {
    let st = fixture_state();
    let m = themes::model(&st);
    let html = templates().render("themes", &m).unwrap();
    assert!(html.contains("Open questions and assumptions"));
    assert!(html.contains("Scaling"));
    assert!(html.contains("Unthemed"));
    assert!(html.contains("W-01"));
    assert!(html.contains("Q-01"));
    assert!(html.contains("B-02"));
    assert!(html.contains("complex"));
    assert!(!html.contains("Q-02"));
    assert!(!html.contains("B-03"));
    for item in m["questions"]
        .as_array()
        .unwrap()
        .iter()
        .chain(m["assumptions"].as_array().unwrap())
    {
        assert!(item.get("kind").is_none(), "kind badge field dropped");
        assert!(
            item.get("kind_variant").is_none(),
            "kind badge field dropped"
        );
    }
    assert!(!html.contains(">B</span>"), "kind badge removed");
    assert!(
        !html.contains("cloud-item"),
        "cloud rows use compact-row classes"
    );
    assert!(html.contains(r#"<li class="overview-row">"#));
    assert!(html.contains(r#"<span class="overview-row-title">Open question</span>"#));
    assert!(
        html.contains("overview-row-note"),
        "cynefin badge pinned to row end"
    );
    for label in ["Questions", "Assumptions"] {
        assert!(
            html.contains(&format!(
                r#"<span class="area-section-label">{label}</span>"#
            )),
            "section head {label}"
        );
    }
    let q_pos = html
        .find(r#"<span class="area-section-label">Questions</span>"#)
        .unwrap();
    let a_pos = html
        .find(r#"<span class="area-section-label">Assumptions</span>"#)
        .unwrap();
    assert!(q_pos < a_pos, "questions section precedes assumptions");
    let q_id_pos = html
        .find(r#"<span class="overview-row-id text-mono">Q-01</span>"#)
        .unwrap();
    let b_id_pos = html
        .find(r#"<span class="overview-row-id text-mono">B-01</span>"#)
        .unwrap();
    assert!(
        q_pos < q_id_pos && q_id_pos < a_pos,
        "Q-01 inside the questions section"
    );
    assert!(a_pos < b_id_pos, "B-01 inside the assumptions section");

    let table_count = html
        .matches(r#"<table class="theme-works-table interactive">"#)
        .count();
    assert_eq!(
        table_count, 2,
        "one works table per theme card incl. Unthemed"
    );
    assert_eq!(
        html.matches(r#"<div class="table-scroll">"#).count(),
        2,
        "each works table renders inside a scroll container"
    );
    assert!(
        !html.contains(r#"<ul class="theme-works">"#),
        "ul/li work list replaced"
    );
    let css =
        std::fs::read_to_string(ui_dir().join("css").join("views").join("themes.css")).unwrap();
    assert!(
        css.contains(".theme-card .table-scroll") && css.contains("max-height: 360px"),
        "theme card list height capped with scroll"
    );
    assert!(
        css.contains(".theme-works-table thead th") && css.contains("position: static"),
        "in-card thead is not sticky"
    );
    let overview_css =
        std::fs::read_to_string(ui_dir().join("css").join("views").join("overview.css")).unwrap();
    assert!(
        overview_css.contains("#overview-goals .overview-rows")
            && overview_css.contains("#overview-discovery .overview-rows"),
        "overview list scroll caps present"
    );
    for col in [
        r#"<th class="col-id">ID</th>"#,
        "<th>Title</th>",
        r#"<th class="col-status">Status</th>"#,
    ] {
        assert_eq!(html.matches(col).count(), 2, "column {col} in both tables");
    }
    for id in ["W-01", "W-02", "W-03", "W-04"] {
        assert!(
            html.contains(&format!(r#"<tr data-id="{id}">"#)),
            "row carries data-id {id}"
        );
    }
    assert!(html.contains(r#"<td class="cell-title">Themed alpha</td>"#));
    assert!(
        html.contains(r#"<div class="theme-counts">"#),
        "counts chips stay in the card header"
    );
    let counts_pos = html.find(r#"<div class="theme-counts">"#).unwrap();
    let table_pos = html
        .find(r#"<table class="theme-works-table interactive">"#)
        .unwrap();
    assert!(
        counts_pos < table_pos,
        "counts render above the works table"
    );
    assert!(!html.contains('\u{b7}'));
    assert!(!html.contains('\u{2013}'));
    assert!(!html.contains('\u{2014}'));
}

#[test]
fn themes_fragment_empty_cloud_renders_ghost_empty_state() {
    let st = parse_fixture(
        r#"@grove 1
# AUTO-GENERATED. Do not edit. Use `grove` CLI.
# checksum: sha256:fixture
t T-01 status=open t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Scaling"
"#,
    )
    .expect("fixture parses");
    let m = themes::model(&st);
    assert_eq!(m["cloud_empty"], true);
    let html = templates().render("themes", &m).unwrap();
    assert!(html.contains(r#"<div class="empty-state empty-state-compact">"#));
    assert!(html.contains(r#"class="icon empty-state-icon""#));
    assert!(
        html.contains(r#"viewBox="0 0 72 75""#),
        "ghost icon svg inlined"
    );
    assert!(html.contains("No open questions or proposed/testing assumptions."));
    assert!(!html.contains('\u{b7}'));
    assert!(!html.contains('\u{2013}'));
    assert!(!html.contains('\u{2014}'));
}

#[test]
fn themes_fragment_compact_empty_states() {
    let st = parse_fixture(
        r#"@grove 1
# AUTO-GENERATED. Do not edit. Use `grove` CLI.
# checksum: sha256:fixture
t T-01 status=open t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Scaling"
"#,
    )
    .expect("fixture parses");
    let m = themes::model(&st);
    assert_eq!(m["critical_len"], 0);
    let html = templates().render("themes", &m).unwrap();
    assert_eq!(
        html.matches(r#"<div class="empty-state empty-state-compact">"#).count(),
        3,
        "critical path card, workless theme row, and question cloud each render a compact empty-state"
    );
    assert!(
        html.contains(r#"width="32" height="32""#),
        "compact ghost icon"
    );
    assert!(html.contains("No open blocks edges."));
    assert!(html.contains("No work items under this theme."));
    assert!(!html.contains('\u{b7}'));
    assert!(!html.contains('\u{2013}'));
    assert!(!html.contains('\u{2014}'));
}

#[test]
fn glossary_parser_reads_term_definition_source() {
    let terms = discovery::parse_glossary(GLOSSARY);
    assert_eq!(
        terms,
        vec![
            discovery::GlossaryTerm {
                term: "normalization".to_string(),
                definition: "Masking volatile values at capture time".to_string(),
                source: "D-01".to_string(),
            },
            discovery::GlossaryTerm {
                term: "causal inversion".to_string(),
                definition: "Dependency opposing information flow".to_string(),
                source: "W-02".to_string(),
            },
        ]
    );
}

#[test]
fn discovery_model_counts_c_per_term_and_unattributed() {
    let st = fixture_state();
    let m = discovery::model(&st, GLOSSARY);
    let terms = m["terms"].as_array().unwrap();
    assert_eq!(terms.len(), 2);

    assert_eq!(terms[0]["term"], "normalization");
    assert_eq!(terms[0]["c"], 2);
    assert_eq!(terms[0]["c_ids"], "Q-02, Y-01");

    assert_eq!(terms[1]["term"], "causal inversion");
    assert_eq!(terms[1]["c"], 0);

    assert_eq!(m["unattributed"], 1);
    assert_eq!(m["unattributed_ids"], "B-03");
    assert_eq!(m["c_total"], 3);

    let active = m["discoveries"].as_array().unwrap();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0]["id"], "Y-01");
    assert_eq!(active[0]["status_variant"], "success");
    assert_eq!(
        active[0]["invariant"],
        "Volatile values are masked at capture time"
    );
    assert_eq!(active[0]["surface"][0], "packages/core/src/lib.rs");
    assert_eq!(active[0]["has_surface"], true);

    let inactive = m["inactive_discoveries"].as_array().unwrap();
    assert_eq!(inactive.len(), 1);
    assert_eq!(inactive[0]["id"], "Y-02");
    assert_eq!(inactive[0]["status"], "stale");
    assert_eq!(inactive[0]["status_variant"], "danger");
}

#[test]
fn discovery_fragment_shows_terms_and_discovery_contours() {
    let st = fixture_state();
    let html = templates()
        .render("discovery", &discovery::model(&st, GLOSSARY))
        .unwrap();
    assert!(html.contains("normalization"));
    assert!(html.contains("causal inversion"));
    assert!(html.contains("Masking volatile values at capture time"));
    assert!(html.contains("Y-01"));
    assert!(html.contains("Active probe"));
    assert!(html.contains("Volatile values are masked at capture time"));
    assert!(html.contains("packages/core/src/lib.rs"));
    assert!(html.contains("badge-success"));
    assert!(html.contains("Y-02"));
    assert!(html.contains("badge-danger"));
    assert!(html.contains("C(term)"));
}

#[test]
fn discovery_fragment_empty_discoveries_render_empty_state() {
    let st = parse_fixture(
        r#"@grove 1
# AUTO-GENERATED. Do not edit. Use `grove` CLI.
# checksum: sha256:fixture

a A-01 status=present t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Area"
"#,
    )
    .expect("fixture parses");
    let m = discovery::model(&st, GLOSSARY);
    assert_eq!(m["discoveries_empty"], true);
    let html = templates().render("discovery", &m).unwrap();
    assert!(html.contains(r#"<div class="empty-state">"#));
    assert!(html.contains(r#"class="icon empty-state-icon""#));
    assert!(
        html.contains(r#"viewBox="0 0 72 75""#),
        "ghost icon svg inlined"
    );
    assert!(html.contains(r#"<p class="empty-state-title">No active discoveries</p>"#));
    assert!(html.contains("No discovery is active in the lock."));
    assert!(
        !html.contains("alert-info"),
        "alert replaced by empty-state"
    );
    assert!(!html.contains('\u{b7}'));
    assert!(!html.contains('\u{2013}'));
    assert!(!html.contains('\u{2014}'));
}
