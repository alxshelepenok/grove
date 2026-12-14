use crate::diagnostic::Diagnostic;
use crate::execution_context::CommandContext;
use crate::kind::Kind;
use crate::state_view::StateView;
use std::path::{Path, PathBuf};

pub fn discovery_decay_errors_view(st: &StateView, root: &str, gpath: &Path) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    let xs: Vec<_> = st
        .records
        .values()
        .filter(|x| x.status == "proposed" || x.status == "active")
        .filter(|x| x.kind == Kind::Y && !x.archived)
        .collect();
    if xs.is_empty() {
        return out;
    }
    let gtext = std::fs::read_to_string(gpath).unwrap_or_default();
    let terms = crate::renumber::glossary_terms(&gtext);
    for x in xs {
        if x.data.fields.contains_key("surface") {
            for p in x.lines("surface") {
                let pth: PathBuf = if Path::new(&p).is_absolute() {
                    PathBuf::from(&p)
                } else {
                    Path::new(root).join(&p)
                };
                if !pth.exists() {
                    out.push(Diagnostic::invariant_error_details(
                        &format!("{} has a dead surface path", x.id),
                        vec![("path".to_string(), p.clone())],
                    ));
                }
            }
        }
        for e in &st.topology.edges {
            if !(e.label == "distills" && e.from == x.id) {
                continue;
            }
            let Some(dst) = st.records.get(&e.to) else {
                continue;
            };
            if dst.archived {
                continue;
            }
            let rotted = (dst.kind == Kind::D && dst.status == "superseded")
                || (dst.kind == Kind::B
                    && matches!(
                        dst.status.as_str(),
                        "invalidated_acceptable" | "invalidated_blocking"
                    ));
            if rotted {
                out.push(Diagnostic::invariant_error_details(
                    &format!("{} has a rotted origin ({})", x.id, dst.id),
                    vec![
                        ("origin".to_string(), dst.id.clone()),
                        ("status".to_string(), dst.status.clone()),
                    ],
                ));
            }
        }
        for t in x.lines("tags") {
            if !terms.contains(&t) {
                out.push(Diagnostic::invariant_error_details(
                    &format!("{} lost a glossary term ({t})", x.id),
                    vec![("term".to_string(), t.clone())],
                ));
            }
        }
    }
    out
}

pub fn dashboard_decay_count_view(ctx: &impl CommandContext, st: &StateView) -> i64 {
    let any_y = st
        .records
        .values()
        .filter(|node| node.kind == Kind::Y && !node.archived)
        .any(|x| x.status == "proposed" || x.status == "active");
    if !any_y {
        return 0;
    }
    let errs = discovery_decay_errors_view(st, ctx.root(), &ctx.glossarypath());
    let mut ids = std::collections::BTreeSet::new();
    for e in &errs {
        let toks: Vec<&str> = e.issue.split(' ').filter(|s| !s.is_empty()).collect();
        if !toks.is_empty() {
            ids.insert(toks[0].to_string());
        }
    }
    ids.len() as i64
}
