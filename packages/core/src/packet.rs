use crate::algebra::{
    asks_of, backward_cone, bchain, contraction_order, critical_path, forward_cone, goal_fragility,
    goals_of, impact, implements_of, relevant_discoveries,
};
use crate::cli::load;
use crate::command_result::CommandValue;
use crate::diagnostic::Diagnostic;
use crate::diagnostic_code::Code;
use crate::dor::{dor, dor_breakdown, ready};
use crate::execution_context::CommandContext;
use crate::ids::id_cmp;
use crate::kind::Kind;
use crate::node::Node;
use crate::ops::complete_op_result;
use crate::ops::{kw_get, usage_fail, OpResult, EXIT_ERR, EXIT_NOTFOUND};
use crate::state::State;
use std::collections::BTreeSet;

fn optional_string(value: &Option<String>) -> CommandValue {
    value.as_ref().map_or(CommandValue::Null, |value| {
        CommandValue::String(value.clone())
    })
}

fn strings(values: Vec<String>) -> CommandValue {
    CommandValue::List(values.into_iter().map(CommandValue::String).collect())
}

fn node_summary(node: &Node) -> CommandValue {
    CommandValue::dictionary(vec![
        ("id".to_string(), CommandValue::String(node.id.clone())),
        (
            "title".to_string(),
            CommandValue::String(node.title.clone()),
        ),
        (
            "status".to_string(),
            CommandValue::String(node.status.clone()),
        ),
    ])
}

fn decision_value(node: &Node) -> CommandValue {
    CommandValue::dictionary(vec![
        ("id".to_string(), CommandValue::String(node.id.clone())),
        (
            "title".to_string(),
            CommandValue::String(node.title.clone()),
        ),
        (
            "status".to_string(),
            CommandValue::String(node.status.clone()),
        ),
        ("context".to_string(), strings(node.lines("context"))),
        ("options".to_string(), strings(node.lines("options"))),
        ("decision".to_string(), strings(node.lines("decision"))),
        (
            "consequences".to_string(),
            strings(node.lines("consequences")),
        ),
        ("validation".to_string(), strings(node.lines("validation"))),
    ])
}

fn assumption_value(node: &Node) -> CommandValue {
    CommandValue::dictionary(vec![
        ("id".to_string(), CommandValue::String(node.id.clone())),
        (
            "title".to_string(),
            CommandValue::String(node.title.clone()),
        ),
        (
            "status".to_string(),
            CommandValue::String(node.status.clone()),
        ),
        ("cynefin".to_string(), optional_string(&node.cynefin)),
        ("validation_method".to_string(), strings(node.lines("vm"))),
        ("threshold".to_string(), strings(node.lines("threshold"))),
        ("result".to_string(), strings(node.lines("result"))),
    ])
}

fn question_value(node: &Node) -> CommandValue {
    CommandValue::dictionary(vec![
        ("id".to_string(), CommandValue::String(node.id.clone())),
        (
            "title".to_string(),
            CommandValue::String(node.title.clone()),
        ),
        (
            "status".to_string(),
            CommandValue::String(node.status.clone()),
        ),
        ("cynefin".to_string(), optional_string(&node.cynefin)),
        ("outcome".to_string(), strings(node.lines("outcome"))),
    ])
}

