use crate::abspath;
use crate::command_result::CommandValue;
use crate::diagnostic::Diagnostic;
use crate::diagnostic_code::Code;
use crate::execution_context::CommandContext;
use crate::field::{field_form, field_order, FieldValue, Form};
use crate::gitutil::{git_repository_root, git_show_path, read_worktree_lock_text};
use crate::json_emit::emit_jval;
use crate::json_value::JVal;
use crate::julia_dict::JuliaDictStorage;
use crate::kind::Kind;
use crate::node_record::NodeRecord;
use crate::ops::complete_op_result;
use crate::ops::{kw_get, OpResult, EXIT_ERR};
use crate::parse::parse_strict;
use crate::state_view::StateView;
use std::collections::{BTreeMap, BTreeSet};

type EdgeKey = (String, String, String);

struct NodeChange {
    path: String,
    before: JVal,
    after: JVal,
}

impl NodeChange {
    fn into_jval(self) -> JVal {
        JVal::Obj(JuliaDictStorage::from_pairs(vec![
            ("path".to_string(), JVal::Str(self.path)),
            ("before".to_string(), self.before),
            ("after".to_string(), self.after),
        ]))
    }

    fn describe(&self) -> String {
        format!(
            "  {}: {} -> {}",
            self.path,
            emit_jval(&self.before),
            emit_jval(&self.after)
        )
    }
}

fn edge_multiset_counts(st: &StateView) -> BTreeMap<EdgeKey, i64> {
    let mut d: BTreeMap<EdgeKey, i64> = BTreeMap::new();
    for e in &st.topology.edges {
        *d.entry((e.from.clone(), e.label.clone(), e.to.clone()))
            .or_insert(0) += 1;
    }
    d
}

fn multiset_diff(a: &BTreeMap<EdgeKey, i64>, b: &BTreeMap<EdgeKey, i64>) -> Vec<(i32, EdgeKey)> {
    let mut outs: Vec<(i32, EdgeKey)> = Vec::new();
    let keys: BTreeSet<&EdgeKey> = a.keys().chain(b.keys()).collect();
    for k in keys {
        let da = a.get(k).copied().unwrap_or(0);
        let db = b.get(k).copied().unwrap_or(0);
        if da == db {
            continue;
        }
        if da > db {
            for _ in 0..(da - db) {
                outs.push((-1, k.clone()));
            }
        } else {
            for _ in 0..(db - da) {
                outs.push((1, k.clone()));
            }
        }
    }
    outs.sort();
    outs
}

fn field_lines(n: &NodeRecord, fname: &str) -> Vec<String> {
    match n.data.fields.get(fname) {
        Some(FieldValue::Prose(v)) | Some(FieldValue::RefList(v)) => v.clone(),
        _ => Vec::new(),
    }
}

fn field_single(n: &NodeRecord, fname: &str) -> String {
    match n.data.fields.get(fname) {
        Some(FieldValue::Single(s)) => s.clone(),
        _ => String::new(),
    }
}

fn field_fitness(n: &NodeRecord, fname: &str) -> BTreeMap<String, i64> {
    match n.data.fields.get(fname) {
        Some(FieldValue::Fitness(m)) => m.clone(),
        _ => BTreeMap::new(),
    }
}

fn field_semantically_equal(kind: Kind, fname: &str, a: &NodeRecord, b: &NodeRecord) -> bool {
    match field_form(kind, fname) {
        Some(Form::Prose) | Some(Form::RefList) => {
            let mut va = field_lines(a, fname);
            let mut vb = field_lines(b, fname);
            if va.is_empty() && vb.is_empty() {
                return true;
            }
            va.sort();
            vb.sort();
            va == vb
        }
        Some(Form::Single) => field_single(a, fname) == field_single(b, fname),
        Some(Form::Fitness) => field_fitness(a, fname) == field_fitness(b, fname),
        None => false,
    }
}

fn node_semantically_equal(a: &NodeRecord, b: &NodeRecord) -> bool {
    a.kind == b.kind
        && a.title == b.title
        && a.wtype == b.wtype
        && a.status == b.status
        && a.cynefin == b.cynefin
        && a.archived == b.archived
        && a.data.attrs == b.data.attrs
        && field_order(a.kind)
            .iter()
            .all(|fname| field_semantically_equal(a.kind, fname, a, b))
}

