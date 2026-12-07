use crate::api_compat::new_node;
use crate::api_compat::next_id;
use crate::api_compat::stamp_new_node;
use crate::cli::{journal_session_token, json_cli_out, load};
use crate::command_result::CommandValue;
use crate::diagnostic::Diagnostic;
use crate::diagnostic_code::Code;
use crate::execution_context::CommandContext;
use crate::journal::{jinv_rm_node, stamp_journal_session, wrap_journal_record};
use crate::json_value::JVal;
use crate::julia_dict::JuliaDictStorage;
use crate::kind::Kind;
use crate::ops::complete_op_result;
use crate::ops::{kw_get, usage_fail, OpResult, EXIT_ERR, EXIT_GUARD, EXIT_NOTFOUND};
use crate::renumber::glossary_terms;
use crate::status::listnodes;
use crate::times::utc_stamp_second;
use crate::toml::{parse_line, Line, TomlVal, REGISTRY_LINE_POLICY};
use crate::NodeProjection;
use crate::{abspath, CliCtx};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct ProjectEntry {
    pub name: String,
    pub path: String,
    pub created: String,
    pub last_opened: String,
}

pub fn user_grove_dir() -> PathBuf {
    if let Some(v) = std::env::var_os("GROVE_HOME") {
        return PathBuf::from(v);
    }
    let home = if cfg!(windows) {
        std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))
    } else {
        std::env::var_os("HOME")
    };
    match home {
        Some(h) => PathBuf::from(h).join(".grove"),
        None => PathBuf::from(".grove"),
    }
}

pub fn registry_path() -> PathBuf {
    user_grove_dir().join("projects.toml")
}

#[derive(Clone, Copy, PartialEq)]
enum ProjectsKind {
    Absent,
    Array,
    Table,
    Value,
}

enum Section {
    Top,
    Other,
    Projects(usize),
}

fn entry_from_pairs(pairs: &[(String, TomlVal)]) -> Option<ProjectEntry> {
    let get = |k: &str| {
        pairs
            .iter()
            .find(|(ek, _)| ek == k)
            .and_then(|(_, v)| match v {
                TomlVal::Str(s) => Some(s.clone()),
                _ => None,
            })
    };
    Some(ProjectEntry {
        name: get("name")?,
        path: get("path")?,
        created: get("created")?,
        last_opened: get("last_opened")?,
    })
}

fn parse_registry_toml(text: &str) -> Option<Vec<ProjectEntry>> {
    let mut kind = ProjectsKind::Absent;
    let mut arr: Vec<Vec<(String, TomlVal)>> = Vec::new();
    let mut value: Option<TomlVal> = None;
    let mut seen_tables: Vec<String> = Vec::new();
    let mut seen_arrays: Vec<String> = Vec::new();
    let mut top_keys: Vec<String> = Vec::new();
    let mut other_keys: Vec<String> = Vec::new();
    let mut section = Section::Top;
    for raw in text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        match parse_line(line, REGISTRY_LINE_POLICY).ok()? {
            Line::Blank => {}
            Line::ArrayHeader(k) => {
                other_keys.clear();
                if k == "projects" {
                    match kind {
                        ProjectsKind::Absent => kind = ProjectsKind::Array,
                        ProjectsKind::Array => {}
                        _ => return None,
                    }
                    arr.push(Vec::new());
                    section = Section::Projects(arr.len() - 1);
                } else {
                    if seen_tables.contains(&k) {
                        return None;
                    }
                    if !seen_arrays.contains(&k) {
                        seen_arrays.push(k);
                    }
                    section = Section::Other;
                }
            }
            Line::Header(k) => {
                other_keys.clear();
                if k == "projects" {
                    if kind != ProjectsKind::Absent {
                        return None;
                    }
                    kind = ProjectsKind::Table;
                } else {
                    if seen_tables.contains(&k) || seen_arrays.contains(&k) {
                        return None;
                    }
                    seen_tables.push(k);
                }
                section = Section::Other;
            }
            Line::Assign(k, v) => match section {
                Section::Projects(i) => {
                    if arr[i].iter().any(|(ek, _)| *ek == k) {
                        return None;
                    }
                    arr[i].push((k, v));
                }
                Section::Top => {
                    if top_keys.contains(&k) {
                        return None;
                    }
                    top_keys.push(k.clone());
                    if k == "projects" {
                        kind = ProjectsKind::Value;
                        value = Some(v);
                    }
                }
                Section::Other => {
                    if other_keys.contains(&k) {
                        return None;
                    }
                    other_keys.push(k);
                }
            },
        }
    }
    match kind {
        ProjectsKind::Absent => Some(Vec::new()),
        ProjectsKind::Table => None,
        ProjectsKind::Value => match value {
            Some(TomlVal::Arr(items)) => Some(
                items
                    .iter()
                    .filter_map(|it| match it {
                        TomlVal::Table(pairs) => entry_from_pairs(pairs),
                        _ => None,
                    })
                    .collect(),
            ),
            _ => None,
        },
        ProjectsKind::Array => Some(arr.iter().filter_map(|e| entry_from_pairs(e)).collect()),
    }
}