pub fn packet(st: &State, w: &Node) -> CommandValue {
    let decisions = implements_of(st, w)
        .into_iter()
        .filter_map(|id| st.nodes.get(&id))
        .map(decision_value)
        .collect();
    let assumptions = bchain(st, w)
        .into_iter()
        .filter_map(|id| st.nodes.get(&id))
        .map(assumption_value)
        .collect();
    let questions = asks_of(st, w)
        .into_iter()
        .filter_map(|id| st.nodes.get(&id))
        .map(question_value)
        .collect();
    let readiness = dor_breakdown(st, w, false)
        .into_iter()
        .map(|(label, ok, detail)| {
            CommandValue::dictionary(vec![
                ("label".to_string(), CommandValue::String(label)),
                ("ok".to_string(), CommandValue::Bool(ok)),
                ("detail".to_string(), CommandValue::String(detail)),
            ])
        })
        .collect();
    let fitness = w
        .fitness()
        .into_iter()
        .map(|(goal, delta)| (goal, CommandValue::Integer(delta)))
        .collect();

    CommandValue::dictionary(vec![
        (
            "work".to_string(),
            CommandValue::dictionary(vec![
                ("id".to_string(), CommandValue::String(w.id.clone())),
                ("title".to_string(), CommandValue::String(w.title.clone())),
                ("type".to_string(), optional_string(&w.wtype)),
                ("status".to_string(), CommandValue::String(w.status.clone())),
                ("cynefin".to_string(), optional_string(&w.cynefin)),
            ]),
        ),
        ("goals".to_string(), strings(goals_of(w))),
        ("fitness".to_string(), CommandValue::Dictionary(fitness)),
        ("rationale".to_string(), strings(w.lines("why"))),
        ("repro".to_string(), strings(w.lines("repro"))),
        ("hypothesis".to_string(), strings(w.lines("hypothesis"))),
        ("exit".to_string(), strings(w.lines("exit"))),
        ("acceptance".to_string(), strings(w.lines("ac"))),
        (
            "evidence_strategy".to_string(),
            strings(w.lines("evidence_strategy")),
        ),
        ("plan".to_string(), strings(w.lines("plan"))),
        ("evidence".to_string(), strings(w.lines("evidence"))),
        (
            "linked_decisions".to_string(),
            CommandValue::List(decisions),
        ),
        (
            "dependencies".to_string(),
            CommandValue::dictionary(vec![
                ("assumptions".to_string(), CommandValue::List(assumptions)),
                ("questions".to_string(), CommandValue::List(questions)),
            ]),
        ),
        (
            "readiness".to_string(),
            CommandValue::dictionary(vec![
                ("conjuncts".to_string(), CommandValue::List(readiness)),
                ("ready".to_string(), CommandValue::Bool(dor(st, w, false))),
            ]),
        ),
    ])
}

pub fn packet_cone(st: &State, w: &Node, depth: usize, maxcount: usize) -> CommandValue {
    let back = backward_cone(st, &w.id, depth, maxcount);
    let fwd = forward_cone(st, &w.id, depth, maxcount);
    let summaries = |ids: &[String]| {
        CommandValue::List(
            ids.iter()
                .filter_map(|id| st.nodes.get(id))
                .map(node_summary)
                .collect(),
        )
    };
    let discoveries = relevant_discoveries(st, w, &back.ids, maxcount);
    let fragility = goal_fragility(st, w)
        .into_iter()
        .map(|(goal, paths)| {
            CommandValue::dictionary(vec![
                ("goal".to_string(), CommandValue::String(goal)),
                ("paths".to_string(), CommandValue::Integer(paths)),
            ])
        })
        .collect();

    CommandValue::dictionary(vec![
        ("backward".to_string(), summaries(&back.ids)),
        (
            "order".to_string(),
            strings(contraction_order(st, &back.ids)),
        ),
        ("forward".to_string(), summaries(&fwd.ids)),
        (
            "truncated".to_string(),
            CommandValue::Bool(back.truncated || fwd.truncated),
        ),
        ("depth".to_string(), CommandValue::Integer(depth as i64)),
        ("max".to_string(), CommandValue::Integer(maxcount as i64)),
        ("fragility".to_string(), CommandValue::List(fragility)),
        ("relevant_discoveries".to_string(), summaries(&discoveries)),
    ])
}

fn with_cone(mut data: CommandValue, cone: CommandValue) -> CommandValue {
    if let CommandValue::Dictionary(entries) = &mut data {
        entries.push(("cone".to_string(), cone));
    }
    data
}