fn discrete_header_line(n: &NodeRecord) -> String {
    let mut parts = vec![format!("{} {}", n.kind.as_str(), n.id)];
    match n.kind {
        Kind::W => {
            parts.push(n.status.clone());
            if let Some(t) = &n.wtype {
                parts.push(t.clone());
            }
        }
        Kind::G | Kind::D | Kind::T | Kind::Y => parts.push(n.status.clone()),
        Kind::Q | Kind::B => {
            parts.push(n.status.clone());
            if let Some(c) = &n.cynefin {
                parts.push(c.clone());
            }
        }
        Kind::A => {}
    }
    parts.join(" ")
}

fn optional_string(value: &Option<String>) -> JVal {
    value
        .as_ref()
        .map_or(JVal::Null, |value| JVal::Str(value.clone()))
}

fn field_value(n: &NodeRecord, fname: &str) -> JVal {
    match n.data.fields.get(fname) {
        Some(FieldValue::Prose(values)) | Some(FieldValue::RefList(values)) => JVal::Arr(
            values
                .iter()
                .map(|value| JVal::Str(value.clone()))
                .collect(),
        ),
        Some(FieldValue::Single(value)) => JVal::Str(value.clone()),
        Some(FieldValue::Fitness(values)) => JVal::Obj(JuliaDictStorage::from_pairs(
            values
                .iter()
                .map(|(key, value)| (key.clone(), JVal::Int(*value)))
                .collect(),
        )),
        None => JVal::Null,
    }
}

fn push_change(changes: &mut Vec<NodeChange>, path: String, before: JVal, after: JVal) {
    if before != after {
        changes.push(NodeChange {
            path,
            before,
            after,
        });
    }
}

fn node_changes(a: &NodeRecord, b: &NodeRecord) -> Vec<NodeChange> {
    let mut changes = Vec::new();
    push_change(
        &mut changes,
        "title".to_string(),
        JVal::Str(a.title.clone()),
        JVal::Str(b.title.clone()),
    );
    push_change(
        &mut changes,
        "status".to_string(),
        JVal::Str(a.status.clone()),
        JVal::Str(b.status.clone()),
    );
    push_change(
        &mut changes,
        "type".to_string(),
        optional_string(&a.wtype),
        optional_string(&b.wtype),
    );
    push_change(
        &mut changes,
        "cynefin".to_string(),
        optional_string(&a.cynefin),
        optional_string(&b.cynefin),
    );
    push_change(
        &mut changes,
        "archived".to_string(),
        JVal::Bool(a.archived),
        JVal::Bool(b.archived),
    );
    let attr_keys: BTreeSet<&String> = a.data.attrs.keys().chain(b.data.attrs.keys()).collect();
    for key in attr_keys {
        push_change(
            &mut changes,
            format!("attrs.{key}"),
            a.data
                .attrs
                .get(key)
                .map_or(JVal::Null, |value| JVal::Str(value.clone())),
            b.data
                .attrs
                .get(key)
                .map_or(JVal::Null, |value| JVal::Str(value.clone())),
        );
    }
    for fname in field_order(a.kind) {
        if !field_semantically_equal(a.kind, fname, a, b) {
            changes.push(NodeChange {
                path: format!("fields.{fname}"),
                before: field_value(a, fname),
                after: field_value(b, fname),
            });
        }
    }
    changes
}

fn describe_node_changes(a: &NodeRecord, b: &NodeRecord) -> Vec<String> {
    node_changes(a, b)
        .iter()
        .map(NodeChange::describe)
        .collect()
}

fn kind_ids(st: &StateView, kind: Kind) -> BTreeSet<String> {
    st.records
        .values()
        .filter(|node| node.kind == kind && !node.archived)
        .map(|node| node.id.clone())
        .collect()
}

