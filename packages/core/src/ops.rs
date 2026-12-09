use crate::algebra::rederive_artifacts;
use crate::api_compat::{
    assign_w_claim_session, clear_w_session_attrs, progress_has_session_record,
    session_denial_progress_mutate, session_denial_progress_release, session_token_matches,
    stamp_new_node, stamp_touch_node,
};
use crate::command_result::{
    CommandResult, CommandValue, JsonResultRenderer, NestedTextResultRenderer,
};
use crate::diagnostic::Diagnostic;
use crate::diagnostic_code::Code;
use crate::dor::{dor, dor_breakdown, parse_requires_coverage};
use crate::field::{field_form, FieldValue, Form};
use crate::fitness::{
    goal_structured_kind, rederive_goals, refresh_goal_structured_fitness, GOAL_FITNESS_KINDS,
};
use crate::guards::{guard_status_transition, terminal_freeze_msg, GuardResult};
use crate::ids::id_cmp;
use crate::journal::*;
use crate::json_parse::parse_json;
use crate::julia_dict::JuliaDictStorage;
use crate::kind::Kind;
use crate::node::Node;
use crate::renumber::{
    apply_renumber, glossary_rename_in_text, glossary_terms, renumber_blocked_by_done_evidence,
};
use crate::severity::Severity;
use crate::state::State;
use crate::status::{listnodes, prose_field_nonempty, EDGE_LABELS};
use std::path::Path;

pub const EXIT_OK: i32 = 0;
pub const EXIT_ERR: i32 = 1;
pub const EXIT_INVARIANT: i32 = 3;
pub const EXIT_GUARD: i32 = 4;
pub const EXIT_NOTFOUND: i32 = 5;

pub struct OpResult {
    pub code: i32,
    pub out: String,
    pub diags: Vec<Diagnostic>,
    pub raw_err: String,
    pub journal: Vec<String>,
    pub data: Option<Box<CommandValue>>,
}

impl OpResult {
    pub fn ok() -> OpResult {
        OpResult {
            code: EXIT_OK,
            out: String::new(),
            diags: Vec::new(),
            raw_err: String::new(),
            journal: Vec::new(),
            data: None,
        }
    }

    pub fn fail(code: i32, c: Code, msg: &str) -> OpResult {
        OpResult {
            code,
            out: String::new(),
            diags: vec![Diagnostic::error(c, msg)],
            raw_err: String::new(),
            journal: Vec::new(),
            data: None,
        }
    }

    pub fn fail_lines(code: i32, c: Code, msgs: &[String]) -> OpResult {
        let diags = msgs.iter().map(|m| Diagnostic::error(c, m)).collect();
        OpResult {
            code,
            out: String::new(),
            diags,
            raw_err: String::new(),
            journal: Vec::new(),
            data: None,
        }
    }

    pub fn fail_diag(code: i32, diag: Diagnostic) -> OpResult {
        OpResult {
            code,
            out: String::new(),
            diags: vec![diag],
            raw_err: String::new(),
            journal: Vec::new(),
            data: None,
        }
    }

    pub fn fail_transaction(failure: crate::transaction::TransactionFailure) -> OpResult {
        let (diagnostic, data) = failure.into_parts();
        OpResult {
            code: EXIT_ERR,
            out: String::new(),
            diags: vec![diagnostic],
            raw_err: String::new(),
            journal: Vec::new(),
            data: data.map(Box::new),
        }
    }

    pub fn with_data(mut self, data: CommandValue) -> Self {
        self.data = Some(Box::new(data));
        self
    }

    pub fn push_diag(&mut self, d: Diagnostic) {
        self.diags.push(d);
    }

    pub fn push_info(&mut self, c: Code, text: &str) {
        self.diags.push(Diagnostic::info(c, text));
    }

    pub fn push_warning(&mut self, c: Code, text: &str) {
        self.diags.push(Diagnostic::warning(c, text));
    }

    pub fn err_rendered(&self, quiet: bool) -> String {
        if self.data.is_some() && (!self.out.is_empty() || self.diags.is_empty()) {
            return String::new();
        }
        let mut s = String::new();
        for d in &self.diags {
            if quiet && d.severity == Severity::Info {
                continue;
            }
            s.push_str(&d.render());
            s.push('\n');
        }
        s.push_str(&self.raw_err);
        s
    }
}

pub fn render_op_result(command: &str, json: bool, result: &mut OpResult) {
    let command_result = command_result(command, result);
    result.out = if json {
        command_result.render(&JsonResultRenderer)
    } else {
        command_result.render(&NestedTextResultRenderer)
    };
    result.raw_err.clear();
    result.data = Some(Box::new(command_result.data().clone()));
}

pub fn command_result(command: &str, result: &OpResult) -> CommandResult {
    CommandResult::new(
        command,
        result.code,
        result
            .data
            .as_deref()
            .cloned()
            .unwrap_or(CommandValue::Null),
        result.diags.clone(),
    )
    .expect("operation command result is valid")
}

pub fn complete_op_result(command: &str, json: bool, mut result: OpResult) -> OpResult {
    render_op_result(command, json, &mut result);
    result
}

pub fn usage_fail(cmd: &str, usage: &str) -> OpResult {
    let mut r = OpResult::fail_diag(
        EXIT_ERR,
        Diagnostic::error(Code::Interface, &format!("invalid arguments for {cmd}")),
    );
    r.raw_err.push_str(usage);
    r.raw_err.push('\n');
    r
}

pub fn kw_get<'a>(kw: &'a [(String, String)], key: &str) -> Option<&'a str> {
    kw.iter()
        .rev()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

fn kw_has(kw: &[(String, String)], key: &str) -> bool {
    kw.iter().any(|(k, _)| k == key)
}

fn csv_unstripped(raw: &str) -> Vec<String> {
    raw.split(',').map(|s| s.to_string()).collect()
}

