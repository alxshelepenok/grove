use grove_core::parse_fixture;
use grove_desktop_lib::templates::{ui_dir, Templates};
use grove_desktop_lib::views::{project, work};

mod common;

fn templates() -> Templates {
    Templates::load(&ui_dir()).expect("templates load")
}

const WORK_LOCK: &str = r#"@grove 1
# AUTO-GENERATED. Do not edit. Use `grove` CLI.
# checksum: sha256:0000000000000000000000000000000000000000000000000000000000000000
a A-01 status=present t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Area"

g G-01 status=unverified fitness_kind=count t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Goal one"
  area: A-01
  fitness_target: 2
  fitness_current: 1

g G-02 status=partial fitness_kind=boolean t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Goal two"
  area: A-01
  fitness_current: true

w W-01 status=ready cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Untyped ready work"
  goals: G-01
  fitness: G-01=+1
  ac:
    | first acceptance
  evidence_strategy:
    | run the tests

w W-02 type=feature status=proposed cynefin=complex t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Feature proposed"
  goals: G-01, G-02

w W-03 type=bug status=progress cynefin=complicated t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Bug in progress"
  goals: G-02

w W-04 type=refactor status=done cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Refactor done"
  goals: G-01

w W-05 type=spike status=rejected cynefin=chaotic t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Spike rejected"
  goals: G-01

e W-01 blocks W-03 t_created=2026-07-27T00:00:00Z

:archive
w W-09 type=feature status=done cynefin=clear t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Archived work"
  goals: G-01
"#;

