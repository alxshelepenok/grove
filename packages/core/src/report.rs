use crate::api_compat::{
    alignment_triggers, progress_has_session_record, progress_session_display_stale,
    session_claim_age_stale, session_token_matches,
};
use crate::cli::{eff_token, load};
use crate::command_result::CommandValue;
use crate::diagnostic_code::Code;
use crate::dor::{dor, dor_breakdown};
use crate::execution_context::CommandContext;
use crate::field::{field_form, field_order, FieldValue, Form};
use crate::json_number::julia_float_repr;
use crate::json_parse::{parse_json, Json};
use crate::json_value::JVal;
use crate::julia_dict::JuliaDictStorage;
use crate::kind::Kind;
use crate::ops::{kw_get, usage_fail, OpResult, EXIT_ERR, EXIT_NOTFOUND};
use crate::session::SESSION_DISPLAY_STALE_AFTER_HOURS;
use crate::status::listnodes;
use crate::{GraphRead, NodeProjection, NodeRead};
use std::path::Path;

fn julia_dict_copy(pairs: impl Iterator<Item = (String, JVal)>) -> JuliaDictStorage<JVal> {
    let mut stage1 = JuliaDictStorage::new();
    for (k, v) in pairs {
        stage1.insert(k, v);
    }
    let mut stage2 = JuliaDictStorage::with_sizehint(stage1.len());
    for (k, v) in stage1.iter_pairs() {
        stage2.insert(k.clone(), v.clone());
    }
    stage2
}

fn command_data(entries: JuliaDictStorage<JVal>) -> CommandValue {
    CommandValue::dictionary(
        entries
            .iter_pairs()
            .filter(|(key, _)| key.as_str() != "command")
            .map(|(key, value)| (key.clone(), CommandValue::from_jval(value)))
            .collect(),
    )
}

fn json_field_value(kind: Kind, fname: &str, v: &FieldValue) -> JVal {
    match (field_form(kind, fname), v) {
        (Some(Form::Prose), FieldValue::Prose(lines))
        | (Some(Form::RefList), FieldValue::RefList(lines)) => {
            JVal::Arr(lines.iter().map(|s| JVal::Str(s.clone())).collect())
        }
        (Some(Form::Single), FieldValue::Single(s)) => JVal::Str(s.clone()),
        (Some(Form::Fitness), FieldValue::Fitness(m)) => JVal::Obj(julia_dict_copy(
            m.iter().map(|(k, d)| (k.clone(), JVal::Int(*d))),
        )),
        _ => match v {
            FieldValue::Prose(lines) | FieldValue::RefList(lines) => {
                JVal::Arr(lines.iter().map(|s| JVal::Str(s.clone())).collect())
            }
            FieldValue::Single(s) => JVal::Str(s.clone()),
            FieldValue::Fitness(m) => JVal::Obj(julia_dict_copy(
                m.iter().map(|(k, d)| (k.clone(), JVal::Int(*d))),
            )),
        },
    }
}

pub fn json_node_snapshot(node: &impl NodeProjection) -> JuliaDictStorage<JVal> {
    let n = node.node_record();
    let mut fields = JuliaDictStorage::new();
    for fname in field_order(n.kind) {
        let Some(v) = n.data.fields.get(*fname) else {
            continue;
        };
        fields.insert(fname.to_string(), json_field_value(n.kind, fname, v));
    }
    let attrs = julia_dict_copy(
        n.data
            .attrs
            .iter()
            .map(|(k, v)| (k.clone(), JVal::Str(v.clone()))),
    );
    let mut record = JuliaDictStorage::from_pairs(vec![
        ("kind".to_string(), JVal::Str(n.kind.as_str().to_string())),
        ("id".to_string(), JVal::Str(n.id.clone())),
        ("title".to_string(), JVal::Str(n.title.clone())),
        ("status".to_string(), JVal::Str(n.status.clone())),
        ("archived".to_string(), JVal::Bool(n.archived)),
        ("attrs".to_string(), JVal::Obj(attrs)),
        ("fields".to_string(), JVal::Obj(fields)),
    ]);
    if let Some(t) = &n.wtype {
        record.insert("type".to_string(), JVal::Str(t.clone()));
    }
    if let Some(c) = &n.cynefin {
        record.insert("cynefin".to_string(), JVal::Str(c.clone()));
    }
    JuliaDictStorage::from_pairs(vec![
        ("command".to_string(), JVal::Str("show".to_string())),
        ("record".to_string(), JVal::Obj(record)),
    ])
}