fn changed_pair<'a>(
    ref_st: &'a StateView,
    wt_st: &'a StateView,
    cid: &str,
) -> Option<(&'a NodeRecord, &'a NodeRecord)> {
    let nr = &ref_st.records[cid];
    let nw = &wt_st.records[cid];
    if nr.kind == nw.kind && node_semantically_equal(nr, nw) {
        None
    } else {
        Some((nr, nw))
    }
}

fn lock_structural_lines(ref_st: &StateView, wt_st: &StateView) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for kind in Kind::ALL {
        let ids_ref = kind_ids(ref_st, kind);
        let ids_wt = kind_ids(wt_st, kind);
        let added: Vec<String> = ids_wt.difference(&ids_ref).cloned().collect();
        let removed: Vec<String> = ids_ref.difference(&ids_wt).cloned().collect();
        let common: Vec<String> = ids_ref.intersection(&ids_wt).cloned().collect();
        let chlines: Vec<(&NodeRecord, &NodeRecord)> = common
            .iter()
            .filter_map(|cid| changed_pair(ref_st, wt_st, cid))
            .collect();
        if added.is_empty() && removed.is_empty() && chlines.is_empty() {
            continue;
        }
        out.push(format!("## {}", kind.as_str().to_uppercase()));
        if !added.is_empty() {
            out.push("### added (+)".to_string());
            for id in &added {
                let n = &wt_st.records[id];
                let ttl = if n.title.is_empty() {
                    "(no title)"
                } else {
                    n.title.as_str()
                };
                out.push(format!("+ {}  {ttl}", discrete_header_line(n)));
            }
        }
        if !removed.is_empty() {
            out.push("### removed (-)".to_string());
            for id in &removed {
                let n = &ref_st.records[id];
                let ttl = if n.title.is_empty() {
                    "(no title)"
                } else {
                    n.title.as_str()
                };
                out.push(format!("- {}  {ttl}", discrete_header_line(n)));
            }
        }
        if !chlines.is_empty() {
            out.push("### changed (~)".to_string());
            for (nr, nw) in &chlines {
                out.push(format!("~ {}", nw.id));
                out.extend(describe_node_changes(nr, nw));
            }
        }
        out.push(String::new());
    }
    let ere = multiset_diff(&edge_multiset_counts(ref_st), &edge_multiset_counts(wt_st));
    if !ere.is_empty() {
        out.push("## EDGES".to_string());
        for (sig, (f, lbl, t)) in &ere {
            if *sig < 0 {
                out.push(format!("- e {f} {lbl} {t}"));
            } else {
                out.push(format!("+ e {f} {lbl} {t}"));
            }
        }
        out.push(String::new());
    }
    if out.is_empty() {
        out.push("(no semantic changes)".to_string());
        out.push(String::new());
    }
    out
}

pub fn print_lock_structural_diff_view(
    ref_label: &str,
    ref_st: &StateView,
    wt_st: &StateView,
) -> String {
    let mut out = String::from("# grove diff (ref -> worktree)\n\n");
    out.push_str(&format!("baseline: `{ref_label}`\n\n"));
    for line in lock_structural_lines(ref_st, wt_st) {
        out.push_str(&line);
        out.push('\n');
    }
    out
}

fn payload_title(n: &NodeRecord) -> JVal {
    JVal::Str(if n.title.is_empty() {
        "(no title)".to_string()
    } else {
        n.title.clone()
    })
}

fn payload_node_entry(n: &NodeRecord) -> JVal {
    JVal::Obj(JuliaDictStorage::from_pairs(vec![
        ("id".to_string(), JVal::Str(n.id.clone())),
        ("header".to_string(), JVal::Str(discrete_header_line(n))),
        ("title".to_string(), payload_title(n)),
    ]))
}