pub fn registry_load(path: &Path) -> Option<Vec<ProjectEntry>> {
    if !path.is_file() {
        return Some(Vec::new());
    }
    let text = std::fs::read_to_string(path).ok()?;
    parse_registry_toml(&text)
}

fn toml_basic_string(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

pub fn registry_save(entries: &[ProjectEntry], path: &Path) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        if !d.as_os_str().is_empty() && !d.is_dir() {
            std::fs::create_dir_all(d)?;
        }
    }
    let mut buf = String::new();
    for e in entries {
        buf.push_str("[[projects]]\n");
        buf.push_str("name = ");
        buf.push_str(&toml_basic_string(&e.name));
        buf.push('\n');
        buf.push_str("path = ");
        buf.push_str(&toml_basic_string(&e.path));
        buf.push('\n');
        buf.push_str("created = ");
        buf.push_str(&toml_basic_string(&e.created));
        buf.push('\n');
        buf.push_str("last_opened = ");
        buf.push_str(&toml_basic_string(&e.last_opened));
        buf.push('\n');
        buf.push('\n');
    }
    std::fs::write(path, buf)
}

pub fn registry_unique_name(reg: &[ProjectEntry], base: &str) -> String {
    let taken: Vec<&str> = reg.iter().map(|e| e.name.as_str()).collect();
    if !taken.contains(&base) {
        return base.to_string();
    }
    let mut n = 2;
    while taken.contains(&format!("{base}-{n}").as_str()) {
        n += 1;
    }
    format!("{base}-{n}")
}

pub fn registry_name_for_path(reg: &[ProjectEntry], p: &str) -> Option<String> {
    let ap = abspath(p);
    reg.iter().find(|e| e.path == ap).map(|e| e.name.clone())
}

pub fn registry_path_for_name(reg: &[ProjectEntry], name: &str) -> Option<String> {
    reg.iter()
        .find(|e| e.name == name)
        .map(|e| abspath(&e.path))
}

fn basename_normpath(p: &str) -> String {
    let trimmed = p.trim_end_matches(['/', '\\']);
    let base = if trimmed.is_empty() { p } else { trimmed };
    match base.rsplit(['/', '\\']).next() {
        Some(s) if !s.is_empty() => s.to_string(),
        _ => base.to_string(),
    }
}

pub fn registry_note_open(root: &str, cmd: &str) -> Option<Diagnostic> {
    if cmd != "init" && !Path::new(root).join(".grove").join("state.lock").is_file() {
        return None;
    }
    let rp = registry_path();
    let mut reg = match registry_load(&rp) {
        Some(r) => r,
        None => {
            return Some(Diagnostic::warning_details(
                Code::System,
                "malformed registry, registry features are disabled",
                vec![("path".to_string(), rp.display().to_string())],
            ))
        }
    };
    let p = abspath(root);
    let now = utc_stamp_second();
    match reg.iter().position(|e| e.path == p) {
        Some(i) => reg[i].last_opened = now,
        None => {
            let name = registry_unique_name(&reg, &basename_normpath(&p));
            reg.push(ProjectEntry {
                name,
                path: p,
                created: now.clone(),
                last_opened: now,
            });
        }
    }
    if registry_save(&reg, &rp).is_err() {
        return Some(Diagnostic::warning_details(
            Code::System,
            "could not write the registry",
            vec![("path".to_string(), rp.display().to_string())],
        ));
    }
    None
}

pub fn walk_up_root(start: &str) -> String {
    let start_abs = abspath(start);
    let mut dir = start_abs.clone();
    loop {
        if Path::new(&dir).join(".grove").join("state.lock").is_file() {
            return dir;
        }
        let parent = Path::new(&dir)
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        if parent == dir || parent.is_empty() {
            return start_abs;
        }
        dir = parent;
    }
}

pub fn resolve_project_target(v: &str) -> Result<String, Diagnostic> {
    if Path::new(v).is_dir() {
        return Ok(abspath(v));
    }
    let reg = registry_load(&registry_path()).unwrap_or_default();
    if let Some(p) = registry_path_for_name(&reg, v) {
        return Ok(p);
    }
    Err(Diagnostic::error(
        Code::Interface,
        &format!("unknown project {v}"),
    ))
}