fn csv_filtered(raw: &str) -> Vec<String> {
    raw.split(',')
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.to_string())
        .collect()
}

pub fn op_add(st: &mut State, kind_str: &str, kw: &[(String, String)]) -> OpResult {
    let kind: Kind = match kind_str.parse() {
        Ok(k) => k,
        Err(()) => {
            return OpResult::fail(
                EXIT_ERR,
                Code::Interface,
                &format!("unknown kind {kind_str}"),
            )
        }
    };
    let backup = st.clone();
    let id = crate::api_compat::next_id(st, kind);
    let mut n = Node::new(kind, id.clone());
    n.title = kw_get(kw, "title").unwrap_or("").to_string();
    macro_rules! bail {
        ($code:expr, $c:expr, $msg:expr) => {{
            *st = backup;
            return OpResult::fail($code, $c, $msg);
        }};
    }
    match kind {
        Kind::W => {
            n.wtype = Some(kw_get(kw, "type").unwrap_or("feature").to_string());
            n.cynefin = Some(kw_get(kw, "cynefin").unwrap_or("complicated").to_string());
            n.status = kw_get(kw, "status").unwrap_or("proposed").to_string();
            if let Some(g) = kw_get(kw, "goals") {
                n.fields
                    .insert("goals".to_string(), FieldValue::RefList(csv_unstripped(g)));
            }
            if let Some(t) = kw_get(kw, "theme") {
                n.set_single("theme", t.to_string());
            }
            let surface = csv_filtered(kw_get(kw, "surface").unwrap_or(""));
            if !surface.is_empty() {
                n.fields
                    .insert("surface".to_string(), FieldValue::RefList(surface));
            }
        }
        Kind::G => {
            n.status = kw_get(kw, "status").unwrap_or("unverified").to_string();
            if kw_has(kw, "fitness") {
                bail!(
                    EXIT_ERR,
                    Code::Interface,
                    "add g, --fitness is retired, use --fitness-kind and --fitness-target"
                );
            }
            if let Some(fk_raw) = kw_get(kw, "fitness-kind") {
                let fk = fk_raw.trim().to_lowercase();
                if !GOAL_FITNESS_KINDS.contains(&fk.as_str()) {
                    bail!(EXIT_ERR, Code::Interface, "bad --fitness-kind");
                }
                n.attrs.insert("fitness_kind".to_string(), fk);
            }
            if let Some(ft) = kw_get(kw, "fitness-target") {
                n.set_single("fitness_target", ft.to_string());
            }
            if n.status == "verified" && goal_structured_kind(&n) != Some("manual") {
                bail!(
                    EXIT_GUARD,
                    Code::Invariant,
                    "add g, --status=verified is derived from fitness deltas"
                );
            }
            let aref = kw_get(kw, "area").unwrap_or("").trim().to_string();
            if aref.is_empty() {
                bail!(
                    EXIT_ERR,
                    Code::Interface,
                    "add g, --area=A-NN is required, create an area node first"
                );
            }
            let ok_area = st
                .nodes
                .get(&aref)
                .map(|an| an.kind == Kind::A)
                .unwrap_or(false);
            if !ok_area {
                bail!(
                    EXIT_ERR,
                    Code::Interface,
                    &format!("add g, unknown --area id {aref}")
                );
            }
            n.set_single("area", aref);
            let has_fitness = kw_has(kw, "fitness-kind");
            if !has_fitness {
                bail!(
                    EXIT_ERR, Code::Interface,
                    "add g, fitness is required, pass --fitness-kind and --fitness-target or --fitness-kind=manual"
                );
            }
            if let Some(fk_raw) = kw_get(kw, "fitness-kind") {
                let fk = fk_raw.trim().to_lowercase();
                if matches!(fk.as_str(), "count" | "metric" | "ratio")
                    && kw_get(kw, "fitness-target").unwrap_or("").trim().is_empty()
                {
                    bail!(
                        EXIT_ERR,
                        Code::Interface,
                        &format!("add g, --fitness-target is required for --fitness-kind={fk}")
                    );
                }
            }
        }
        Kind::D => {
            n.status = kw_get(kw, "status").unwrap_or("proposed").to_string();
        }
        Kind::Q => {
            n.status = kw_get(kw, "status").unwrap_or("open").to_string();
            n.cynefin = Some(kw_get(kw, "cynefin").unwrap_or("complicated").to_string());
        }
        Kind::B => {
            n.status = kw_get(kw, "status").unwrap_or("proposed").to_string();
            n.cynefin = Some(kw_get(kw, "cynefin").unwrap_or("complicated").to_string());
        }
        Kind::T => {
            n.status = kw_get(kw, "status").unwrap_or("open").to_string();
        }
        Kind::Y => {
            n.status = "proposed".to_string();
            if n.title.trim().is_empty() {
                bail!(EXIT_ERR, Code::Interface, "add y, --title is required");
            }
            let tags = csv_filtered(kw_get(kw, "tags").unwrap_or(""));
            if tags.is_empty() {
                bail!(
                    EXIT_ERR,
                    Code::Interface,
                    "add y, --tags requires at least one glossary term"
                );
            }
            n.fields
                .insert("tags".to_string(), FieldValue::RefList(tags));
            let surface = csv_filtered(kw_get(kw, "surface").unwrap_or(""));
            if !surface.is_empty() {
                n.fields
                    .insert("surface".to_string(), FieldValue::RefList(surface));
            }
            if let Some(w) = kw_get(kw, "why") {
                n.fields
                    .insert("why".to_string(), FieldValue::Prose(vec![w.to_string()]));
            }
            if !n.fields.contains_key("surface") {
                let ok_why = match n.fields.get("why") {
                    Some(FieldValue::Prose(lines)) => prose_field_nonempty(lines),
                    _ => false,
                };
                if !ok_why {
                    bail!(
                        EXIT_ERR,
                        Code::Interface,
                        "add y, --surface absent requires --why prose"
                    );
                }
            }
            let from = csv_filtered(kw_get(kw, "from").unwrap_or(""));
            if from.is_empty() {
                bail!(
                    EXIT_ERR,
                    Code::Interface,
                    "add y, --from requires at least one provenance record"
                );
            }
        }
        Kind::A => {
            n.status = "present".to_string();
            if n.title.trim().is_empty() {
                bail!(EXIT_ERR, Code::Interface, "add a, --title is required");
            }
            let surface = csv_filtered(kw_get(kw, "surface").unwrap_or(""));
            if !surface.is_empty() {
                n.fields
                    .insert("surface".to_string(), FieldValue::RefList(surface));
            }
        }
    }
    st.nodes.insert(id.clone(), n);
    stamp_new_node(st.nodes.get_mut(&id).expect("just inserted"));
    if let Err((code, msg)) = flush_add_edges(st, kind, &id, kw) {
        *st = backup;
        return OpResult::fail_diag(code, msg);
    }
    rederive_artifacts(st);
    let mut r = OpResult::ok();
    r.out = format!("{id}\n");
    r.journal
        .push(wrap_journal_record("add", jinv_rm_node(&id)));
    r
}

