use crate::diagnostic::Diagnostic;
use crate::node_record::NodeRecord;
use crate::times::{parse_rfc3339_utc_second, unix_now};
use sha2::{Digest, Sha256};

pub const SESSION_DISPLAY_STALE_AFTER_HOURS: i64 = 24;

pub fn progress_has_session_record_record(w: &NodeRecord) -> bool {
    match w.data.attrs.get("session") {
        Some(v) => !v.trim().is_empty(),
        None => false,
    }
}

pub fn session_token_matches_record(w: &NodeRecord, eff: &str) -> bool {
    if !progress_has_session_record_record(w) {
        return false;
    }
    w.data.attrs.get("session").map(|s| s.trim()) == Some(eff.trim())
}

pub fn session_claim_age_stale_record(w: &NodeRecord) -> bool {
    session_claim_age_stale_at_record(w, unix_now())
}

pub fn session_claim_age_stale_at_record(w: &NodeRecord, now_unix: i64) -> bool {
    let sa = w.attr("session_at");
    let ts = match parse_rfc3339_utc_second(&sa) {
        Some(ts) => ts,
        None => return false,
    };
    now_unix - ts > SESSION_DISPLAY_STALE_AFTER_HOURS * 3600
}

pub fn progress_session_display_stale_record(w: &NodeRecord, eff: &str) -> bool {
    if w.status != "progress" {
        return false;
    }
    if !progress_has_session_record_record(w) {
        return true;
    }
    if !session_token_matches_record(w, eff) {
        return true;
    }
    session_claim_age_stale_record(w)
}

pub fn session_release_denied_message_record(w: &NodeRecord) -> Diagnostic {
    Diagnostic::invariant_error_details(
        &format!(
            "cannot release {}, the token differs and the claim is fresh (under {}h)",
            w.id, SESSION_DISPLAY_STALE_AFTER_HOURS
        ),
        vec![(
            "recover".to_string(),
            "pass the owning GROVE_SESSION or --session, adopt the claim, or wait".to_string(),
        )],
    )
}

pub fn session_mutate_denied_message_record(w: &NodeRecord) -> Diagnostic {
    Diagnostic::invariant_error(&format!(
        "{} is progress and owned by another session, adopt the claim or coordinate a handoff",
        w.id
    ))
}

pub fn session_denial_progress_mutate_record(w: &NodeRecord, eff: &str) -> Option<Diagnostic> {
    if w.kind.as_str() != "w" {
        return None;
    }
    if w.status != "progress" {
        return None;
    }
    if !progress_has_session_record_record(w) {
        return None;
    }
    if session_token_matches_record(w, eff) {
        return None;
    }
    Some(session_mutate_denied_message_record(w))
}

pub fn session_denial_progress_release_record(w: &NodeRecord, eff: &str) -> Option<Diagnostic> {
    if w.kind.as_str() != "w" {
        return None;
    }
    if w.status != "progress" {
        return None;
    }
    if !progress_has_session_record_record(w) {
        return None;
    }
    if session_token_matches_record(w, eff) {
        return None;
    }
    if session_claim_age_stale_record(w) {
        return None;
    }
    Some(session_release_denied_message_record(w))
}

pub fn host_slug_for_session() -> String {
    for k in ["COMPUTERNAME", "HOSTNAME", "HOST"] {
        if let Ok(v) = std::env::var(k) {
            let v = v.trim();
            if !v.is_empty() {
                return v.to_lowercase();
            }
        }
    }
    "host".to_string()
}

fn sha256_hex16(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut s = String::with_capacity(16);
    for b in &digest[..8] {
        s.push_str(&format!("{:02x}", b));
    }
    s
}

pub fn derive_default_session_token(root: &str) -> String {
    let abs = std::path::absolute(root).unwrap_or_else(|_| std::path::PathBuf::from(root));
    let rp = abs.to_string_lossy().replace('\\', "/").to_lowercase();
    let dig = sha256_hex16(rp.as_bytes());
    format!("{}:{}", host_slug_for_session(), dig)
}

pub fn effective_session_token(root: &str, kw_session: Option<&str>) -> String {
    if let Some(t) = kw_session {
        let t = t.trim();
        if !t.is_empty() {
            return t.to_string();
        }
    }
    if let Ok(env) = std::env::var("GROVE_SESSION") {
        let env = env.trim();
        if !env.is_empty() {
            return env.to_string();
        }
    }
    derive_default_session_token(root)
}
