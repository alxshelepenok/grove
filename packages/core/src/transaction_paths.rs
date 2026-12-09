use crate::transaction::ManagedCandidate;
use crate::transaction_context::TransactionContext;
use std::path::PathBuf;

pub(crate) const NAMES: [&str; 4] = ["state.lock", "index.md", "journal.log", "glossary.md"];
pub(crate) const ABSENT_HASH: &str = "-";

pub(crate) fn tx_dir(ctx: &impl TransactionContext) -> PathBuf {
    ctx.devdir().join("transaction")
}

pub(crate) fn cleanup_marker(ctx: &impl TransactionContext) -> PathBuf {
    ctx.devdir().join("transaction-cleanup")
}

pub(crate) fn manifest_path(ctx: &impl TransactionContext) -> PathBuf {
    tx_dir(ctx).join("manifest")
}

pub(crate) fn phase_path(ctx: &impl TransactionContext) -> PathBuf {
    tx_dir(ctx).join("phase")
}

pub(crate) fn candidate_path(ctx: &impl TransactionContext, name: &str) -> PathBuf {
    tx_dir(ctx).join(format!("candidate-{name}"))
}

pub(crate) fn backup_path(ctx: &impl TransactionContext, name: &str) -> PathBuf {
    tx_dir(ctx).join(format!("backup-{name}"))
}

pub(crate) fn replacement_path(ctx: &impl TransactionContext, prefix: &str, name: &str) -> PathBuf {
    ctx.devdir().join(format!(".transaction-{prefix}-{name}"))
}

pub(crate) fn hash_or_absent(bytes: Option<&[u8]>) -> String {
    bytes
        .map(crate::checksum::checksum_bytes)
        .unwrap_or_else(|| ABSENT_HASH.to_string())
}

pub(crate) fn parse_bool(value: &str) -> Option<bool> {
    match value {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

pub(crate) fn parse_hash(value: &str) -> Option<Option<String>> {
    if value == ABSENT_HASH {
        return Some(None);
    }
    if value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        Some(Some(value.to_string()))
    } else {
        None
    }
}

pub(crate) fn encode_manifest(candidate: &ManagedCandidate, before: &ManagedCandidate) -> String {
    let mut output = String::new();
    for name in NAMES {
        let included = candidate.get(name).is_some();
        let existed = before.get(name).is_some();
        let candidate_hash = hash_or_absent(candidate.get(name));
        let backup_hash = hash_or_absent(before.get(name));
        output.push_str(&format!(
            "{name}\t{included}\t{existed}\t{candidate_hash}\t{backup_hash}\n"
        ));
    }
    output
}