fn flush_add_edges(
    st: &mut State,
    kind: Kind,
    id: &str,
    kw: &[(String, String)],
) -> Result<(), (i32, Diagnostic)> {
    let push =
        |st: &mut State, from: &str, label: &str, to: &str| -> Result<(), (i32, Diagnostic)> {
            match crate::invariants::validate_and_push_edge(st, from, label, to, true) {
                Some(msg) => Err((EXIT_GUARD, msg)),
                None => Ok(()),
            }
        };
    if kind == Kind::D && kw_has(kw, "supersedes") {
        for oid in kw_get(kw, "supersedes").unwrap_or("").split(',') {
            let oid = oid.trim();
            if oid.is_empty() {
                continue;
            }
            push(st, id, "supersedes", oid)?;
        }
    } else if kind == Kind::Q && kw_has(kw, "targets") {
        for tid in kw_get(kw, "targets").unwrap_or("").split(',') {
            let tid = tid.trim();
            if tid.is_empty() {
                continue;
            }
            push(st, id, "asks", tid)?;
        }
    } else if kind == Kind::B {
        if kw_has(kw, "tests") {
            for qid in kw_get(kw, "tests").unwrap_or("").split(',') {
                let qid = qid.trim();
                if qid.is_empty() {
                    continue;
                }
                push(st, id, "tests", qid)?;
            }
        }
        if kw_has(kw, "targets") {
            for wid in kw_get(kw, "targets").unwrap_or("").split(',') {
                let wid = wid.trim();
                if wid.is_empty() {
                    continue;
                }
                push(st, id, "targets", wid)?;
            }
        }
    } else if kind == Kind::Y && kw_has(kw, "from") {
        for oid in kw_get(kw, "from").unwrap_or("").split(',') {
            let oid = oid.trim();
            if oid.is_empty() {
                continue;
            }
            let src_kind = st.nodes.get(oid).map(|n| n.kind);
            let Some(src_kind) = src_kind else {
                return Err((
                    EXIT_GUARD,
                    Diagnostic::error(Code::Interface, &format!("add y, unknown --from id {oid}")),
                ));
            };
            match src_kind {
                Kind::W => push(st, oid, "produces", id)?,
                Kind::D | Kind::Q | Kind::B => push(st, id, "distills", oid)?,
                _ => {
                    return Err((
                        EXIT_GUARD,
                        Diagnostic::error(
                            Code::Interface,
                            &format!("add y, --from {oid} must reference W or D, Q or B"),
                        ),
                    ))
                }
            }
        }
    }
    Ok(())
}

fn goal_notes_distill_deferred(g: &Node) -> bool {
    if g.kind != Kind::G {
        return false;
    }
    g.lines("notes")
        .iter()
        .any(|ln| ln.contains("--distill-deferred"))
}

fn lazy_distill_prompts(
    st: &State,
    w: &Node,
    old_goal_status: &[(String, String)],
) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    if w.kind != Kind::W {
        return out;
    }
    for gid_raw in w.lines("goals") {
        let gid = gid_raw.trim().to_string();
        if gid.is_empty() {
            continue;
        }
        let Some(ost) = old_goal_status
            .iter()
            .find(|(k, _)| *k == gid)
            .map(|(_, v)| v.clone())
        else {
            continue;
        };
        if ost == "verified" {
            continue;
        }
        let Some(g) = st.nodes.get(&gid) else {
            continue;
        };
        if g.kind != Kind::G || g.status != "verified" {
            continue;
        }
        if goal_notes_distill_deferred(g) {
            continue;
        }
        out.push(Diagnostic::info(
            Code::Operational,
            &format!(
                "goal {gid} ({}) is verified, distill its content or attest a null distillation, or add a notes line containing --distill-deferred to skip",
                g.title
            ),
        ));
    }
    out
}

fn guard_sessions_for_progress_endpoints(
    st: &State,
    eff: &str,
    from: &str,
    to: &str,
) -> Option<Diagnostic> {
    for id in [from, to] {
        let Some(n) = st.nodes.get(id) else {
            continue;
        };
        if n.kind != Kind::W || n.status != "progress" {
            continue;
        }
        if let Some(msg) = session_denial_progress_mutate(n, eff) {
            return Some(msg);
        }
    }
    None
}

fn op_set_key_supported(kind: Kind, key: &str) -> bool {
    match key {
        "cynefin" | "type" | "title" => true,
        "fitness" | "fitness_target" | "fitness_kind" | "area" => kind == Kind::G,
        "requires_coverage" => kind == Kind::G || kind == Kind::T,
        _ => false,
    }
}

