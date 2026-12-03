use crate::decay::{dashboard_decay_count_view, discovery_decay_errors_view};
use crate::diagnostic::Diagnostic;
use crate::execution_context::CommandContext;
use crate::graph_read::NodeRead;
use crate::ids::{next_allocated_id, reconcile_allocation, record_allocated_id};
use crate::json_value::JVal;
use crate::julia_dict::JuliaDictStorage;
use crate::kind::Kind;
use crate::lockdiff::{lock_structural_diff_payload_view, print_lock_structural_diff_view};
use crate::node::Node;
use crate::serialize::{serialize_node_view, serialize_view, serialize_view_body};
use crate::session::{
    progress_has_session_record_record, progress_session_display_stale_record,
    session_claim_age_stale_at_record, session_claim_age_stale_record,
    session_denial_progress_mutate_record, session_denial_progress_release_record,
    session_mutate_denied_message_record, session_release_denied_message_record,
    session_token_matches_record,
};
use crate::state::State;
use crate::times::{stamp_new_node_fields, stamp_touch_node_fields};

pub fn serialize_body(state: &State) -> String {
    serialize_view_body(&state.to_view())
}

pub fn serialize(state: &State) -> String {
    serialize_view(&state.to_view())
}

pub fn serialize_node_string(node: &Node) -> String {
    serialize_node_view(&node.to_record())
}

pub fn stamp_new_node(node: &mut Node) {
    stamp_new_node_fields(&mut node.attrs)
}

pub fn stamp_touch_node(node: &mut Node) {
    stamp_touch_node_fields(&mut node.attrs)
}

pub fn assign_w_claim_session(node: &mut Node, token: &str) {
    node.attrs
        .insert("session".to_string(), token.trim().to_string());
    node.attrs
        .insert("session_at".to_string(), crate::times::utc_stamp_second());
}

pub fn clear_w_session_attrs(node: &mut Node) {
    node.attrs.remove("session");
    node.attrs.remove("session_at");
}

pub fn new_node(kind: Kind, id: String) -> Node {
    Node::new(kind, id)
}

pub fn next_id(state: &mut State, kind: Kind) -> String {
    let mut allocation = state.identity_allocation();
    let id = next_allocated_id(&mut allocation, kind);
    state.apply_identity_allocation(allocation);
    id
}

pub fn record_id(state: &mut State, id: &str) {
    let mut allocation = state.identity_allocation();
    record_allocated_id(&mut allocation, id);
    state.apply_identity_allocation(allocation);
}

pub fn reconcile_counters(state: &mut State) {
    let mut allocation = state.identity_allocation();
    reconcile_allocation(&mut allocation, &state.graph_topology());
    state.apply_identity_allocation(allocation);
}

pub fn work_significant_when_done(
    state: &impl crate::GraphRead,
    work: &impl crate::NodeRead,
) -> bool {
    if work.kind() != Kind::W || work.status() != "done" {
        return false;
    }
    for decision_id in crate::algebra::implements_of(state, work) {
        if let Some(decision) = state.nodes().get(&decision_id) {
            if decision.kind() == Kind::D && decision.status() == "accepted" {
                return true;
            }
        }
    }
    if work.wtype() == Some("refactor") {
        return true;
    }
    if work.wtype() == Some("spike") {
        if work.cynefin() == Some("complex") {
            return true;
        }
        return state
            .edges()
            .iter()
            .any(|edge| edge.label == "produces" && edge.from == work.id());
    }
    false
}