pub fn cmd_deps(ctx: &impl CommandContext, pos: &[String], _kw: &[(String, String)]) -> OpResult {
    if pos.is_empty() {
        return OpResult::fail(EXIT_ERR, Code::Interface, "deps requires a node id");
    }
    let st = match load(ctx, true) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let pred = crate::algebra::deps(&st, &pos[0]);
    OpResult::ok().with_data(CommandValue::dictionary(vec![
        ("id".to_string(), CommandValue::String(pos[0].clone())),
        ("predecessors".to_string(), CommandValue::strings(pred)),
    ]))
}

pub fn cmd_impact(ctx: &impl CommandContext, pos: &[String], _kw: &[(String, String)]) -> OpResult {
    if pos.is_empty() {
        return OpResult::fail(EXIT_ERR, Code::Interface, "impact requires a node id");
    }
    let st = match load(ctx, true) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let succ = crate::algebra::impact(&st, &pos[0]);
    OpResult::ok().with_data(CommandValue::dictionary(vec![
        ("id".to_string(), CommandValue::String(pos[0].clone())),
        ("successors".to_string(), CommandValue::strings(succ)),
    ]))
}

pub fn cmd_path(ctx: &impl CommandContext, _pos: &[String], _kw: &[(String, String)]) -> OpResult {
    let st = match load(ctx, true) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let chain = crate::algebra::critical_path(&st);
    OpResult::ok().with_data(CommandValue::dictionary(vec![(
        "chain".to_string(),
        CommandValue::strings(chain),
    )]))
}

pub fn cmd_triage(
    ctx: &impl CommandContext,
    _pos: &[String],
    _kw: &[(String, String)],
) -> OpResult {
    let st = match load(ctx, true) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let rows = crate::algebra::triage_rows(&st);
    let values = rows
        .into_iter()
        .map(|row| {
            CommandValue::dictionary(vec![
                ("work".to_string(), CommandValue::String(row.w)),
                ("title".to_string(), CommandValue::String(row.title)),
                ("coverage".to_string(), CommandValue::Float(row.cov)),
                ("declared".to_string(), CommandValue::Bool(row.declared)),
                (
                    "uncertainty".to_string(),
                    CommandValue::Integer(row.uncertainty),
                ),
                ("fragile".to_string(), CommandValue::Bool(row.fragile)),
                (
                    "suggestion".to_string(),
                    CommandValue::String(row.suggestion),
                ),
            ])
        })
        .collect();
    OpResult::ok().with_data(CommandValue::dictionary(vec![(
        "rows".to_string(),
        CommandValue::List(values),
    )]))
}

pub fn cmd_dor(ctx: &impl CommandContext, pos: &[String], _kw: &[(String, String)]) -> OpResult {
    if pos.is_empty() {
        return OpResult::fail(EXIT_ERR, Code::Interface, "dor requires a work id");
    }
    let st = match load(ctx, true) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let Some(n) = st.nodes.get(&pos[0]) else {
        return OpResult::fail(
            EXIT_NOTFOUND,
            Code::Interface,
            &format!("not found {}", pos[0]),
        );
    };
    let conjuncts = dor_breakdown(&st, n, false)
        .into_iter()
        .map(|(label, ok, detail)| {
            CommandValue::dictionary(vec![
                ("label".to_string(), CommandValue::String(label)),
                ("ok".to_string(), CommandValue::Bool(ok)),
                ("detail".to_string(), CommandValue::String(detail)),
            ])
        })
        .collect();
    OpResult::ok().with_data(CommandValue::dictionary(vec![
        ("work".to_string(), CommandValue::String(n.id.clone())),
        ("conjuncts".to_string(), CommandValue::List(conjuncts)),
        ("ready".to_string(), CommandValue::Bool(dor(&st, n, false))),
    ]))
}