pub fn op_set(st: &mut State, id: &str, key: &str, val: &str, eff: &str) -> OpResult {
    if !st.nodes.contains_key(id) {
        return OpResult::fail(EXIT_NOTFOUND, Code::Interface, &format!("not found {id}"));
    }
    if key == "status" {
        let new_status = val;
        {
            let n = st.nodes.get(id).expect("checked");
            if n.kind == Kind::W && n.status == "progress" && new_status != "progress" {
                if let Some(msg) = session_denial_progress_release(n, eff) {
                    return OpResult::fail_diag(EXIT_GUARD, msg);
                }
            }
        }
        {
            let n = st.nodes.get(id).expect("checked");
            if n.kind == Kind::W && new_status == "progress" && !dor(st, n, false) {
                let missing: Vec<String> = dor_breakdown(st, n, false)
                    .iter()
                    .filter(|(_, ok, _)| !ok)
                    .map(|(label, _, _)| label.clone())
                    .collect();
                let mut r = OpResult::fail_diag(
                    EXIT_GUARD,
                    Diagnostic::error(
                        Code::Invariant,
                        &format!(
                            "DoR is not satisfied for {}, inspect readiness for the failing conjuncts",
                            n.id
                        ),
                    ),
                );
                r.journal
                    .push(wrap_journal_record("set", jinv_dor_reject(&n.id, &missing)));
                return r;
            }
        }
        let result = {
            let n = st.nodes.get(id).expect("checked");
            guard_status_transition(st, n, new_status)
        };
        match result {
            GuardResult::Ok => {}
            GuardResult::Invalid(diags) => {
                return OpResult {
                    code: EXIT_ERR,
                    out: String::new(),
                    diags,
                    raw_err: String::new(),
                    journal: Vec::new(),
                    data: None,
                }
            }
            GuardResult::Reject(diags) => {
                return OpResult {
                    code: EXIT_GUARD,
                    out: String::new(),
                    diags,
                    raw_err: String::new(),
                    journal: Vec::new(),
                    data: None,
                }
            }
        }
        let (line, prompts): (String, Vec<Diagnostic>);
        {
            let n = st.nodes.get(id).expect("checked");
            let old_status = n.status.clone();
            if n.kind == Kind::W {
                let gs = goal_statuses_jdict(st, n);
                let inv = jinv_set_w_status_with_goals(id, &old_status, gs, n);
                line = wrap_journal_record("set", inv);
            } else {
                line = wrap_journal_record("set", jinv_set_status_plain(id, &old_status));
            }
        }
        let old_status;
        {
            let n = st.nodes.get_mut(id).expect("checked");
            old_status = n.status.clone();
            n.status = new_status.to_string();
        }
        let is_w = st.nodes.get(id).map(|n| n.kind) == Some(Kind::W);
        if is_w {
            if new_status == "progress" {
                let n = st.nodes.get_mut(id).expect("checked");
                assign_w_claim_session(n, eff);
            } else if old_status == "progress" {
                let n = st.nodes.get_mut(id).expect("checked");
                clear_w_session_attrs(n);
            }
            rederive_goals(st, id);
        }
        let old_goal_pairs: Vec<(String, String)> = if new_status == "done" && is_w {
            let parsed = parse_json(&line).ok();
            let mut pairs = Vec::new();
            if let Some(rec) = parsed {
                if let Some(crate::json_parse::Json::Obj(gs)) =
                    rec.get("inv").and_then(|i| i.get("goal_statuses"))
                {
                    for (k, v) in gs {
                        if let Some(sv) = v.as_str() {
                            pairs.push((k.clone(), sv.to_string()));
                        }
                    }
                }
            }
            pairs
        } else {
            Vec::new()
        };
        if new_status == "done" && is_w {
            let n = st.nodes.get(id).expect("checked");
            let prompts2 = lazy_distill_prompts(st, n, &old_goal_pairs);
            prompts = prompts2;
        } else {
            prompts = Vec::new();
        }
        stamp_touch_node(st.nodes.get_mut(id).expect("checked"));
        rederive_artifacts(st);
        let mut r = OpResult::ok();
        for p in prompts {
            r.push_diag(p);
        }
        r.journal.push(line);
        return r;
    }
    {
        let n = st.nodes.get(id).expect("checked");
        if n.kind == Kind::W && n.status == "progress" {
            if let Some(msg) = session_denial_progress_mutate(n, eff) {
                return OpResult::fail_diag(EXIT_GUARD, msg);
            }
        }
    }

    let kind = st.nodes.get(id).map(|n| n.kind).expect("checked");
    if !op_set_key_supported(kind, key) {
        return OpResult::fail(EXIT_ERR, Code::Interface, &format!("unsupported key {key}"));
    }
    if let Some(msg) = terminal_freeze_msg(st.nodes.get(id).expect("checked")) {
        return OpResult::fail_diag(EXIT_GUARD, msg);
    }

    let line: String;
    match key {
        "cynefin" => {
            let n = st.nodes.get_mut(id).expect("checked");
            let old = n.cynefin.clone().unwrap_or_default();
            line = wrap_journal_record("set", jinv_set_simple_old("set_cynefin", id, &old));
            n.cynefin = Some(val.to_string());
        }
        "type" => {
            let n = st.nodes.get_mut(id).expect("checked");
            let old = n.wtype.clone().unwrap_or_default();
            line = wrap_journal_record("set", jinv_set_simple_old("set_type", id, &old));
            n.wtype = Some(val.to_string());
        }
        "title" => {
            let n = st.nodes.get_mut(id).expect("checked");
            let old = n.title.clone();
            line = wrap_journal_record("set", jinv_set_simple_old("set_title", id, &old));
            n.title = val.to_string();
        }
        "fitness" if kind == Kind::G => {
            if !val.trim().is_empty() {
                return OpResult::fail(
                    EXIT_ERR, Code::Interface,
                    "set fitness is retired, use fitness_kind and fitness_target or an empty value to remove a legacy label",
                );
            }
            {
                let n = st.nodes.get_mut(id).expect("checked");
                let hb = n.attrs.contains_key("fitness");
                let old = n.attr("fitness");
                line = wrap_journal_record("set", jinv_set_g_attr_fitness(id, hb, &old));
                n.attrs.remove("fitness");
            }
            refresh_goal_structured_fitness(st, id);
        }
        "fitness_target" if kind == Kind::G => {
            {
                let n = st.nodes.get_mut(id).expect("checked");
                let hb = n.fields.contains_key("fitness_target");
                let old = if hb {
                    n.single("fitness_target")
                } else {
                    String::new()
                };
                line = wrap_journal_record("set", jinv_set_g_fitness_target(id, hb, &old));
                if val.trim().is_empty() {
                    n.fields.remove("fitness_target");
                } else {
                    n.set_single("fitness_target", val.to_string());
                }
            }
            refresh_goal_structured_fitness(st, id);
        }
        "fitness_kind" if kind == Kind::G => {
            let ks = val.trim().to_lowercase();
            if !GOAL_FITNESS_KINDS.contains(&ks.as_str()) {
                return OpResult::fail(
                    EXIT_ERR,
                    Code::Interface,
                    &format!(
                        "bad fitness_kind, expected one of {}",
                        GOAL_FITNESS_KINDS.join(", ")
                    ),
                );
            }
            {
                let n = st.nodes.get_mut(id).expect("checked");
                let hb = n.attrs.contains_key("fitness_kind");
                let oldk = n.attr("fitness_kind");
                line = wrap_journal_record("set", jinv_set_g_attr_fitness_kind(id, hb, &oldk, &ks));
                n.attrs.insert("fitness_kind".to_string(), ks);
            }
            refresh_goal_structured_fitness(st, id);
        }
        "area" if kind == Kind::G => {
            let aref = val.trim().to_string();
            let ok_area = st
                .nodes
                .get(&aref)
                .map(|an| an.kind == Kind::A)
                .unwrap_or(false);
            if !ok_area {
                return OpResult::fail(
                    EXIT_ERR,
                    Code::Interface,
                    &format!("set unknown area {aref}, expected an existing A-NN node"),
                );
            }
            let n = st.nodes.get_mut(id).expect("checked");
            let hb = n.fields.contains_key("area");
            let old = if hb { n.single("area") } else { String::new() };
            line = wrap_journal_record("set", jinv_set_g_area(id, hb, &old));
            n.set_single("area", aref);
        }
        "requires_coverage" if kind == Kind::G || kind == Kind::T => {
            if parse_requires_coverage(Some(val)).is_none() {
                return OpResult::fail(
                    EXIT_ERR,
                    Code::Interface,
                    "bad requires_coverage (expected `true` or a float in (0,1])",
                );
            }
            let n = st.nodes.get_mut(id).expect("checked");
            let hb = n.attrs.contains_key("requires_coverage");
            let old = n.attr("requires_coverage");
            line = wrap_journal_record("set", jinv_set_requires_coverage(id, hb, &old));
            n.attrs
                .insert("requires_coverage".to_string(), val.to_string());
        }
        _ => {
            return OpResult::fail(EXIT_ERR, Code::Interface, &format!("unsupported key {key}"));
        }
    }
    stamp_touch_node(st.nodes.get_mut(id).expect("checked"));
    rederive_artifacts(st);
    let mut r = OpResult::ok();
    r.journal.push(line);
    r
}

