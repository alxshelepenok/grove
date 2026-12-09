use crate::archive::{
    distill_linked_da_ids, distill_null_attested, exclusive_archive_ids, goal_reference_sets,
};
use crate::cli::{journal_session_token, json_cli_out, load, persist_journal};
use crate::command_result::CommandValue;
use crate::diagnostic::Diagnostic;
use crate::diagnostic_code::Code;
use crate::execution_context::CommandContext;
use crate::journal::{stamp_journal_session, wrap_journal_record, JOURNAL_DISTILL_OP};
use crate::json_value::JVal;
use crate::julia_dict::JuliaDictStorage;
use crate::kind::Kind;
use crate::ops::{kw_get, usage_fail, OpResult, EXIT_ERR, EXIT_GUARD, EXIT_NOTFOUND};
use crate::StateProjection;
use std::collections::BTreeSet;

pub fn distill_skeleton(id: &str) -> String {
    format!(
        "create a discovery from {id} with a title, at least one glossary tag, and a surface path or why prose"
    )
}

pub fn distill_candidates(
    state: &impl StateProjection,
    pool: &BTreeSet<String>,
) -> Vec<(String, String, String)> {
    let st = state.state_view();
    let mut out = Vec::new();
    for id in pool {
        let Some(n) = st.records.get(id) else {
            continue;
        };
        if n.archived {
            continue;
        }
        let ok = (n.kind == Kind::B && n.status == "validated")
            || (n.kind == Kind::Q && n.status == "answered")
            || (n.kind == Kind::D && n.status == "accepted");
        if !ok {
            continue;
        }
        out.push((id.clone(), n.kind.as_str().to_string(), n.title.clone()));
    }
    out
}