pub fn cmd_show(ctx: &impl CommandContext, pos: &[String], _kw: &[(String, String)]) -> OpResult {
    if pos.is_empty() {
        return OpResult::fail(EXIT_ERR, Code::Interface, "show requires a node id");
    }
    let st = match load(ctx, true) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let Some(n) = st.nodes.get(&pos[0]) else {
        return OpResult::fail(
            EXIT_NOTFOUND,
            Code::Interface,
            &format!("not found {}", pos[0]),
        );
    };
    OpResult::ok().with_data(command_data(json_node_snapshot(n)))
}

pub fn cmd_list(ctx: &impl CommandContext, pos: &[String], kw: &[(String, String)]) -> OpResult {
    if pos.is_empty() {
        return usage_fail("list", "usage: grove list <kind>");
    }
    let kind: Option<Kind> = pos[0].parse().ok();
    let st = match load(ctx, true) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let rows: Vec<_> = match kind {
        Some(k) => listnodes(&st, k, false),
        None => Vec::new(),
    };
    let fstatus = kw_get(kw, "status").unwrap_or("");
    let fcynefin = kw_get(kw, "cynefin").unwrap_or("");
    let outrows = rows
        .into_iter()
        .filter(|node| {
            (fstatus.is_empty() || node.status == fstatus)
                && (fcynefin.is_empty() || node.cynefin.as_deref() == Some(fcynefin))
        })
        .map(|node| {
            let mut row = vec![
                ("id".to_string(), CommandValue::String(node.id.clone())),
                (
                    "status".to_string(),
                    CommandValue::String(node.status.clone()),
                ),
                (
                    "title".to_string(),
                    CommandValue::String(node.title.clone()),
                ),
            ];
            if let Some(cynefin) = &node.cynefin {
                row.push(("cynefin".to_string(), CommandValue::String(cynefin.clone())));
            }
            CommandValue::dictionary(row)
        })
        .collect();
    let mut data = vec![
        ("kind".to_string(), CommandValue::String(pos[0].clone())),
        ("rows".to_string(), CommandValue::List(outrows)),
    ];
    if !fstatus.is_empty() {
        data.push((
            "filter_status".to_string(),
            CommandValue::String(fstatus.to_string()),
        ));
    }
    if !fcynefin.is_empty() {
        data.push((
            "filter_cynefin".to_string(),
            CommandValue::String(fcynefin.to_string()),
        ));
    }
    OpResult::ok().with_data(CommandValue::dictionary(data))
}

fn status_line2(node: &impl NodeProjection, tok: &str, eff: &str) -> String {
    let w = node.node_record();
    if tok.is_empty() {
        return "  (no session on record, I11 broken, adopt the claim or re-claim progress)"
            .to_string();
    }
    let flag = if session_token_matches(&w, eff) {
        ""
    } else {
        "  [!= this session]"
    };
    let age = if session_claim_age_stale(&w) {
        format!("  (claimed >{}h ago)", SESSION_DISPLAY_STALE_AFTER_HOURS)
    } else {
        String::new()
    };
    format!("  session={}{}{}", tok, flag, age)
}