pub fn op_field(
    st: &mut State,
    id: &str,
    fname: &str,
    op: &str,
    value: Option<&str>,
    eff: &str,
) -> OpResult {
    if !st.nodes.contains_key(id) {
        return OpResult::fail(EXIT_NOTFOUND, Code::Interface, &format!("not found {id}"));
    }
    {
        let n = st.nodes.get(id).expect("checked");
        if n.kind == Kind::W && n.status == "progress" {
            if let Some(msg) = session_denial_progress_mutate(n, eff) {
                return OpResult::fail_diag(EXIT_GUARD, msg);
            }
        }
    }
    let kind = st.nodes.get(id).map(|n| n.kind).expect("checked");
    let Some(form) = field_form(kind, fname) else {
        return OpResult::fail(
            EXIT_ERR,
            Code::Interface,
            &format!("unknown field {fname} on {}", kind.as_str()),
        );
    };
    {
        let n = st.nodes.get(id).expect("checked");
        if let Some(msg) = terminal_freeze_msg(n) {
            return OpResult::fail_diag(EXIT_GUARD, msg);
        }
    }
    if kind == Kind::G && fname == "fitness_current" {
        let n = st.nodes.get(id).expect("checked");
        if let Some(kg) = goal_structured_kind(n) {
            if kg != "manual" {
                return OpResult::fail(
                    EXIT_GUARD, Code::Invariant,
                    "fitness_current is derived for structured goals, set fitness_kind to manual to author it",
                );
            }
        }
    }
    let line: String;
    match op {
        "clear" => match form {
            Form::Prose | Form::RefList => {
                let n = st.nodes.get_mut(id).expect("checked");
                let oldv = n.lines(fname);
                line = wrap_journal_record("field", jinv_field_restore_lines(id, fname, &oldv));
                let fv = if form == Form::Prose {
                    FieldValue::Prose(Vec::new())
                } else {
                    FieldValue::RefList(Vec::new())
                };
                n.fields.insert(fname.to_string(), fv);
            }
            Form::Fitness => {
                let n = st.nodes.get_mut(id).expect("checked");
                let oldd = n.fitness();
                line = wrap_journal_record("field", jinv_field_restore_fitness(id, fname, &oldd));
                n.fields
                    .insert(fname.to_string(), FieldValue::Fitness(Default::default()));
            }
            Form::Single => {
                let n = st.nodes.get_mut(id).expect("checked");
                let prev = n.single(fname);
                line = wrap_journal_record("field", jinv_field_restore_single(id, fname, &prev));
                n.set_single(fname, String::new());
            }
        },
        "add" => {
            let Some(val) = value else {
                return OpResult::fail(EXIT_ERR, Code::Interface, "missing value");
            };
            match form {
                Form::Prose | Form::RefList => {
                    let n = st.nodes.get_mut(id).expect("checked");
                    line = wrap_journal_record("field", jinv_field_pop_last(id, fname));
                    let needs_insert = !matches!(
                        n.fields.get(fname),
                        Some(FieldValue::Prose(_)) | Some(FieldValue::RefList(_))
                    );
                    if needs_insert {
                        let fv = if form == Form::Prose {
                            FieldValue::Prose(Vec::new())
                        } else {
                            FieldValue::RefList(Vec::new())
                        };
                        n.fields.insert(fname.to_string(), fv);
                    }
                    match n.fields.get_mut(fname) {
                        Some(FieldValue::Prose(v)) | Some(FieldValue::RefList(v)) => {
                            v.push(val.to_string())
                        }
                        _ => unreachable!(),
                    }
                }
                Form::Single => {
                    let n = st.nodes.get_mut(id).expect("checked");
                    let prev = n.single(fname);
                    line =
                        wrap_journal_record("field", jinv_field_restore_single(id, fname, &prev));
                    n.set_single(fname, val.to_string());
                }
                Form::Fitness => {
                    return OpResult::fail(
                        EXIT_ERR,
                        Code::Interface,
                        &format!("field {fname} not addable"),
                    );
                }
            }
        }
        "rm" => {
            let Some(raw_idx) = value else {
                return OpResult::fail(EXIT_ERR, Code::Interface, "missing index");
            };
            let idx: i64 = match raw_idx.parse() {
                Ok(v) => v,
                Err(_) => {
                    return OpResult::fail(EXIT_ERR, Code::Interface, "index must be an integer");
                }
            };
            let n = st.nodes.get_mut(id).expect("checked");
            let v: Vec<String> = match n.fields.get(fname) {
                Some(FieldValue::Prose(lines)) | Some(FieldValue::RefList(lines)) => lines.clone(),
                _ => Vec::new(),
            };
            if idx < 1 || idx > v.len() as i64 {
                return OpResult::fail(EXIT_ERR, Code::Interface, "index out of range");
            }
            let removed = v[(idx - 1) as usize].clone();
            line = wrap_journal_record("field", jinv_field_insert_line(id, fname, idx, &removed));
            match n.fields.get_mut(fname) {
                Some(FieldValue::Prose(lines)) | Some(FieldValue::RefList(lines)) => {
                    lines.remove((idx - 1) as usize);
                }
                _ => {}
            }
        }
        _ => {
            return OpResult::fail(EXIT_ERR, Code::Interface, &format!("unknown op {op}"));
        }
    }
    if kind == Kind::G && fname == "fitness_target" && (op == "add" || op == "clear") {
        refresh_goal_structured_fitness(st, id);
    }
    stamp_touch_node(st.nodes.get_mut(id).expect("checked"));
    rederive_artifacts(st);
    let mut r = OpResult::ok();
    r.journal.push(line);
    r
}

