use crate::graph_read::{GraphRead, NodeRead};
use crate::ids::id_cmp;
use crate::kind::Kind;

pub const EDGE_LABELS: [&str; 9] = [
    "blocks",
    "causes",
    "implements",
    "asks",
    "tests",
    "supersedes",
    "targets",
    "produces",
    "distills",
];

pub const W_TYPES: [&str; 4] = ["feature", "refactor", "bug", "spike"];

pub const CYNEFIN: [&str; 4] = ["clear", "complicated", "complex", "chaotic"];

pub fn status_set(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::G => &["unverified", "partial", "verified", "declined"],
        Kind::W => &[
            "proposed", "ready", "progress", "done", "rejected", "archived",
        ],
        Kind::D => &["proposed", "accepted", "rejected", "superseded"],
        Kind::Q => &["open", "deferred", "answered", "dropped"],
        Kind::B => &[
            "proposed",
            "testing",
            "validated",
            "invalidated_acceptable",
            "invalidated_blocking",
        ],
        Kind::T => &["open", "done"],
        Kind::Y => &["proposed", "active", "stale", "superseded"],
        Kind::A => &["present"],
    }
}

pub fn is_terminal(kind: Kind, status: &str) -> bool {
    match kind {
        Kind::W => matches!(status, "done" | "rejected" | "archived"),
        Kind::G => matches!(status, "verified" | "declined"),
        Kind::D => matches!(status, "accepted" | "rejected" | "superseded"),
        Kind::Q => matches!(status, "answered" | "deferred" | "dropped"),
        Kind::B => matches!(status, "invalidated_acceptable" | "invalidated_blocking"),
        Kind::T => status == "done",
        Kind::Y => status == "superseded",
        Kind::A => false,
    }
}

pub fn clears_blocks_predecessor(n: &impl NodeRead) -> bool {
    if n.kind() == Kind::G {
        n.status() == "verified"
    } else if n.kind() == Kind::B {
        matches!(
            n.status(),
            "validated" | "invalidated_acceptable" | "invalidated_blocking"
        )
    } else {
        is_terminal(n.kind(), n.status())
    }
}

pub fn idfamily(id: &str) -> char {
    id.chars().next().unwrap_or('\0')
}

pub fn getnode<'a, G: GraphRead>(st: &'a G, id: &str) -> Option<&'a G::Node> {
    st.nodes().get(id)
}

pub fn listnodes<G: GraphRead>(st: &G, kind: Kind, include_archived: bool) -> Vec<&G::Node> {
    let mut out: Vec<&G::Node> = st
        .nodes()
        .values()
        .filter(|n| n.kind() == kind && (include_archived || !n.archived()))
        .collect();
    out.sort_by(|a, b| id_cmp(a.id(), b.id()));
    out
}

pub fn out_edges<'a, G: GraphRead>(
    st: &'a G,
    id: &'a str,
    label: &'a str,
) -> impl Iterator<Item = &'a crate::Edge> {
    st.edges()
        .iter()
        .filter(move |e| e.from == id && e.label == label)
}

pub fn in_edges<'a, G: GraphRead>(
    st: &'a G,
    id: &'a str,
    label: &'a str,
) -> impl Iterator<Item = &'a crate::Edge> {
    st.edges()
        .iter()
        .filter(move |e| e.to == id && e.label == label)
}

pub fn prose_field_nonempty(lines: &[String]) -> bool {
    lines.iter().any(|s| !s.trim().is_empty())
}