pub fn cmd_status(ctx: &impl CommandContext, _pos: &[String], kw: &[(String, String)]) -> OpResult {
    let st = match load(ctx, true) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let eff = eff_token(ctx, kw);
    let mut prog: Vec<_> = listnodes(&st, Kind::W, false)
        .into_iter()
        .filter(|w| w.status == "progress")
        .collect();
    prog.sort_by(|a, b| a.id.cmp(&b.id));
    let items = prog
        .iter()
        .map(|&w| {
            let tok = if progress_has_session_record(w) {
                w.attr("session")
            } else {
                String::new()
            };
            let stale = progress_session_display_stale(w, &eff);
            let line2 = status_line2(w, &tok, &eff);
            let opts = if stale {
                "resume, revert, or handoff the claim".to_string()
            } else {
                String::new()
            };
            CommandValue::dictionary(vec![
                ("id".to_string(), CommandValue::String(w.id.clone())),
                ("title".to_string(), CommandValue::String(w.title.clone())),
                ("session".to_string(), CommandValue::String(tok)),
                ("stale_for_agent".to_string(), CommandValue::Bool(stale)),
                ("session_detail".to_string(), CommandValue::String(line2)),
                ("options_hint".to_string(), CommandValue::String(opts)),
            ])
        })
        .collect();
    let alignment = alignment_triggers(&st);
    let inv = crate::invariants::check_all(&st);
    let findings = inv
        .iter()
        .map(|diagnostic| CommandValue::from_jval(&diagnostic.to_jval()))
        .collect();
    OpResult::ok().with_data(CommandValue::dictionary(vec![
        ("progress".to_string(), CommandValue::List(items)),
        (
            "alignment_triggers".to_string(),
            CommandValue::strings(alignment),
        ),
        (
            "invariants".to_string(),
            CommandValue::dictionary(vec![
                ("ok".to_string(), CommandValue::Bool(inv.is_empty())),
                ("findings".to_string(), CommandValue::List(findings)),
            ]),
        ),
    ]))
}

struct LogRow {
    date: String,
    order_key: String,
    source: String,
    action: String,
    subject: Vec<(String, CommandValue)>,
    details: Vec<(String, CommandValue)>,
}

impl LogRow {
    fn command_value(self) -> CommandValue {
        CommandValue::dictionary(vec![
            ("date".to_string(), CommandValue::String(self.date)),
            ("source".to_string(), CommandValue::String(self.source)),
            ("action".to_string(), CommandValue::String(self.action)),
            (
                "subject".to_string(),
                CommandValue::dictionary(self.subject),
            ),
            (
                "details".to_string(),
                CommandValue::dictionary(self.details),
            ),
        ])
    }
}

fn log_ts(node: &impl NodeRead, key: &str) -> String {
    node.attr(key).trim().to_string()
}

fn json_value_strings(x: &Json, acc: &mut Vec<String>) {
    match x {
        Json::Obj(pairs) => {
            for (_, v) in pairs {
                json_value_strings(v, acc);
            }
        }
        Json::Arr(items) => {
            for v in items {
                json_value_strings(v, acc);
            }
        }
        Json::Str(s) => acc.push(s.trim().to_string()),
        Json::Int(i) => acc.push(i.to_string()),
        Json::Float(f) => acc.push(julia_float_repr(*f)),
        Json::Bool(b) => acc.push(if *b { "true" } else { "false" }.to_string()),
        Json::Null => {}
    }
}

fn journal_inv_mentions_id(inv: &Json, needle: &str) -> bool {
    let mut acc = Vec::new();
    json_value_strings(inv, &mut acc);
    let n = needle.trim();
    acc.iter().any(|x| x == n)
}

fn journal_file_mentions_id(journal_path: &Path, needle: &str) -> bool {
    if !journal_path.is_file() {
        return false;
    }
    let Ok(text) = std::fs::read_to_string(journal_path) else {
        return false;
    };
    for line in text.lines() {
        let s = line.trim();
        if s.is_empty() {
            continue;
        }
        let Ok(rec) = parse_json(s) else {
            continue;
        };
        if !matches!(rec, Json::Obj(_)) {
            continue;
        }
        let Some(inv) = rec.get("inv") else {
            continue;
        };
        if !matches!(inv, Json::Obj(_)) {
            continue;
        }
        if journal_inv_mentions_id(inv, needle) {
            return true;
        }
    }
    false
}