fn work_temp_root() -> (std::sync::MutexGuard<'static, ()>, std::path::PathBuf) {
    let (guard, _home) = common::isolated_grove_home("work");
    let dir = std::env::temp_dir().join(format!(
        "grove-desktop-work-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(dir.join(".grove")).unwrap();
    std::fs::write(dir.join(".grove").join("state.lock"), WORK_LOCK).unwrap();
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

fn work_ids(m: &serde_json::Value) -> Vec<&str> {
    m["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap())
        .collect()
}

fn work_filter<'a>(m: &'a serde_json::Value, status: &str) -> &'a serde_json::Value {
    m["filters"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["status"] == status)
        .unwrap_or_else(|| panic!("filter tab {status}"))
}

#[test]
fn work_model_mirrors_render_work_semantics() {
    let (guard, dir) = work_temp_root();
    let root = dir.to_string_lossy().into_owned();
    let st = grove_desktop_lib::views::load_state(&root).unwrap();
    let m = work::model(&st, "all", false);
    assert_eq!(work_ids(&m), ["W-01", "W-02", "W-03", "W-04", "W-05"]);
    assert_eq!(m["total"], 5);
    assert_eq!(m["shown"], 5);
    assert_eq!(m["empty"], false);
    assert_eq!(m["filter"], "all");
    assert_eq!(m["include_archived"], false);

    let rows = m["rows"].as_array().unwrap();
    let w1 = &rows[0];
    assert_eq!(w1["wtype"], "nothing");
    assert_eq!(w1["title"], "Untyped ready work");
    assert_eq!(w1["goals"], "G-01");
    assert_eq!(w1["cynefin"], "clear");
    assert_eq!(w1["dor"], "\u{22a4}");
    assert_eq!(w1["status"], "ready");
    assert_eq!(w1["status_variant"], "info");
    assert_eq!(w1["critical"], "\u{2605}");
    assert_eq!(w1["archived"], false);

    let w2 = &rows[1];
    assert_eq!(w2["wtype"], "feature");
    assert_eq!(w2["goals"], "G-01, G-02");
    assert_eq!(w2["dor"], "\u{22a5}");
    assert_eq!(w2["status_variant"], "neutral");
    assert_eq!(w2["critical"], "");

    let w3 = &rows[2];
    assert_eq!(w3["status_variant"], "accent");
    assert_eq!(w3["critical"], "\u{2605}");
    assert_eq!(w3["dor"], "\u{22a5}");

    assert_eq!(rows[3]["status_variant"], "success");
    assert_eq!(rows[3]["critical"], "");
    assert_eq!(rows[4]["status_variant"], "danger");
    assert_eq!(rows[4]["cynefin"], "chaotic");

    let filters = m["filters"].as_array().unwrap();
    assert_eq!(filters.len(), 6);
    assert_eq!(work_filter(&m, "all")["count"], 5);
    assert_eq!(work_filter(&m, "all")["active"], true);
    assert_eq!(work_filter(&m, "all")["variant"], "neutral");
    assert_eq!(work_filter(&m, "proposed")["count"], 1);
    assert_eq!(work_filter(&m, "proposed")["active"], false);
    assert_eq!(work_filter(&m, "proposed")["variant"], "neutral");
    assert_eq!(work_filter(&m, "ready")["count"], 1);
    assert_eq!(work_filter(&m, "ready")["variant"], "info");
    assert_eq!(work_filter(&m, "progress")["count"], 1);
    assert_eq!(work_filter(&m, "progress")["variant"], "accent");
    assert_eq!(work_filter(&m, "done")["count"], 1);
    assert_eq!(work_filter(&m, "done")["variant"], "success");
    assert_eq!(work_filter(&m, "rejected")["count"], 1);
    assert_eq!(work_filter(&m, "rejected")["variant"], "danger");

    let html =
        grove_desktop_lib::views::render_view(&templates(), &root, "work", &serde_json::json!({}))
            .unwrap();
    assert!(html.contains(r#"class="view view-work""#));
    assert!(html.contains(r#"<tr data-id="W-01">"#));

    let html = grove_desktop_lib::views::render_view(
        &templates(),
        &root,
        "work",
        &serde_json::json!({ "status": "progress" }),
    )
    .unwrap();
    assert!(html.contains(r#"<tr data-id="W-03">"#));
    assert!(!html.contains(r#"<tr data-id="W-01">"#));
    assert!(html.contains("Track work items from proposal to completion."));
    drop(guard);
}

#[test]
fn work_model_filters_status_and_archived_toggle() {
    let st = parse_fixture(WORK_LOCK).expect("work fixture parses");

    let m = work::model(&st, "progress", false);
    assert_eq!(work_ids(&m), ["W-03"]);
    assert_eq!(m["shown"], 1);
    assert_eq!(m["total"], 5);
    assert_eq!(m["filter"], "progress");
    assert_eq!(work_filter(&m, "progress")["active"], true);
    assert_eq!(work_filter(&m, "all")["active"], false);
    for f in m["filters"].as_array().unwrap() {
        assert!(f.get("label").is_none(), "work tabs keep bare status text");
    }

    let m = work::model(&st, "bogus", false);
    assert_eq!(m["filter"], "all");
    assert_eq!(work_ids(&m).len(), 5);

    let m = work::model(&st, "all", true);
    assert_eq!(
        work_ids(&m),
        ["W-01", "W-02", "W-03", "W-04", "W-05", "W-09"]
    );
    assert_eq!(m["include_archived"], true);
    let rows = m["rows"].as_array().unwrap();
    let w9 = &rows[5];
    assert_eq!(w9["archived"], true);
    assert_eq!(w9["status"], "done");
    assert_eq!(w9["title"], "Archived work");

    let m = work::model(&st, "done", true);
    assert_eq!(work_ids(&m), ["W-04", "W-09"]);

    let m = work::model(&st, "done", false);
    assert_eq!(work_ids(&m), ["W-04"]);

    let m = work::model(&st, "rejected", false);
    assert_eq!(work_ids(&m), ["W-05"]);
}

#[test]
fn work_fragment_renders_table_filter_tabs_and_rows() {
    let st = parse_fixture(WORK_LOCK).expect("work fixture parses");
    let html = templates()
        .render("work", &work::model(&st, "all", false))
        .unwrap();
    assert!(html.contains(r#"class="view view-work""#));
    for h in [
        "ID", "Type", "Title", "Goals", "Cynefin", "DoR", "Status", "Critical",
    ] {
        assert!(html.contains(&format!(">{h}</th>")), "header {h}");
    }
    for s in ["all", "proposed", "ready", "progress", "done", "rejected"] {
        assert!(
            html.contains(&format!(r#"data-action="filter" data-status="{s}""#)),
            "tab {s}"
        );
    }
    assert_eq!(html.matches(r#"role="tab""#).count(), 6);
    assert!(html.contains(
        r#"data-action="filter" data-status="all" aria-selected="true">all<span class="filter-tab-count">5</span>"#
    ));
    for s in ["proposed", "ready", "progress", "done", "rejected"] {
        assert!(
            html.contains(&format!(
                r#"data-status="{s}" aria-selected="false">{s}<span class="filter-tab-count">1</span>"#
            )),
            "tab {s} count"
        );
    }
    let i_header = html.find(r#"class="page-header""#).unwrap();
    let i_bar = html.find(r#"class="filter-bar""#).unwrap();
    let i_table = html.find(r#"class="work-table"#).unwrap();
    assert!(
        i_header < i_bar && i_bar < i_table,
        "filter row sits under the header above the table"
    );
    let bar_end = html[i_bar..].find("</div>").map(|e| i_bar + e).unwrap();
    let bar = &html[i_bar..bar_end];
    assert!(bar.contains(r#"role="tablist""#));
    assert!(bar.contains(r#"aria-label="Work status""#));
    assert!(bar.contains(r#"id="work-archived""#));
    assert!(bar.contains("Include archived"));
    assert!(!html.contains("page-actions"));
    assert!(!html.contains("work-toolbar"));
    assert!(!html.contains("work-filters"));
    assert!(!html.contains("work-chip"));
    assert!(html.contains(r#"<tr data-id="W-01">"#));
    assert!(html.contains(r#"<tr data-id="W-04">"#));
    assert!(html.contains(r#"<td><span class="text-mono">W-01</span></td>"#));
    assert!(!html.contains(r#"data-action="goto""#));
    assert!(
        !html.contains("5 of 5 shown"),
        "shown counters removed from the static description"
    );
    assert!(html.contains("nothing"));
    assert!(html.contains("\u{22a4}"));
    assert!(html.contains("\u{22a5}"));
    assert!(html.contains("\u{2605}"));
    assert!(html.contains(r#"<span class="badge badge-info capitalize" id="W-01">ready</span>"#));
    assert!(
        html.contains(r#"<span class="badge badge-neutral capitalize" id="W-02">proposed</span>"#)
    );
    assert!(
        html.contains(r#"<span class="badge badge-accent capitalize" id="W-03">progress</span>"#)
    );
    assert!(html.contains(r#"<span class="badge badge-success capitalize" id="W-04">done</span>"#));
    assert!(
        html.contains(r#"<span class="badge badge-danger capitalize" id="W-05">rejected</span>"#)
    );
    assert!(!html.contains("W-09"));
    assert!(!html.contains("Archived work"));
    assert!(html.contains(r#"id="add-node-modal""#));
    assert!(!html.contains('\u{b7}'));
    assert!(!html.contains('\u{2013}'));
    assert!(!html.contains('\u{2014}'));
}

#[test]
fn work_fragment_empty_state() {
    let st = parse_fixture(
        r#"@grove 1
# AUTO-GENERATED. Do not edit. Use `grove` CLI.
# checksum: sha256:fixture

g G-01 status=unverified t_created=2026-07-27T00:00:00Z t_updated=2026-07-27T00:00:00Z "Goal one"
  area: A-01
"#,
    )
    .expect("fixture parses");
    let m = work::model(&st, "all", false);
    assert_eq!(m["empty"], true);
    assert_eq!(m["total"], 0);
    let html = templates().render("work", &m).unwrap();
    assert!(html.contains(r#"<div class="empty-state">"#));
    assert!(html.contains(r#"class="icon empty-state-icon""#));
    assert!(
        html.contains(r#"viewBox="0 0 72 75""#),
        "ghost icon svg inlined"
    );
    assert!(html.contains(r#"<p class="empty-state-title">No work items</p>"#));
    assert!(html.contains("No work items match this filter."));
    assert!(
        !html.contains("alert-info"),
        "alert replaced by empty-state"
    );
    assert!(html.contains(r#"role="tablist""#));
    assert!(html.contains(
        r#"data-action="filter" data-status="all" aria-selected="true">all<span class="filter-tab-count">0</span>"#
    ));
    assert!(html.contains(r#"id="work-archived""#));
    assert!(html.contains(r#"id="add-node-modal""#));
    assert!(!html.contains('\u{b7}'));
    assert!(!html.contains('\u{2013}'));
    assert!(!html.contains('\u{2014}'));
}

#[test]
fn project_fragment_renders_no_project_state() {
    let html = project::render(&templates()).unwrap();
    assert!(html.contains(r#"class="view view-project""#));
    assert!(html.contains(r#"<div class="empty-state">"#));
    assert!(html.contains(r#"class="icon empty-state-icon""#));
    assert!(
        html.contains(r#"viewBox="0 0 72 75""#),
        "ghost icon svg inlined"
    );
    assert!(html.contains(r#"<p class="empty-state-title">No project selected</p>"#));
    assert!(html.contains("Open an existing project or create a new one"));
    assert_eq!(
        html.matches(r#"data-action="project-picker""#).count(),
        2,
        "open and create buttons"
    );
    assert!(html.contains(r#"data-action="project-picker" data-mode="open""#));
    assert!(html.contains(r#"data-action="project-picker" data-mode="create""#));
    assert!(html.contains(">Open project</button>"));
    assert!(html.contains(">Create project</button>"));
    assert!(!html.contains('\u{b7}'));
    assert!(!html.contains('\u{2013}'));
    assert!(!html.contains('\u{2014}'));
}

#[test]
fn project_rail_button_and_gating_wiring() {
    let html = std::fs::read_to_string(ui_dir().join("index.html")).unwrap();
    assert_eq!(
        html.matches(r#"<li class="side-rail-item" data-level="#)
            .count(),
        9,
        "nine route items"
    );
    let item = html
        .split(r#"<li class="side-rail-item side-rail-action side-rail-project">"#)
        .nth(1)
        .and_then(|rest| rest.split("</li>").next())
        .expect("project rail item present");
    assert!(item.contains(r#"id="project-open""#));
    assert!(item.contains(r#"aria-label="Project""#));
    assert!(item.contains(r#"data-action="project-picker""#));
    assert!(
        item.contains(r#"id="project-avatar""#),
        "W-50 avatar swap container"
    );
    assert!(item.contains("nav-icon-tree"));

    let js = std::fs::read_to_string(ui_dir().join("js").join("main.js")).unwrap();
    assert!(
        js.contains("grove:project-picker"),
        "picker hook dispatched"
    );
    assert!(
        js.contains("grove:project-changed"),
        "lifecycle hook observed"
    );
    assert!(js.contains("refreshProjectState"));
    assert!(js.contains("aria-disabled"));
    assert!(
        js.contains("side-rail-item.disabled"),
        "clicks blocked centrally"
    );

    let tree = std::fs::read_to_string(ui_dir().join("icons").join("tree.svg")).unwrap();
    assert!(tree.contains(r#"viewBox="0 0 19 25""#));
    assert!(tree.contains(r#"fill="currentColor""#));
    assert!(
        !tree.contains(r#"fill="black""#),
        "normalized to currentColor"
    );
    let manifest = std::fs::read_to_string(
        ui_dir()
            .join("..")
            .join("tools")
            .join("icons.manifest.json"),
    )
    .unwrap();
    assert!(manifest.contains("\"tree\""), "tree in the icon manifest");
}

#[test]
fn command_menu_component_wiring() {
    let html = std::fs::read_to_string(ui_dir().join("index.html")).unwrap();
    assert!(html.contains(r#"href="/css/components/command-menu.css""#));
    assert!(html.contains(r#"href="/css/components/search-input.css""#));

    let css = std::fs::read_to_string(
        ui_dir()
            .join("css")
            .join("components")
            .join("command-menu.css"),
    )
    .unwrap();
    for token in [
        ".command-menu-panel",
        ".command-menu-input",
        ".command-menu-browse",
        ".command-menu-section-title",
        ".command-menu-item",
        ".command-menu-item.active",
        ".command-menu-item-hint",
        ".command-menu-item-avatar",
        ".command-menu-empty",
        "--wv-color-accent-bg",
        "--wv-color-text-tertiary",
        "width: 460px",
        "width: 32px",
    ] {
        assert!(css.contains(token), "command-menu.css: {token}");
    }
    assert!(
        !css.contains("--wv-font-size-xxs"),
        "no xxs anywhere in the menu"
    );
    assert!(
        !css.contains(".command-menu-icon-clock"),
        "clock header icon dropped"
    );
    for slug in ["search", "folder-open", "add", "cancel", "tree"] {
        assert!(
            css.contains(&format!(".command-menu-icon-{slug}"))
                && css.contains(&format!(r#"url("/icons/{slug}.svg")"#)),
            "icon class + mask for {slug}"
        );
        assert!(
            ui_dir().join("icons").join(format!("{slug}.svg")).exists(),
            "{slug}.svg present"
        );
    }
    let cancel = std::fs::read_to_string(ui_dir().join("icons").join("cancel.svg")).unwrap();
    assert!(cancel.contains(r#"fill="currentColor""#));
    let manifest = std::fs::read_to_string(
        ui_dir()
            .join("..")
            .join("tools")
            .join("icons.manifest.json"),
    )
    .unwrap();
    assert!(
        manifest.contains("\"cancel\""),
        "cancel in the icon manifest"
    );

    let search_css = std::fs::read_to_string(
        ui_dir()
            .join("css")
            .join("components")
            .join("search-input.css"),
    )
    .unwrap();
    for token in [
        ".search-input",
        ".search-input-icon",
        "position: absolute",
        "padding-left",
    ] {
        assert!(search_css.contains(token), "search-input.css: {token}");
    }

    let js =
        std::fs::read_to_string(ui_dir().join("js").join("utils").join("command-menu.js")).unwrap();
    for token in [
        "openCommandMenu",
        "searchInput",
        "search-input",
        "setSections",
        "showForm",
        "showError",
        "close",
        "ArrowDown",
        "ArrowUp",
        "Enter",
        "Escape",
        "listbox",
        "aria-selected",
    ] {
        assert!(js.contains(token), "command-menu.js: {token}");
    }
    for banned in ["project", "grove_", "Project"] {
        assert!(!js.contains(banned), "component stays pure: {banned}");
    }
}

#[test]
fn project_picker_wiring() {
    let picker = std::fs::read_to_string(
        ui_dir()
            .join("js")
            .join("integration")
            .join("project-picker.js"),
    )
    .unwrap();
    for token in [
        "openProjectPicker",
        "openCommandMenu",
        "grove_projects_list",
        "grove_project_open",
        "grove_project_create",
        "grove_project_close",
        "grove_pick_directory",
        "grove:project-changed",
        "Open project...",
        "Create project...",
        "Close current project",
        "Recent projects",
        "current",
        "folder-open",
        "browse: pickDirectory",
        "if (currentPath)",
        ".grove/state.lock",
    ] {
        assert!(picker.contains(token), "project-picker.js: {token}");
    }
    assert!(
        !picker.contains(r#"icon: "clock""#),
        "recents header carries no icon"
    );

    let main = std::fs::read_to_string(ui_dir().join("js").join("main.js")).unwrap();
    assert!(
        main.contains("project-picker.js"),
        "main.js imports the picker"
    );
    assert!(main.contains("openProjectPicker"));
    assert!(
        !main.contains("project picker requested"),
        "stub listener replaced"
    );

    let icon = std::fs::read_to_string(ui_dir().join("icons").join("folder-open.svg")).unwrap();
    assert!(icon.contains(r#"viewBox="0 0 24 24""#));
    assert!(icon.contains(r#"fill="currentColor""#));
    assert!(
        !icon.contains(r#"fill="black""#),
        "normalized to currentColor"
    );
    let manifest = std::fs::read_to_string(
        ui_dir()
            .join("..")
            .join("tools")
            .join("icons.manifest.json"),
    )
    .unwrap();
    assert!(
        manifest.contains("\"folder-open\""),
        "folder-open in the icon manifest"
    );
}

#[test]
fn directory_picker_wiring() {
    let cargo =
        std::fs::read_to_string(ui_dir().join("..").join("src-tauri").join("Cargo.toml")).unwrap();
    assert!(
        cargo.contains("tauri-plugin-dialog"),
        "dialog plugin dependency declared"
    );

    let lib = std::fs::read_to_string(
        ui_dir()
            .join("..")
            .join("src-tauri")
            .join("src")
            .join("lib.rs"),
    )
    .unwrap();
    assert!(
        lib.contains("tauri_plugin_dialog::init()"),
        "plugin registered on the builder"
    );
    assert!(
        lib.contains("commands::grove_pick_directory"),
        "command in the invoke handler"
    );

    let cmds = std::fs::read_to_string(
        ui_dir()
            .join("..")
            .join("src-tauri")
            .join("src")
            .join("commands")
            .join("mod.rs"),
    )
    .unwrap();
    for token in [
        "grove_pick_directory",
        "DialogExt",
        "pick_folder",
        "spawn_blocking",
        "Option<String>",
    ] {
        assert!(cmds.contains(token), "commands/mod.rs: {token}");
    }
    assert!(
        !cmds.contains("blocking_pick_folder"),
        "directory picker must not block the main thread"
    );

    let picker = std::fs::read_to_string(
        ui_dir()
            .join("js")
            .join("integration")
            .join("project-picker.js"),
    )
    .unwrap();
    assert!(
        picker.contains(r#"tauriBridge.invoke("grove_pick_directory")"#),
        "picker invokes the command"
    );

    let menu =
        std::fs::read_to_string(ui_dir().join("js").join("utils").join("command-menu.js")).unwrap();
    for token in ["browseBtn", "command-menu-browse", "form.browse"] {
        assert!(menu.contains(token), "command-menu.js: {token}");
    }
    assert!(
        !menu.contains("grove_pick_directory"),
        "component stays host-agnostic"
    );
}

#[test]
fn tree_avatar_module_and_wiring() {
    assert!(
        !ui_dir().join("js").join("utils").join("avatar.js").exists(),
        "js generator removed in favor of the rust command"
    );

    let src_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let avatar = std::fs::read_to_string(src_dir.join("avatar.rs")).unwrap();
    for token in [
        "hash_code",
        "get_digit",
        "get_unit",
        "pick_tone",
        "hsl_yiq",
        "tree_avatar_svg",
        "DEEP_TONES",
        "LIGHT_TONES",
        "FAMILY_HUES",
        "viewBox",
        "stroke-width",
        "stroke-linecap",
        "<path",
        "hsl(",
    ] {
        assert!(avatar.contains(token), "avatar.rs: {token}");
    }
    assert!(
        !avatar.contains("export const"),
        "no js API left in the rust module"
    );
    for banned in ['\u{b7}', '\u{2013}', '\u{2014}'] {
        assert!(!avatar.contains(banned), "avatar.rs ascii: {banned}");
    }

    let lib = std::fs::read_to_string(src_dir.join("lib.rs")).unwrap();
    assert!(lib.contains("pub mod avatar;"), "avatar module declared");
    assert!(
        lib.contains("commands::grove_project_avatar"),
        "command registered in the invoke handler"
    );

    let commands = std::fs::read_to_string(src_dir.join("commands").join("mod.rs")).unwrap();
    assert!(
        commands.contains("pub fn grove_project_avatar(name: String) -> String"),
        "command signature takes the project name only"
    );
    assert!(
        commands.contains("crate::avatar::tree_avatar_svg(&name)"),
        "command delegates to the generator"
    );

    let html = std::fs::read_to_string(ui_dir().join("index.html")).unwrap();
    assert!(
        html.contains(
            r#"<span class="project-avatar" id="project-avatar"><span class="nav-icon nav-icon-tree"></span></span>"#
        ),
        "rootless default tile unchanged"
    );

    let main = std::fs::read_to_string(ui_dir().join("js").join("main.js")).unwrap();
    assert!(
        !main.contains("utils/avatar.js"),
        "main.js drops the js generator"
    );
    assert!(!main.contains("treeAvatarSvg"), "main.js drops the js api");
    assert!(main.contains("renderProjectAvatar"));
    assert!(main.contains(r#"document.getElementById("project-avatar")"#));
    assert!(
        main.contains(r#"tauriBridge.invoke("grove_project_avatar", { name })"#),
        "rail avatar invokes the rust command"
    );
    assert!(
        main.contains("avatarToken"),
        "stale renders dropped by token"
    );
    assert!(
        main.contains("nav-icon nav-icon-tree"),
        "rootless restores the tree tile"
    );

    let picker = std::fs::read_to_string(
        ui_dir()
            .join("js")
            .join("integration")
            .join("project-picker.js"),
    )
    .unwrap();
    assert!(
        !picker.contains("utils/avatar.js"),
        "picker drops the js generator"
    );
    assert!(!picker.contains("treeAvatarSvg"), "picker drops the js api");
    assert!(
        picker.contains(r#"tauriBridge.invoke("grove_project_avatar", { name })"#),
        "recents invoke the rust command per row"
    );
    assert!(
        picker.contains("avatar: await projectAvatar(String(r.name ?? \"\"))"),
        "recents seeded by entry name when sections are built"
    );
    assert!(
        picker.contains(r#"badge: r.path === currentPath ? "current" : undefined"#),
        "current badge flow unchanged"
    );

    let rail_css = std::fs::read_to_string(
        ui_dir()
            .join("css")
            .join("components")
            .join("side-rail.css"),
    )
    .unwrap();
    assert!(
        rail_css.contains(".project-avatar svg"),
        "rail svg pinned by css"
    );
    assert!(rail_css.contains("width: 28px"), "rail avatar at 28px");

    let menu_css = std::fs::read_to_string(
        ui_dir()
            .join("css")
            .join("components")
            .join("command-menu.css"),
    )
    .unwrap();
    assert!(
        menu_css.contains(".command-menu-item-avatar svg"),
        "recents svg pinned by css"
    );
    assert!(
        menu_css.contains(".command-menu-item-avatar svg {\n  width: 32px;\n  height: 32px;"),
        "recents svg full-bleed at 32px"
    );
    assert!(
        menu_css.contains(".command-menu-item-avatar:has(svg)"),
        "avatar tiles drop the inset frame"
    );

    let menu =
        std::fs::read_to_string(ui_dir().join("js").join("utils").join("command-menu.js")).unwrap();
    assert!(
        menu.contains("tile.dataset.avatar"),
        "avatar tiles keep the marker"
    );
    assert!(
        menu.contains(r#"typeof item.avatar === "string""#),
        "string avatars swap the tile content"
    );
}

#[test]
fn dev_debug_tooling_wiring() {
    let main = std::fs::read_to_string(ui_dir().join("js").join("main.js")).unwrap();
    assert_eq!(
        main.matches(r#"document.addEventListener("keydown""#)
            .count(),
        1,
        "Ctrl+Shift+P listener registered once"
    );
    for token in [
        "initCommandPalette",
        "ctrlKey",
        "shiftKey",
        r#"e.key === "P""#,
        "preventDefault",
        "modal-overlay.active",
        r#"openProjectPicker("default", { navigate: loadView })"#,
        "./views/debug.js",
        "isDevEnv() && DEV_ROUTES.has(level)",
    ] {
        assert!(main.contains(token), "main.js: {token}");
    }
    assert!(
        !main.contains("openDevPalette") && !main.contains("devMenu"),
        "standalone dev palette removed"
    );

    let picker = std::fs::read_to_string(
        ui_dir()
            .join("js")
            .join("integration")
            .join("project-picker.js"),
    )
    .unwrap();
    for token in [
        r#"window.workspace?.appEnv === "development""#,
        "Development actions",
        "Debug view",
        "debug-view",
        "opts.navigate",
    ] {
        assert!(picker.contains(token), "project-picker.js: {token}");
    }
    let actions_pos = picker
        .find(r#"{ title: "Actions", items: actions }"#)
        .unwrap();
    let dev_pos = picker.find(r#""Development actions""#).unwrap();
    let recents_pos = picker.find(r#""Recent projects""#).unwrap();
    assert!(
        actions_pos < dev_pos && dev_pos < recents_pos,
        "Development actions sits between Actions and Recent projects"
    );

    let routes = main
        .split("const ROUTES = new Set([")
        .nth(1)
        .and_then(|rest| rest.split("]);").next())
        .expect("ROUTES set present");
    assert!(!routes.contains("debug"), "debug stays out of ROUTES");
    let dev_routes = main
        .split("const DEV_ROUTES = new Set([")
        .nth(1)
        .and_then(|rest| rest.split("]);").next())
        .expect("DEV_ROUTES set present");
    assert!(
        dev_routes.contains(r#""debug""#),
        "debug gated dev-side only"
    );

    let debug =
        std::fs::read_to_string(ui_dir().join("js").join("views").join("debug.js")).unwrap();
    for token in [
        "renderDebug",
        "grove_project_current",
        "grove_projects_list",
        "grove_status_metrics",
        "grove_session_present",
        "escapeHtml",
        "view-debug",
        "<h1>Debug</h1>",
        "appEnv",
        "Registry recents",
        "present",
        "absent",
        "none",
        "Development-only diagnostics",
    ] {
        assert!(debug.contains(token), "debug.js: {token}");
    }
    assert!(
        !debug.contains("session:"),
        "diagnostics expose presence only, never the token"
    );
    for banned in ['\u{b7}', '\u{2013}', '\u{2014}'] {
        assert!(!debug.contains(banned), "debug.js ascii: {banned}");
        assert!(!main.contains(banned), "main.js ascii: {banned}");
    }

    let css = std::fs::read_to_string(
        ui_dir()
            .join("css")
            .join("components")
            .join("command-menu.css"),
    )
    .unwrap();
    assert!(css.contains(".command-menu-icon-bug"));
    assert!(css.contains(r#"url("/icons/bug.svg")"#));
    let icon = std::fs::read_to_string(ui_dir().join("icons").join("bug.svg")).unwrap();
    assert!(icon.contains(r#"fill="currentColor""#));
    let manifest = std::fs::read_to_string(
        ui_dir()
            .join("..")
            .join("tools")
            .join("icons.manifest.json"),
    )
    .unwrap();
    assert!(manifest.contains("\"bug\""), "bug in the icon manifest");

    let html = std::fs::read_to_string(ui_dir().join("index.html")).unwrap();
    assert!(
        !html.contains("debug"),
        "index.html carries no debug markup"
    );
    assert!(!html.contains("Debug"));
    assert!(
        !ui_dir().join("views").join("debug.hbs").exists(),
        "no server-rendered debug template"
    );
}

#[test]
fn font_faces_use_plain_paths_that_exist() {
    let css = std::fs::read_to_string(ui_dir().join("css").join("fonts.css")).unwrap();
    let mut count = 0;
    for line in css.lines() {
        let Some(rest) = line.split("url(\"").nth(1) else {
            continue;
        };
        let url = rest.split('"').next().expect("url is quoted");
        assert!(!url.contains('%'), "percent-encoded font url: {url}");
        let rel = url.strip_prefix('/').unwrap_or(url);
        assert!(
            ui_dir().join(rel).is_file(),
            "font file missing for url: {url}"
        );
        count += 1;
    }
    assert_eq!(count, 5, "every @font-face src is covered");
}

#[test]
fn window_state_plugin_registered() {
    let lib = std::fs::read_to_string(
        ui_dir()
            .join("..")
            .join("src-tauri")
            .join("src")
            .join("lib.rs"),
    )
    .unwrap();
    assert!(
        lib.contains("tauri_plugin_window_state::Builder::new().build()"),
        "window-state plugin registered on the builder"
    );
    let manifest =
        std::fs::read_to_string(ui_dir().join("..").join("src-tauri").join("Cargo.toml")).unwrap();
    assert!(
        manifest.contains("tauri-plugin-window-state"),
        "window-state crate is a dependency"
    );
}