pub fn resolve_root(
    default_root: &str,
    kw: &[(String, String)],
    root_given: bool,
) -> Result<Option<String>, Diagnostic> {
    if root_given {
        return Ok(Some(default_root.to_string()));
    }
    let proj = match kw_get(kw, "project") {
        Some(p) if !p.trim().is_empty() => Some(p.to_string()),
        _ => match std::env::var("GROVE_PROJECT") {
            Ok(e) if !e.trim().is_empty() => Some(e),
            _ => None,
        },
    };
    match proj {
        None => {
            let cwd = std::env::current_dir()
                .map(|d| d.to_string_lossy().into_owned())
                .unwrap_or_default();
            Ok(Some(walk_up_root(&cwd)))
        }
        Some(p) => resolve_project_target(&p).map(Some),
    }
}

pub fn cmd_projects(
    ctx: &impl CommandContext,
    _pos: &[String],
    _kw: &[(String, String)],
) -> OpResult {
    let rp = registry_path();
    let mut r = OpResult::ok();
    let reg = match registry_load(&rp) {
        Some(reg) => reg,
        None => {
            r.push_diag(Diagnostic::warning_details(
                Code::System,
                "malformed registry, registry features are disabled",
                vec![("path".to_string(), rp.display().to_string())],
            ));
            Vec::new()
        }
    };
    let entries = reg
        .into_iter()
        .map(|entry| {
            CommandValue::dictionary(vec![
                ("name".to_string(), CommandValue::String(entry.name)),
                ("path".to_string(), CommandValue::String(entry.path)),
                ("created".to_string(), CommandValue::String(entry.created)),
                (
                    "last_opened".to_string(),
                    CommandValue::String(entry.last_opened),
                ),
            ])
        })
        .collect();
    r.data = Some(Box::new(CommandValue::dictionary(vec![(
        "projects".to_string(),
        CommandValue::List(entries),
    )])));
    complete_op_result("projects", ctx.json(), r)
}

pub fn cmd_promote(ctx: &CliCtx, pos: &[String], kw: &[(String, String)]) -> OpResult {
    if pos.is_empty() {
        return usage_fail("promote", "usage: grove promote Y-NN --to=<project>");
    }
    let id = pos[0].clone();
    let to = kw_get(kw, "to");
    if to.map(|t| t.trim().is_empty()).unwrap_or(true) {
        return OpResult::fail_diag(
            EXIT_ERR,
            Diagnostic::error(Code::Interface, "missing --to=<project>"),
        );
    }
    let to = to.unwrap_or("");
    if crate::session_lock::session_locks_enabled() && crate::transaction::recovery_pending(ctx) {
        let recovered =
            crate::session_lock::with_session_exclusive(ctx, || match crate::transaction::recover(
                ctx,
            ) {
                Ok(()) => OpResult::ok(),
                Err(diag) => OpResult::fail_diag(EXIT_ERR, diag),
            });
        match recovered {
            Ok((result, _)) if result.code == 0 => {}
            Ok((result, _)) => return result,
            Err(timeout) => return OpResult::fail_diag(EXIT_GUARD, timeout.diag),
        }
    }
    let initial = match load(ctx, true) {
        Ok(state) => state,
        Err(error) => return error,
    };
    let Some(source) = initial.nodes.get(&id) else {
        return OpResult::fail_diag(
            EXIT_NOTFOUND,
            Diagnostic::error(Code::Interface, &format!("not found {id}")),
        );
    };
    if source.kind != Kind::Y {
        return OpResult::fail_diag(
            EXIT_ERR,
            Diagnostic::error(
                Code::Interface,
                &format!("{} is kind {}, not y", id, source.kind.as_str()),
            ),
        );
    }
    let target_root = match resolve_project_target(to) {
        Ok(p) => p,
        Err(d) => return OpResult::fail_diag(EXIT_NOTFOUND, d),
    };
    if abspath(&target_root) == abspath(ctx.root()) {
        return OpResult::fail_diag(
            EXIT_ERR,
            Diagnostic::error(Code::Interface, "target is the source project"),
        );
    }
    let mut tctx = CliCtx::new(target_root.clone());
    tctx.quiet = ctx.quiet();
    tctx.json = ctx.json();
    tctx.no_render = ctx.no_render();
    if !crate::session_lock::session_locks_enabled() {
        return promote_locked(ctx, &id, &tctx, &target_root);
    }
    match crate::session_lock::with_session_exclusive_many(&[ctx.clone(), tctx.clone()], || {
        promote_locked(ctx, &id, &tctx, &target_root)
    }) {
        Ok((mut r, warnings)) => {
            let mut pre = warnings;
            pre.append(&mut r.diags);
            r.diags = pre;
            r
        }
        Err(t) => {
            let mut diags = t.warnings;
            diags.push(t.diag);
            OpResult {
                code: EXIT_GUARD,
                out: String::new(),
                diags,
                raw_err: String::new(),
                journal: Vec::new(),
                data: None,
            }
        }
    }
}