fn json_interp_string(v: &Json) -> String {
    match v {
        Json::Str(s) => s.clone(),
        Json::Int(i) => i.to_string(),
        Json::Float(f) => julia_float_repr(*f),
        Json::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        other => crate::json_emit::emit_jval(&json_to_jval(other)),
    }
}

fn json_to_jval(v: &Json) -> JVal {
    match v {
        Json::Null => JVal::Null,
        Json::Bool(b) => JVal::Bool(*b),
        Json::Int(i) => JVal::Int(*i),
        Json::Float(f) => JVal::Float(*f),
        Json::Str(s) => JVal::Str(s.clone()),
        Json::Arr(items) => JVal::Arr(items.iter().map(json_to_jval).collect()),
        Json::Obj(pairs) => JVal::Obj(JuliaDictStorage::from_pairs(
            pairs
                .iter()
                .map(|(k, v)| (k.clone(), json_to_jval(v)))
                .collect(),
        )),
    }
}

fn append_journal_timeline(rows: &mut Vec<LogRow>, journal_path: &Path, filt: Option<&str>) {
    if !journal_path.is_file() {
        return;
    }
    let Ok(text) = std::fs::read_to_string(journal_path) else {
        return;
    };
    let mut li: i64 = 0;
    for line in text.lines() {
        let s = line.trim();
        if s.is_empty() {
            continue;
        }
        let Ok(rec) = parse_json(s) else {
            continue;
        };
        if !matches!(rec, Json::Obj(_)) {
            continue;
        }
        let Some(inv) = rec.get("inv") else {
            continue;
        };
        if !matches!(inv, Json::Obj(_)) {
            continue;
        }
        if let Some(f) = filt {
            if !journal_inv_mentions_id(inv, f) {
                continue;
            }
        }
        li += 1;
        let cmd = match rec.get("cmd") {
            Some(Json::Str(s)) => s.clone(),
            _ => "?".to_string(),
        };
        let ts = match rec.get("ts") {
            Some(Json::Str(s)) if !s.trim().is_empty() => s.trim().to_string(),
            _ => "1980-01-01T00:00:00Z".to_string(),
        };
        let invop = match inv.get("op") {
            Some(Json::Str(s)) => s.clone(),
            _ => String::new(),
        };
        let mut subject = Vec::new();
        for k in ["id", "wid", "from", "to", "gid", "goal"] {
            let Some(v) = inv.get(k) else {
                continue;
            };
            if matches!(v, Json::Null) {
                continue;
            }
            subject.push((k.to_string(), CommandValue::String(json_interp_string(v))));
        }
        rows.push(LogRow {
            date: ts,
            order_key: format!("journal {:09}", li),
            source: "journal".to_string(),
            action: cmd,
            subject,
            details: vec![("inverse_operation".to_string(), CommandValue::String(invop))],
        });
    }
}