pub fn op_evidence(st: &mut State, id: &str, text: &str, eff: &str) -> OpResult {
    op_field(st, id, "evidence", "add", Some(text), eff)
}

pub fn op_link(st: &mut State, from: &str, label: &str, to: &str, eff: &str) -> OpResult {
    if !EDGE_LABELS.contains(&label) {
        return OpResult::fail(EXIT_ERR, Code::Interface, &format!("unknown label {label}"));
    }
    if let Some(msg) = guard_sessions_for_progress_endpoints(st, eff, from, to) {
        return OpResult::fail_diag(EXIT_GUARD, msg);
    }
    if let Some(msg) = crate::invariants::validate_and_push_edge(st, from, label, to, true) {
        return OpResult::fail_diag(EXIT_GUARD, msg);
    }
    rederive_artifacts(st);
    let mut r = OpResult::ok();
    r.journal.push(wrap_journal_record(
        "link",
        jinv_unlink_edge(from, label, to),
    ));
    r
}

pub fn op_unlink(st: &mut State, from: &str, label: &str, to: &str, eff: &str) -> OpResult {
    let t_created = match st
        .edges
        .iter()
        .find(|e| e.from == from && e.label == label && e.to == to)
    {
        None => return OpResult::fail(EXIT_NOTFOUND, Code::Interface, "no such edge"),
        Some(e) => e.t_created.clone(),
    };
    if let Some(msg) = guard_sessions_for_progress_endpoints(st, eff, from, to) {
        return OpResult::fail_diag(EXIT_GUARD, msg);
    }
    let line = wrap_journal_record(
        "unlink",
        jinv_restore_edge(from, label, to, t_created.as_deref()),
    );
    st.edges
        .retain(|e| !(e.from == from && e.label == label && e.to == to));
    if let Some(n) = st.nodes.get_mut(from) {
        stamp_touch_node(n);
    }
    if let Some(n) = st.nodes.get_mut(to) {
        stamp_touch_node(n);
    }
    rederive_artifacts(st);
    let mut r = OpResult::ok();
    r.journal.push(line);
    r
}