pub fn alignment_triggers(state: &State) -> Vec<String> {
    let mut output = Vec::new();
    for question in crate::status::listnodes(state, Kind::Q, false) {
        if question.cynefin.as_deref() == Some("chaotic") {
            output.push(format!(
                "chaotic cynefin: {} ({}) status={}",
                question.id, question.title, question.status
            ));
        }
    }
    for assumption in crate::status::listnodes(state, Kind::B, false) {
        if assumption.status == "invalidated_blocking" {
            output.push(format!(
                "blocked assumption: {} ({}) invalidated_blocking",
                assumption.id, assumption.title
            ));
        }
    }
    for work in crate::status::listnodes(state, Kind::W, false) {
        if work.status == "done" && work_significant_when_done(state, work) {
            output.push(format!(
                "significant done work: {} ({}) type={} cynefin={}",
                work.id,
                work.title,
                work.wtype.as_deref().unwrap_or("nothing"),
                work.cynefin.as_deref().unwrap_or("nothing")
            ));
        }
    }
    for goal in crate::status::listnodes(state, Kind::G, false) {
        if goal.status == "verified" {
            output.push(format!("verified goal: {} ({})", goal.id, goal.title));
        }
    }
    for goal in crate::status::listnodes(state, Kind::G, false) {
        let kind = crate::fitness::goal_structured_kind(goal);
        if kind.is_none() || kind == Some("manual") {
            continue;
        }
        let target_text = goal.single("fitness_target").trim().to_string();
        let target = match crate::fitness::parse_nonneg_int(&target_text) {
            Some(value) if value > 0 => value,
            _ => continue,
        };
        let total = crate::fitness::aggregate_fitness_delta(state, &goal.id);
        if total < target && goal.status == "verified" {
            output.push(format!(
                "verified goal below target: {} ({}) total={} target={}",
                goal.id, goal.title, total, target
            ));
        }
    }
    if crate::dor::ready(state).is_empty() {
        let open_question = crate::status::listnodes(state, Kind::Q, false)
            .iter()
            .any(|question| question.status == "open");
        let active_assumption = crate::status::listnodes(state, Kind::B, false)
            .iter()
            .any(|assumption| assumption.status == "proposed" || assumption.status == "testing");
        if open_question || active_assumption {
            output.push(
                "idle: no ready work but open question(s) or active assumption benchmarking exist"
                    .to_string(),
            );
        }
    }
    output.sort();
    output
}

pub fn discovery_decay_errors(
    state: &State,
    root: &str,
    glossary_path: &std::path::Path,
) -> Vec<crate::Diagnostic> {
    discovery_decay_errors_view(&state.to_view(), root, glossary_path)
}

pub fn dashboard_decay_count(context: &impl CommandContext, state: &State) -> i64 {
    dashboard_decay_count_view(context, &state.to_view())
}

pub fn progress_has_session_record(node: &impl crate::NodeRead) -> bool {
    progress_has_session_record_record(&node.record())
}

pub fn session_token_matches(node: &impl crate::NodeRead, effective: &str) -> bool {
    session_token_matches_record(&node.record(), effective)
}

pub fn session_claim_age_stale(node: &impl crate::NodeRead) -> bool {
    session_claim_age_stale_record(&node.record())
}

pub fn session_claim_age_stale_at(node: &impl crate::NodeRead, now_unix: i64) -> bool {
    session_claim_age_stale_at_record(&node.record(), now_unix)
}

pub fn progress_session_display_stale(node: &impl crate::NodeRead, effective: &str) -> bool {
    progress_session_display_stale_record(&node.record(), effective)
}

pub fn session_release_denied_message(node: &impl crate::NodeRead) -> Diagnostic {
    session_release_denied_message_record(&node.record())
}

pub fn session_mutate_denied_message(node: &impl crate::NodeRead) -> Diagnostic {
    session_mutate_denied_message_record(&node.record())
}

pub fn session_denial_progress_mutate(
    node: &impl crate::NodeRead,
    effective: &str,
) -> Option<Diagnostic> {
    session_denial_progress_mutate_record(&node.record(), effective)
}

pub fn session_denial_progress_release(
    node: &impl crate::NodeRead,
    effective: &str,
) -> Option<Diagnostic> {
    session_denial_progress_release_record(&node.record(), effective)
}

pub fn print_lock_structural_diff(
    reference_label: &str,
    reference: &State,
    worktree: &State,
) -> String {
    print_lock_structural_diff_view(reference_label, &reference.to_view(), &worktree.to_view())
}

pub fn lock_structural_diff_payload(reference: &State, worktree: &State) -> JuliaDictStorage<JVal> {
    lock_structural_diff_payload_view(&reference.to_view(), &worktree.to_view())
}