fn log_timeline(
    st: &impl GraphRead,
    idfilt: Option<&str>,
    limit: i64,
    journal_path: &Path,
) -> Vec<LogRow> {
    let mut rows = Vec::new();
    let filt = idfilt.map(|s| s.trim().to_string());
    for n in st.nodes().values() {
        if let Some(f) = &filt {
            if n.id() != f {
                continue;
            }
        }
        let mut tc = log_ts(n, "t_created");
        let mut tu = log_ts(n, "t_updated");
        if tc.is_empty() && tu.is_empty() {
            continue;
        }
        if tc.is_empty() {
            tc = tu.clone();
        }
        if tu.is_empty() {
            tu = tc.clone();
        }
        let ttl = if n.title().is_empty() {
            "(no title)"
        } else {
            n.title()
        };
        rows.push(LogRow {
            date: tc.clone(),
            order_key: format!("{} {} tc", n.kind().as_str(), n.id()),
            source: "node".to_string(),
            action: "created".to_string(),
            subject: vec![
                (
                    "kind".to_string(),
                    CommandValue::String(n.kind().as_str().to_string()),
                ),
                ("id".to_string(), CommandValue::String(n.id().to_string())),
            ],
            details: vec![
                ("title".to_string(), CommandValue::String(ttl.to_string())),
                (
                    "status".to_string(),
                    CommandValue::String(n.status().to_string()),
                ),
            ],
        });
        if tu != tc {
            rows.push(LogRow {
                date: tu.clone(),
                order_key: format!("{} {} tu", n.kind().as_str(), n.id()),
                source: "node".to_string(),
                action: "updated".to_string(),
                subject: vec![
                    (
                        "kind".to_string(),
                        CommandValue::String(n.kind().as_str().to_string()),
                    ),
                    ("id".to_string(), CommandValue::String(n.id().to_string())),
                ],
                details: vec![
                    ("title".to_string(), CommandValue::String(ttl.to_string())),
                    (
                        "status".to_string(),
                        CommandValue::String(n.status().to_string()),
                    ),
                ],
            });
        }
    }
    for e in st.edges() {
        if let Some(f) = &filt {
            if f != &e.from && f != &e.to {
                continue;
            }
        }
        let ts = e.t_created.as_deref().unwrap_or("").trim().to_string();
        if ts.is_empty() {
            continue;
        }
        rows.push(LogRow {
            date: ts.clone(),
            order_key: format!("edge {} {} {}", e.from, e.label, e.to),
            source: "edge".to_string(),
            action: "created".to_string(),
            subject: vec![
                ("from".to_string(), CommandValue::String(e.from.clone())),
                ("label".to_string(), CommandValue::String(e.label.clone())),
                ("to".to_string(), CommandValue::String(e.to.clone())),
            ],
            details: Vec::new(),
        });
    }
    append_journal_timeline(&mut rows, journal_path, filt.as_deref());
    rows.sort_by(|a, b| (&b.date, &b.order_key).cmp(&(&a.date, &a.order_key)));
    if limit > 0 && rows.len() as i64 > limit {
        rows.truncate(limit as usize);
    }
    rows
}

pub fn cmd_log(ctx: &impl CommandContext, pos: &[String], kw: &[(String, String)]) -> OpResult {
    let st = match load(ctx, true) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let mut lfilt: Option<String> = None;
    if !pos.is_empty() {
        let id0 = &pos[0];
        let jp = ctx.journalpath();
        let mut ok =
            st.nodes.contains_key(id0) || st.edges.iter().any(|e| &e.from == id0 || &e.to == id0);
        if !ok && journal_file_mentions_id(&jp, id0) {
            ok = true;
        }
        if !ok {
            return OpResult::fail(EXIT_NOTFOUND, Code::Interface, &format!("not found {id0}"));
        }
        lfilt = Some(id0.clone());
    }
    let lim: i64 = if let Some(v) = kw_get(kw, "limit") {
        match v.parse::<i64>() {
            Ok(x) => x,
            Err(_) => {
                return OpResult::fail(EXIT_ERR, Code::Interface, "bad --limit (expected integer)")
            }
        }
    } else {
        200
    };
    let rows = log_timeline(&st, lfilt.as_deref(), lim, &ctx.journalpath());
    let rows = rows.into_iter().map(LogRow::command_value).collect();
    let mut data = vec![
        ("limit".to_string(), CommandValue::Integer(lim)),
        ("rows".to_string(), CommandValue::List(rows)),
    ];
    if let Some(filter) = lfilt {
        data.push(("id_filter".to_string(), CommandValue::String(filter)));
    }
    OpResult::ok().with_data(CommandValue::dictionary(data))
}