pub fn op_fitness(st: &mut State, wid: &str, gid: &str, delta: i64, eff: &str) -> OpResult {
    if !st.nodes.contains_key(wid) {
        return OpResult::fail(EXIT_NOTFOUND, Code::Interface, &format!("missing {wid}"));
    }
    if !st.nodes.contains_key(gid) {
        return OpResult::fail(EXIT_NOTFOUND, Code::Interface, &format!("missing {gid}"));
    }
    if let Some(msg) = terminal_freeze_msg(st.nodes.get(wid).expect("checked")) {
        return OpResult::fail_diag(EXIT_GUARD, msg);
    }
    {
        let w = st.nodes.get(wid).expect("checked");
        if let Some(msg) = session_denial_progress_mutate(w, eff) {
            return OpResult::fail_diag(EXIT_GUARD, msg);
        }
    }
    let w = st.nodes.get_mut(wid).expect("checked");
    if !matches!(w.fields.get("fitness"), Some(FieldValue::Fitness(_))) {
        w.fields.insert(
            "fitness".to_string(),
            FieldValue::Fitness(Default::default()),
        );
    }
    let Some(FieldValue::Fitness(f)) = w.fields.get_mut("fitness") else {
        unreachable!()
    };
    let had_key = f.contains_key(gid);
    let previous = f.get(gid).copied();
    f.insert(gid.to_string(), delta);
    stamp_touch_node(w);
    rederive_artifacts(st);
    let mut r = OpResult::ok();
    r.journal.push(wrap_journal_record(
        "fitness",
        jinv_restore_fitness_key(wid, gid, had_key, previous),
    ));
    r
}

pub fn op_renumber(st: &mut State, old_id: &str, new_id: &str, eff: &str) -> OpResult {
    let old = old_id.trim();
    let new = new_id.trim();
    if new.is_empty() {
        return OpResult::fail(EXIT_ERR, Code::Interface, "bad --to");
    }
    if old == new {
        return OpResult::ok();
    }
    if let Some(ow) = st.nodes.get(old) {
        if ow.kind == Kind::W && ow.status == "progress" {
            if let Some(msg) = session_denial_progress_mutate(ow, eff) {
                return OpResult::fail_diag(EXIT_GUARD, msg);
            }
        }
    }
    if renumber_blocked_by_done_evidence(st, old) {
        return OpResult::fail(
            EXIT_GUARD,
            Code::Invariant,
            "renumber refuses, the id occurs in evidence on a done work item",
        );
    }
    if let Err(msg) = apply_renumber(st, old, new) {
        return OpResult::fail_diag(
            EXIT_ERR,
            Diagnostic::error_details(
                Code::Interface,
                "renumber could not be applied",
                vec![("error".to_string(), msg)],
            ),
        );
    }
    rederive_artifacts(st);
    let mut r = OpResult::ok();
    r.journal.push(wrap_journal_record(
        "renumber",
        jinv_renumber_swap(new, old),
    ));
    r
}

pub fn op_glossary_rename(
    st: &mut State,
    glossary: &mut Option<String>,
    old_raw: &str,
    new_raw: &str,
) -> OpResult {
    let old = old_raw.trim().to_string();
    let new = new_raw.trim().to_string();
    if old.is_empty() || new.is_empty() {
        return OpResult::fail(
            EXIT_ERR,
            Code::Interface,
            "glossary rename requires nonempty terms",
        );
    }
    if old == new {
        return OpResult::fail(
            EXIT_ERR,
            Code::Interface,
            "glossary rename terms are identical",
        );
    }
    let gtext = glossary.as_deref().unwrap_or("");
    let terms = glossary_terms(gtext);
    let mut users: Vec<String> = listnodes(st, Kind::Y, false)
        .iter()
        .filter(|x| x.lines("tags").contains(&old))
        .map(|x| x.id.clone())
        .collect();
    users.sort_by(|a, b| id_cmp(a, b));
    let in_glossary = terms.contains(&old);
    if !in_glossary && users.is_empty() {
        return OpResult::fail(
            EXIT_NOTFOUND,
            Code::Interface,
            &format!("glossary term {old} is absent and unused by discoveries"),
        );
    }
    if terms.contains(&new) {
        return OpResult::fail(
            EXIT_GUARD,
            Code::Invariant,
            &format!("glossary term {new} already exists"),
        );
    }
    let mut changed_in_glossary = false;
    if in_glossary {
        let text = glossary.as_deref().unwrap_or("");
        let (renamed, changed) = glossary_rename_in_text(text, &old, &new);
        if !changed {
            return OpResult::fail(
                EXIT_NOTFOUND,
                Code::Interface,
                &format!("glossary term {old} is absent"),
            );
        }
        *glossary = Some(renamed);
        changed_in_glossary = true;
    }
    let mut snap = JuliaDictStorage::new();
    for xid in &users {
        let x = st.nodes.get(xid).expect("user listed");
        let tags = x.lines("tags");
        snap.insert(
            xid.clone(),
            crate::json_value::JVal::Arr(
                tags.iter()
                    .map(|t| crate::json_value::JVal::Str(t.clone()))
                    .collect(),
            ),
        );
    }
    for xid in &users {
        let x = st.nodes.get_mut(xid).expect("user listed");
        if let Some(FieldValue::RefList(tags)) = x.fields.get_mut("tags") {
            let mut seen: Vec<String> = Vec::new();
            for t in tags.iter() {
                let mapped = if *t == old { new.clone() } else { t.clone() };
                if !seen.contains(&mapped) {
                    seen.push(mapped);
                }
            }
            *tags = seen;
        }
        stamp_touch_node(x);
    }
    rederive_artifacts(st);
    let mut r = OpResult::ok();
    r.journal.push(wrap_journal_record(
        "glossary",
        jinv_glossary_rename_restore(snap, &old, &new, changed_in_glossary),
    ));
    r
}

pub fn op_resume(st: &mut State, id: &str, eff: &str) -> OpResult {
    let Some(w) = st.nodes.get(id) else {
        return OpResult::fail(EXIT_NOTFOUND, Code::Interface, &format!("not found {id}"));
    };
    if w.kind != Kind::W {
        return OpResult::fail(EXIT_ERR, Code::Interface, "not a work item");
    }
    if w.status != "progress" {
        return OpResult::fail(
            EXIT_GUARD,
            Code::Invariant,
            &format!("{id} is not in progress"),
        );
    }
    let line = wrap_journal_record("resume", jinv_session_restore_claim(id, w));
    let w = st.nodes.get_mut(id).expect("checked");
    assign_w_claim_session(w, eff);
    stamp_touch_node(w);
    rederive_artifacts(st);
    let mut r = OpResult::ok();
    r.journal.push(line);
    r
}