fn promote_locked(ctx: &CliCtx, id: &str, tctx: &CliCtx, target_root: &str) -> OpResult {
    for candidate in [ctx, tctx] {
        if let Err(diag) = crate::transaction::recover(candidate) {
            return OpResult::fail_diag(EXIT_ERR, diag);
        }
    }
    if !tctx.lockpath().is_file() {
        return OpResult::fail_diag(
            EXIT_ERR,
            Diagnostic::error_details(
                Code::System,
                "target lock is absent, initialize the target project first",
                vec![
                    ("path".to_string(), tctx.lockpath().display().to_string()),
                    ("root".to_string(), target_root.to_string()),
                ],
            ),
        );
    }
    let st = match load(ctx, true) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let Some(src) = st.nodes.get(id) else {
        return OpResult::fail_diag(
            EXIT_NOTFOUND,
            Diagnostic::error(Code::Interface, &format!("not found {id}")),
        );
    };
    if src.kind != Kind::Y {
        return OpResult::fail_diag(
            EXIT_ERR,
            Diagnostic::error(
                Code::Interface,
                &format!("{} is kind {}, not y", id, src.kind.as_str()),
            ),
        );
    }
    promote_into_target(ctx, src, tctx)
}

fn promote_into_target(
    sctx: &impl CommandContext,
    source: &impl NodeProjection,
    tctx: &impl CommandContext,
) -> OpResult {
    let src = source.node_record();
    let mut tst = match load(tctx, true) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let reg = registry_load(&registry_path()).unwrap_or_default();
    let origin_project = registry_name_for_path(&reg, sctx.root())
        .unwrap_or_else(|| basename_normpath(&abspath(sctx.root())));
    let origin_id = src.id.clone();
    for x in listnodes(&tst, Kind::Y, false) {
        if x.attr("origin_project") == origin_project && x.attr("origin_id") == origin_id {
            return OpResult::fail_diag(
                EXIT_GUARD,
                Diagnostic::error(Code::Invariant, &format!("already promoted as {}", x.id)),
            );
        }
    }
    let nid = next_id(&mut tst, Kind::Y);
    let mut n = new_node(Kind::Y, nid.clone());
    n.title = src.title.clone();
    n.status = "proposed".to_string();
    for f in [
        "tags",
        "surface",
        "invariant",
        "why",
        "skill_updates",
        "glossary_updates",
    ] {
        if let Some(v) = src.data.fields.get(f) {
            n.fields.insert(f.to_string(), v.clone());
        }
    }
    n.attrs
        .insert("origin_project".to_string(), origin_project.clone());
    n.attrs.insert("origin_id".to_string(), origin_id.clone());
    n.attrs
        .insert("origin_version".to_string(), src.attr("t_updated"));
    stamp_new_node(&mut n);
    tst.nodes.insert(nid.clone(), n.clone());
    let glossary = promote_glossary_terms(&tctx.glossarypath(), &n.lines("tags"), &origin_project);
    let outcome = match crate::cli::persist_managed(
        tctx,
        "promote",
        &mut tst,
        &[stamp_journal_session(
            &wrap_journal_record("promote", jinv_rm_node(&nid)),
            &journal_session_token(tctx, &[]),
        )],
        glossary.as_deref(),
        None,
    ) {
        Ok(value) => value,
        Err(failure) => return OpResult::fail_transaction(failure),
    };
    let mut r = OpResult::ok().with_data(CommandValue::dictionary(vec![
        ("id".to_string(), CommandValue::String(nid.clone())),
        (
            "origin_project".to_string(),
            CommandValue::String(origin_project.clone()),
        ),
        (
            "origin_id".to_string(),
            CommandValue::String(origin_id.clone()),
        ),
    ]));
    r.diags.extend_from_slice(outcome.diagnostics());
    if tctx.json() {
        r.out = json_cli_out(JuliaDictStorage::from_pairs(vec![
            ("command".to_string(), JVal::Str("promote".to_string())),
            ("id".to_string(), JVal::Str(nid)),
            ("origin_project".to_string(), JVal::Str(origin_project)),
            ("origin_id".to_string(), JVal::Str(origin_id)),
        ]));
    }
    r
}

fn promote_glossary_terms(gpath: &Path, tags: &[String], origin_project: &str) -> Option<String> {
    if tags.is_empty() {
        return None;
    }
    let mut text = std::fs::read_to_string(gpath).unwrap_or_default();
    let terms = glossary_terms(&text);
    let missing: Vec<&String> = tags
        .iter()
        .filter(|t| !terms.contains(t.as_str()))
        .collect();
    if missing.is_empty() {
        return None;
    }
    if text.is_empty() {
        text.push_str("| Term | Meaning |\n| --- | --- |\n");
    }
    for t in missing {
        text.push_str(&format!("| {t} | copied from {origin_project} |\n"));
    }
    Some(text)
}