pub fn cmd_ready(ctx: &impl CommandContext, _pos: &[String], _kw: &[(String, String)]) -> OpResult {
    let st = match load(ctx, true) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let cp: BTreeSet<String> = critical_path(&st).into_iter().collect();
    let mut rs: Vec<(i64, i64, &Node)> = ready(&st)
        .into_iter()
        .map(|w| {
            (
                if cp.contains(&w.id) { 0 } else { 1 },
                -(impact(&st, &w.id).len() as i64),
                w,
            )
        })
        .collect();
    rs.sort_by(|a, b| {
        (a.0, a.1)
            .cmp(&(b.0, b.1))
            .then_with(|| id_cmp(&a.2.id, &b.2.id))
    });
    let items = rs
        .into_iter()
        .map(|(_, _, work)| {
            CommandValue::dictionary(vec![
                ("id".to_string(), CommandValue::String(work.id.clone())),
                (
                    "title".to_string(),
                    CommandValue::String(work.title.clone()),
                ),
                (
                    "critical".to_string(),
                    CommandValue::Bool(cp.contains(&work.id)),
                ),
            ])
        })
        .collect();
    complete_op_result(
        "ready",
        ctx.json(),
        OpResult::ok().with_data(CommandValue::dictionary(vec![(
            "items".to_string(),
            CommandValue::List(items),
        )])),
    )
}

pub fn cmd_next(ctx: &impl CommandContext, _pos: &[String], _kw: &[(String, String)]) -> OpResult {
    let st = match load(ctx, true) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let rs = ready(&st);
    if rs.is_empty() {
        let mut result = OpResult::ok();
        result.data = Some(Box::new(CommandValue::Null));
        result
            .diags
            .push(Diagnostic::info(Code::Operational, "no ready work items"));
        return complete_op_result("next", ctx.json(), result);
    }
    let cp: BTreeSet<String> = critical_path(&st).into_iter().collect();
    let pick = match rs.iter().find(|w| cp.contains(&w.id)) {
        Some(w) => *w,
        None => rs[0],
    };
    complete_op_result(
        "next",
        ctx.json(),
        OpResult::ok().with_data(packet(&st, pick)),
    )
}

pub fn cmd_packet(ctx: &impl CommandContext, pos: &[String], kw: &[(String, String)]) -> OpResult {
    if pos.is_empty() {
        return usage_fail("packet", "usage: grove packet <W-NN>");
    }
    let mut depth = 4usize;
    let mut maxcount = 50usize;
    if let Some(raw) = kw_get(kw, "cone-depth") {
        let v: i64 = match raw.parse() {
            Ok(v) => v,
            Err(_) => {
                return OpResult::fail(
                    EXIT_ERR,
                    Code::Interface,
                    "bad --cone-depth (expected integer)",
                );
            }
        };
        if v < 1 {
            return OpResult::fail(EXIT_ERR, Code::Interface, "--cone-depth must be ≥ 1");
        }
        depth = v as usize;
    }
    if let Some(raw) = kw_get(kw, "cone-max") {
        let v: i64 = match raw.parse() {
            Ok(v) => v,
            Err(_) => {
                return OpResult::fail(
                    EXIT_ERR,
                    Code::Interface,
                    "bad --cone-max (expected integer)",
                );
            }
        };
        if v < 1 {
            return OpResult::fail(EXIT_ERR, Code::Interface, "--cone-max must be ≥ 1");
        }
        maxcount = v as usize;
    }
    let st = match load(ctx, true) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let Some(n) = st.nodes.get(&pos[0]) else {
        return OpResult::fail(EXIT_NOTFOUND, Code::Interface, "not found");
    };
    if n.kind != Kind::W {
        return OpResult::fail(EXIT_ERR, Code::Interface, "not a work item");
    }
    let data = if kw_get(kw, "cone").is_some() {
        with_cone(packet(&st, n), packet_cone(&st, n, depth, maxcount))
    } else {
        packet(&st, n)
    };
    complete_op_result("packet", ctx.json(), OpResult::ok().with_data(data))
}