pub fn lock_structural_diff_payload_view(
    ref_st: &StateView,
    wt_st: &StateView,
) -> JuliaDictStorage<JVal> {
    let mut nodes_payload = JuliaDictStorage::new();
    for kind in Kind::ALL {
        let ids_ref = kind_ids(ref_st, kind);
        let ids_wt = kind_ids(wt_st, kind);
        let added: Vec<String> = ids_wt.difference(&ids_ref).cloned().collect();
        let removed: Vec<String> = ids_ref.difference(&ids_wt).cloned().collect();
        let common: Vec<String> = ids_ref.intersection(&ids_wt).cloned().collect();
        let chlines: Vec<(&NodeRecord, &NodeRecord)> = common
            .iter()
            .filter_map(|cid| changed_pair(ref_st, wt_st, cid))
            .collect();
        if added.is_empty() && removed.is_empty() && chlines.is_empty() {
            continue;
        }
        let mut block = JuliaDictStorage::new();
        block.insert(
            "added".to_string(),
            JVal::Arr(
                added
                    .iter()
                    .map(|id| payload_node_entry(&wt_st.records[id]))
                    .collect(),
            ),
        );
        block.insert(
            "removed".to_string(),
            JVal::Arr(
                removed
                    .iter()
                    .map(|id| payload_node_entry(&ref_st.records[id]))
                    .collect(),
            ),
        );
        block.insert(
            "changed".to_string(),
            JVal::Arr(
                chlines
                    .iter()
                    .map(|(nr, nw)| {
                        JVal::Obj(JuliaDictStorage::from_pairs(vec![
                            ("id".to_string(), JVal::Str(nw.id.clone())),
                            (
                                "changes".to_string(),
                                JVal::Arr(
                                    node_changes(nr, nw)
                                        .into_iter()
                                        .map(NodeChange::into_jval)
                                        .collect(),
                                ),
                            ),
                        ]))
                    })
                    .collect(),
            ),
        );
        nodes_payload.insert(kind.as_str().to_string(), JVal::Obj(block));
    }
    let ere = multiset_diff(&edge_multiset_counts(ref_st), &edge_multiset_counts(wt_st));
    let mut edges_added: Vec<JVal> = Vec::new();
    let mut edges_removed: Vec<JVal> = Vec::new();
    for (sig, (f, lbl, t)) in &ere {
        let d = JVal::Obj(JuliaDictStorage::from_pairs(vec![
            ("from".to_string(), JVal::Str(f.clone())),
            ("label".to_string(), JVal::Str(lbl.clone())),
            ("to".to_string(), JVal::Str(t.clone())),
        ]));
        if *sig < 0 {
            edges_removed.push(d);
        } else {
            edges_added.push(d);
        }
    }
    let sem = !nodes_payload.is_empty() || !edges_added.is_empty() || !edges_removed.is_empty();
    JuliaDictStorage::from_pairs(vec![
        ("nodes".to_string(), JVal::Obj(nodes_payload)),
        (
            "edges".to_string(),
            JVal::Obj(JuliaDictStorage::from_pairs(vec![
                ("added".to_string(), JVal::Arr(edges_added)),
                ("removed".to_string(), JVal::Arr(edges_removed)),
            ])),
        ),
        ("semantic_change".to_string(), JVal::Bool(sem)),
    ])
}