pub fn op_handoff(st: &mut State, id: &str, to: Option<&str>, eff: &str) -> OpResult {
    let Some(to_raw) = to else {
        return OpResult::fail(EXIT_ERR, Code::Interface, "missing --to=<session-token>");
    };
    let to_tok = to_raw.trim().to_string();
    if to_tok.is_empty() {
        return OpResult::fail(EXIT_ERR, Code::Interface, "empty --to");
    }
    let Some(w) = st.nodes.get(id) else {
        return OpResult::fail(EXIT_NOTFOUND, Code::Interface, &format!("not found {id}"));
    };
    if w.kind != Kind::W {
        return OpResult::fail(EXIT_ERR, Code::Interface, "not a work item");
    }
    if w.status != "progress" {
        return OpResult::fail(
            EXIT_GUARD,
            Code::Invariant,
            &format!("{id} is not in progress"),
        );
    }
    if !progress_has_session_record(w) {
        return OpResult::fail_diag(
            EXIT_GUARD,
            Diagnostic::error(
                Code::Invariant,
                &format!("no session claim on {id}, adopt the claim before handing off"),
            ),
        );
    }
    if !session_token_matches(w, eff) {
        return OpResult::fail_diag(
            EXIT_GUARD,
            Diagnostic::error(
                Code::Invariant,
                "only the holding session can hand off, adopt the claim first",
            ),
        );
    }
    let line = wrap_journal_record("handoff", jinv_session_restore_claim(id, w));
    let w = st.nodes.get_mut(id).expect("checked");
    assign_w_claim_session(w, &to_tok);
    stamp_touch_node(w);
    rederive_artifacts(st);
    let mut r = OpResult::ok();
    r.journal.push(line);
    r
}

pub fn op_revert(st: &mut State, id: &str, eff: &str) -> OpResult {
    let Some(w) = st.nodes.get(id) else {
        return OpResult::fail(EXIT_NOTFOUND, Code::Interface, &format!("not found {id}"));
    };
    if w.kind != Kind::W {
        return OpResult::fail(EXIT_ERR, Code::Interface, "not a work item");
    }
    if w.status != "progress" {
        return OpResult::fail(
            EXIT_GUARD,
            Code::Invariant,
            &format!("{id} is not in progress"),
        );
    }
    if let Some(msg) = session_denial_progress_release(w, eff) {
        return OpResult::fail_diag(EXIT_GUARD, msg);
    }
    let gs = goal_statuses_jdict(st, w);
    let inv = jinv_set_w_status_with_goals(id, "progress", gs, w);
    let line = wrap_journal_record("revert", inv);
    {
        let w = st.nodes.get_mut(id).expect("checked");
        w.status = "ready".to_string();
        clear_w_session_attrs(w);
    }
    rederive_goals(st, id);
    stamp_touch_node(st.nodes.get_mut(id).expect("checked"));
    rederive_artifacts(st);
    let mut r = OpResult::ok();
    r.journal.push(line);
    r
}

pub fn op_undo(
    st: &mut State,
    journal_path: &Path,
    mut glossary: Option<&mut String>,
    steps_arg: Option<&str>,
    session: &str,
) -> OpResult {
    let meta_ok = journal_path
        .metadata()
        .map(|m| m.is_file() && m.len() > 0)
        .unwrap_or(false);
    if !meta_ok {
        return OpResult::fail_diag(
            EXIT_ERR,
            Diagnostic::error_details(
                Code::System,
                "no journal to undo",
                vec![("path".to_string(), journal_path.display().to_string())],
            ),
        );
    }
    let steps: i64 = match steps_arg {
        Some(v) => match v.parse::<i64>() {
            Ok(n) => n.max(0),
            Err(_) => {
                return OpResult::fail_diag(
                    EXIT_ERR,
                    Diagnostic::error(Code::Interface, "bad --steps, expected an integer"),
                )
            }
        },
        None => 1,
    };
    if steps == 0 {
        return OpResult::ok();
    }
    let (_, recs) = journal_read_nonempty_pairs(journal_path);
    let Some(idxs) = journal_tail_mutation_view(&recs, steps as usize) else {
        let unit = if steps == 1 { "entry" } else { "entries" };
        return OpResult::fail_diag(
            EXIT_ERR,
            Diagnostic::error_details(
                Code::Interface,
                &format!("journal has fewer than {steps} mutation {unit}"),
                vec![("steps".to_string(), steps.to_string())],
            ),
        );
    };
    for i in idxs.iter().rev() {
        let rec = &recs[*i];
        let Some(inv) = rec.get("inv") else {
            return OpResult::fail_diag(
                EXIT_ERR,
                Diagnostic::error(Code::System, "journal record is missing an inverse"),
            );
        };
        if let Some(msg) = journal_apply_inverse(st, inv) {
            return OpResult::fail_diag(EXIT_INVARIANT, msg);
        }
        let is_glossary = inv.get("op").and_then(|v| v.as_str()) == Some("glossary_rename_restore")
            && inv.get("glossary_changed").and_then(|v| v.as_bool()) == Some(true);
        if is_glossary {
            if let (Some(old), Some(new)) = (
                inv.get("old").and_then(|v| v.as_str()),
                inv.get("new").and_then(|v| v.as_str()),
            ) {
                if let Some(gtext) = glossary.as_deref() {
                    let (reversed, gchanged) = glossary_rename_in_text(gtext, new, old);
                    if gchanged {
                        if let Some(g) = glossary.as_deref_mut() {
                            *g = reversed;
                        }
                    }
                }
            }
        }
    }
    crate::api_compat::reconcile_counters(st);
    rederive_artifacts(st);
    let mut r = OpResult::ok();
    let line = stamp_journal_session(&wrap_journal_record("undo", jinv_undo(steps)), session);
    r.journal.push(line);
    r
}
