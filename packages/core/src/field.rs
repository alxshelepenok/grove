use crate::kind::Kind;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    Prose,
    RefList,
    Single,
    Fitness,
}

pub fn field_form(kind: Kind, key: &str) -> Option<Form> {
    use Form::{Fitness, Prose, RefList, Single};
    use Kind::{A, B, D, G, Q, T, W, Y};
    Some(match (kind, key) {
        (W | D | Q | B | G | T | Y, "tags") => RefList,
        (W, "goals") => RefList,
        (W, "theme") => Single,
        (W, "fitness") => Fitness,
        (W, "surface") => RefList,
        (
            W,
            "ac" | "hypothesis" | "repro" | "exit" | "evidence_strategy" | "evidence" | "plan"
            | "why",
        ) => Prose,
        (D, "context" | "options" | "decision" | "consequences" | "validation") => Prose,
        (Q, "why" | "hypothesis" | "exit" | "log" | "outcome") => Prose,
        (B, "vm" | "threshold" | "result") => Prose,
        (G, "area") => Single,
        (G, "notes") => Prose,
        (G, "fitness_target" | "fitness_current") => Single,
        (T, "notes") => Prose,
        (Y, "surface") => RefList,
        (Y, "invariant" | "why" | "skill_updates" | "glossary_updates" | "revalidation") => Prose,
        (A, "surface") => RefList,
        _ => return None,
    })
}

pub fn field_order(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::W => &[
            "goals",
            "theme",
            "fitness",
            "tags",
            "surface",
            "ac",
            "hypothesis",
            "repro",
            "exit",
            "evidence_strategy",
            "evidence",
            "plan",
            "why",
        ],
        Kind::D => &[
            "tags",
            "context",
            "options",
            "decision",
            "consequences",
            "validation",
        ],
        Kind::Q => &["tags", "why", "hypothesis", "exit", "log", "outcome"],
        Kind::B => &["tags", "vm", "threshold", "result"],
        Kind::G => &["area", "tags", "fitness_target", "fitness_current", "notes"],
        Kind::T => &["tags", "notes"],
        Kind::Y => &[
            "tags",
            "surface",
            "invariant",
            "why",
            "skill_updates",
            "glossary_updates",
            "revalidation",
        ],
        Kind::A => &["surface"],
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FieldValue {
    Prose(Vec<String>),
    RefList(Vec<String>),
    Single(String),
    Fitness(BTreeMap<String, i64>),
}
