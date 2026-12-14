#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Code {
    System,
    Interface,
    Invariant,
    Operational,
}

impl Code {
    pub const ALL: [Code; 4] = [
        Code::System,
        Code::Interface,
        Code::Invariant,
        Code::Operational,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Code::System => "SYSTEM",
            Code::Interface => "INTERFACE",
            Code::Invariant => "INVARIANT",
            Code::Operational => "OPERATIONAL",
        }
    }

    pub fn parse(s: &str) -> Option<Code> {
        match s {
            "SYSTEM" => Some(Code::System),
            "INTERFACE" => Some(Code::Interface),
            "INVARIANT" => Some(Code::Invariant),
            "OPERATIONAL" => Some(Code::Operational),
            _ => None,
        }
    }
}

pub const DIAG_FORBIDDEN_CHARS: [char; 3] = [';', ':', '\u{2014}'];

pub fn contains_cli_invocation(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while let Some(pos) = text[i..].find("grove") {
        let start = i + pos;
        let end = start + "grove".len();
        let after_ok = end >= bytes.len() || !bytes[end].is_ascii_alphanumeric();
        let before_ok =
            start == 0 || !(bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'-');
        if after_ok && before_ok {
            let mut j = end;
            while j < bytes.len()
                && (bytes[j] == b'`' || bytes[j] == b'"' || bytes[j].is_ascii_whitespace())
            {
                j += 1;
            }
            let tok_start = j;
            while j < bytes.len()
                && (bytes[j].is_ascii_lowercase() || bytes[j] == b'_' || bytes[j] == b'-')
            {
                j += 1;
            }
            if j > tok_start {
                let token = &text[tok_start..j];
                if crate::cli::COMMAND_NAMES.contains(&token) {
                    return true;
                }
            }
        }
        i = start + 1;
    }
    false
}

pub fn validate_diag_issue(issue: &str) -> Result<(), String> {
    if issue.trim().is_empty() {
        return Err("issue is empty".to_string());
    }
    for c in issue.chars() {
        if DIAG_FORBIDDEN_CHARS.contains(&c) {
            return Err(format!(
                "issue contains forbidden character {:?}",
                c.escape_default().to_string()
            ));
        }
    }
    if contains_cli_invocation(issue) {
        return Err("issue invokes a CLI command".to_string());
    }
    Ok(())
}