pub fn cmd_distill(ctx: &impl CommandContext, pos: &[String], kw: &[(String, String)]) -> OpResult {
    if pos.is_empty() {
        return usage_fail("distill", "usage: grove distill <G-NN> [--null]");
    }
    let gid = &pos[0];
    let st = match load(ctx, true) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let Some(g) = st.nodes.get(gid) else {
        return OpResult::fail_diag(
            EXIT_NOTFOUND,
            Diagnostic::error(Code::Interface, &format!("not found {gid}")),
        );
    };
    if g.kind != Kind::G {
        return OpResult::fail_diag(
            EXIT_ERR,
            Diagnostic::error(Code::Interface, &format!("{gid} is not a goal")),
        );
    }
    if g.status != "verified" {
        return OpResult::fail_diag(
            EXIT_GUARD,
            Diagnostic::error(
                Code::Invariant,
                &format!("{gid} is {}, distillation happens at verified", g.status),
            ),
        );
    }
    let mass = exclusive_archive_ids(&st, gid);
    let linked = distill_linked_da_ids(&st, &mass);
    let attested = distill_null_attested(&ctx.journalpath(), gid);
    if kw_get(kw, "null").is_some() {
        let jr = wrap_journal_record(
            "distill",
            JuliaDictStorage::from_pairs(vec![
                ("op".to_string(), JVal::Str(JOURNAL_DISTILL_OP.to_string())),
                ("goal".to_string(), JVal::Str(gid.clone())),
                ("empty".to_string(), JVal::Bool(true)),
            ]),
        );
        let outcome = match persist_journal(
            ctx,
            "distill",
            &[stamp_journal_session(&jr, &journal_session_token(ctx, kw))],
        ) {
            Ok(value) => value,
            Err(failure) => return OpResult::fail_transaction(failure),
        };
        let mut r = OpResult::ok();
        r.diags.extend_from_slice(outcome.diagnostics());
        if !ctx.quiet() {
            r.push_info(
                Code::Operational,
                &format!("null-distill attested for {gid}"),
            );
        }
        r.data = Some(Box::new(CommandValue::dictionary(vec![
            ("goal".to_string(), CommandValue::String(gid.clone())),
            ("null".to_string(), CommandValue::Bool(true)),
            ("empty".to_string(), CommandValue::Bool(true)),
        ])));
        if ctx.json() {
            r.out = json_cli_out(JuliaDictStorage::from_pairs(vec![
                ("command".to_string(), JVal::Str("distill".to_string())),
                ("goal".to_string(), JVal::Str(gid.clone())),
                ("null".to_string(), JVal::Bool(true)),
                ("empty".to_string(), JVal::Bool(true)),
            ]));
        }
        return r;
    }
    let mut pool = mass;
    if pool.len() == 1 && pool.contains(gid) {
        let refs = goal_reference_sets(&st);
        pool = refs
            .iter()
            .filter(|(_, rs)| rs.contains(gid))
            .map(|(id, _)| id.clone())
            .collect();
    }
    let cands = distill_candidates(&st, &pool);
    let met = !linked.is_empty() || attested;
    let candidates = cands
        .iter()
        .map(|(id, kind, title)| {
            CommandValue::dictionary(vec![
                ("id".to_string(), CommandValue::String(id.clone())),
                ("kind".to_string(), CommandValue::String(kind.clone())),
                ("title".to_string(), CommandValue::String(title.clone())),
                (
                    "skeleton".to_string(),
                    CommandValue::String(distill_skeleton(id)),
                ),
            ])
        })
        .collect();
    let mut result = OpResult::ok().with_data(CommandValue::dictionary(vec![
        ("goal".to_string(), CommandValue::String(gid.clone())),
        ("precondition_met".to_string(), CommandValue::Bool(met)),
        (
            "linked_das".to_string(),
            CommandValue::strings(linked.clone()),
        ),
        ("null_attested".to_string(), CommandValue::Bool(attested)),
        ("candidates".to_string(), CommandValue::List(candidates)),
    ]));
    if ctx.json() {
        let candidate_values = cands
            .iter()
            .map(|(id, kind, title)| {
                JVal::Obj(JuliaDictStorage::from_pairs(vec![
                    ("id".to_string(), JVal::Str(id.clone())),
                    ("kind".to_string(), JVal::Str(kind.clone())),
                    ("title".to_string(), JVal::Str(title.clone())),
                    ("skeleton".to_string(), JVal::Str(distill_skeleton(id))),
                ]))
            })
            .collect();
        result.out = json_cli_out(JuliaDictStorage::from_pairs(vec![
            ("command".to_string(), JVal::Str("distill".to_string())),
            ("goal".to_string(), JVal::Str(gid.clone())),
            ("precondition_met".to_string(), JVal::Bool(met)),
            (
                "linked_discoveries".to_string(),
                JVal::Arr(linked.iter().cloned().map(JVal::Str).collect()),
            ),
            ("null_attested".to_string(), JVal::Bool(attested)),
            ("candidates".to_string(), JVal::Arr(candidate_values)),
        ]));
        return result;
    }

    let title = if g.title.is_empty() {
        String::new()
    } else {
        format!(" ({})", g.title)
    };
    result
        .out
        .push_str(&format!("distillation worksheet for {gid}{title}\n"));
    if met {
        let how = if linked.is_empty() {
            "null-distill attested".to_string()
        } else {
            format!("linked Discovery: {}", linked.join(", "))
        };
        result
            .out
            .push_str(&format!("archive precondition: met ({how})\n"));
    } else {
        result.out.push_str(&format!(
            "archive precondition not met, archiving {gid} refuses until a discovery is linked or a null-distillation attestation exists\n"
        ));
    }
    if cands.is_empty() {
        result
            .out
            .push_str("no validated B / answered Q / accepted D in the goal's mass\n");
    } else {
        result.out.push_str("candidates:\n");
        for (id, kind, title) in &cands {
            let label = match kind.as_str() {
                "b" => "validated B",
                "q" => "answered Q",
                _ => "accepted D",
            };
            result.out.push_str(&format!("- {id} ({label}): {title}\n"));
            result
                .out
                .push_str(&format!("    {}\n", distill_skeleton(id)));
        }
    }
    result.out.push_str(&format!(
        "nothing worth distilling, attest a null distillation for {gid}\n"
    ));
    result
}