pub fn cmd_diff(_ctx: &impl CommandContext, _pos: &[String], kw: &[(String, String)]) -> OpResult {
    let git_ref = kw_get(kw, "since").unwrap_or("HEAD");
    let rp = abspath(_ctx.root());
    if !git_repository_root(&rp) {
        return OpResult::fail_diag(
            EXIT_ERR,
            Diagnostic::error_details(
                Code::System,
                "not a git repository, cannot resolve the lock through git",
                vec![
                    ("root".to_string(), rp.clone()),
                    ("git_ref".to_string(), git_ref.to_string()),
                ],
            ),
        );
    }
    let wt_path = _ctx.lockpath();
    if !wt_path.is_file() {
        return OpResult::fail_diag(
            EXIT_ERR,
            Diagnostic::error_details(
                Code::System,
                "lock file is absent, initialize the project first",
                vec![("path".to_string(), wt_path.display().to_string())],
            ),
        );
    }
    let wt_text = match read_worktree_lock_text(&wt_path) {
        Ok(t) => t,
        Err(_) => {
            return OpResult::fail_diag(
                EXIT_ERR,
                Diagnostic::error_details(
                    Code::System,
                    "lock file is absent, initialize the project first",
                    vec![("path".to_string(), wt_path.display().to_string())],
                ),
            )
        }
    };
    let st_wt = match parse_strict(&wt_text) {
        Ok(st) => st,
        Err(e) => {
            return OpResult::fail_diag(
                EXIT_ERR,
                Diagnostic::error_details(
                    Code::System,
                    "worktree lock could not be parsed",
                    vec![("error".to_string(), e.to_string())],
                ),
            )
        }
    };
    let blob = match git_show_path(&rp, git_ref, ".grove/state.lock") {
        Ok(b) => b,
        Err(e) => {
            return OpResult::fail_diag(
                EXIT_ERR,
                Diagnostic::error_details(
                    Code::System,
                    "lock could not be resolved from git",
                    vec![("error".to_string(), e)],
                ),
            )
        }
    };
    let st_ref = match parse_strict(&blob) {
        Ok(st) => st,
        Err(e) => {
            return OpResult::fail_diag(
                EXIT_ERR,
                Diagnostic::error_details(
                    Code::System,
                    "reference lock could not be parsed",
                    vec![
                        ("error".to_string(), e.to_string()),
                        ("git_ref".to_string(), git_ref.to_string()),
                    ],
                ),
            )
        }
    };
    let payload = lock_structural_diff_payload_view(&st_ref.to_view(), &st_wt.to_view());
    let mut data = vec![(
        "since".to_string(),
        CommandValue::String(git_ref.to_string()),
    )];
    data.extend(
        payload
            .iter_pairs()
            .map(|(key, value)| (key.clone(), CommandValue::from_jval(value))),
    );
    complete_op_result(
        "diff",
        _ctx.json(),
        OpResult::ok().with_data(CommandValue::dictionary(data)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Node;

    #[test]
    fn node_changes_cover_scalars_attributes_and_field_forms_in_order() {
        let mut before = Node::new(Kind::W, "W-01".to_string());
        before.title = "before".to_string();
        before.status = "proposed".to_string();
        before.wtype = Some("feature".to_string());
        before.cynefin = Some("clear".to_string());
        before
            .attrs
            .insert("a_changed".to_string(), "before".to_string());
        before
            .attrs
            .insert("a_removed".to_string(), "value".to_string());
        before.fields.insert(
            "goals".to_string(),
            FieldValue::RefList(vec!["G-01".to_string()]),
        );
        before
            .fields
            .insert("theme".to_string(), FieldValue::Single("theme".to_string()));
        before.fields.insert(
            "fitness".to_string(),
            FieldValue::Fitness(BTreeMap::from([("G-01".to_string(), 1)])),
        );
        before.fields.insert(
            "ac".to_string(),
            FieldValue::Prose(vec!["before".to_string()]),
        );

        let mut after = before.clone();
        after.title = "after".to_string();
        after.status = "ready".to_string();
        after.wtype = Some("bug".to_string());
        after.cynefin = None;
        after.archived = true;
        after.attrs.remove("a_removed");
        after
            .attrs
            .insert("a_changed".to_string(), "after".to_string());
        after
            .attrs
            .insert("a_added".to_string(), "value".to_string());
        after.fields.insert(
            "goals".to_string(),
            FieldValue::RefList(vec!["G-02".to_string()]),
        );
        after.fields.remove("theme");
        after.fields.insert(
            "fitness".to_string(),
            FieldValue::Fitness(BTreeMap::from([("G-01".to_string(), -1)])),
        );
        after.fields.insert(
            "ac".to_string(),
            FieldValue::Prose(vec!["after".to_string()]),
        );

        let changes = node_changes(&before.to_record(), &after.to_record());
        let paths: Vec<&str> = changes.iter().map(|change| change.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "title",
                "status",
                "type",
                "cynefin",
                "archived",
                "attrs.a_added",
                "attrs.a_changed",
                "attrs.a_removed",
                "fields.goals",
                "fields.theme",
                "fields.fitness",
                "fields.ac",
            ]
        );
        assert_eq!(changes[5].before, JVal::Null);
        assert_eq!(changes[7].after, JVal::Null);
        assert_eq!(changes[9].after, JVal::Null);
        assert!(changes
            .iter()
            .all(|change| change.path != "header" && change.path != "attrs"));
    }
}
