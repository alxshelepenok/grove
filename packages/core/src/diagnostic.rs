use crate::diagnostic_code::{validate_diag_text, Code};
use crate::json_emit::emit_jval;
use crate::json_value::JVal;
use crate::julia_dict::JuliaDictStorage;
use crate::severity::Severity;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub severity: Severity,
    pub code: Code,
    pub text: String,
    pub details: Vec<(String, String)>,
}

impl Diagnostic {
    pub fn new(severity: Severity, code: Code, text: &str) -> Result<Diagnostic, String> {
        Diagnostic::with_details(severity, code, text, Vec::new())
    }

    pub fn with_details(
        severity: Severity,
        code: Code,
        text: &str,
        details: Vec<(String, String)>,
    ) -> Result<Diagnostic, String> {
        validate_diag_text(text)?;
        Ok(Diagnostic {
            severity,
            code,
            text: text.to_string(),
            details,
        })
    }

    pub fn error(code: Code, text: &str) -> Diagnostic {
        Diagnostic::new(Severity::Error, code, text).expect("authored diagnostic text is valid")
    }

    pub fn warning(code: Code, text: &str) -> Diagnostic {
        Diagnostic::new(Severity::Warning, code, text).expect("authored diagnostic text is valid")
    }

    pub fn info(code: Code, text: &str) -> Diagnostic {
        Diagnostic::new(Severity::Info, code, text).expect("authored diagnostic text is valid")
    }

    pub fn error_details(code: Code, text: &str, details: Vec<(String, String)>) -> Diagnostic {
        Diagnostic::with_details(Severity::Error, code, text, details)
            .expect("authored diagnostic text is valid")
    }

    pub fn warning_details(code: Code, text: &str, details: Vec<(String, String)>) -> Diagnostic {
        Diagnostic::with_details(Severity::Warning, code, text, details)
            .expect("authored diagnostic text is valid")
    }

    pub fn info_details(code: Code, text: &str, details: Vec<(String, String)>) -> Diagnostic {
        Diagnostic::with_details(Severity::Info, code, text, details)
            .expect("authored diagnostic text is valid")
    }

    pub fn system_error(text: &str) -> Diagnostic {
        Diagnostic::error(Code::System, text)
    }

    pub fn system_error_details(text: &str, details: Vec<(String, String)>) -> Diagnostic {
        Diagnostic::error_details(Code::System, text, details)
    }

    pub fn system_warning(text: &str) -> Diagnostic {
        Diagnostic::warning(Code::System, text)
    }

    pub fn system_warning_details(text: &str, details: Vec<(String, String)>) -> Diagnostic {
        Diagnostic::warning_details(Code::System, text, details)
    }

    pub fn interface_error(text: &str) -> Diagnostic {
        Diagnostic::error(Code::Interface, text)
    }

    pub fn interface_error_details(text: &str, details: Vec<(String, String)>) -> Diagnostic {
        Diagnostic::error_details(Code::Interface, text, details)
    }

    pub fn invariant_error(text: &str) -> Diagnostic {
        Diagnostic::error(Code::Invariant, text)
    }

    pub fn invariant_error_details(text: &str, details: Vec<(String, String)>) -> Diagnostic {
        Diagnostic::error_details(Code::Invariant, text, details)
    }

    pub fn operational_info(text: &str) -> Diagnostic {
        Diagnostic::info(Code::Operational, text)
    }

    pub fn operational_info_details(text: &str, details: Vec<(String, String)>) -> Diagnostic {
        Diagnostic::info_details(Code::Operational, text, details)
    }

    pub fn operational_warning(text: &str) -> Diagnostic {
        Diagnostic::warning(Code::Operational, text)
    }

    pub fn operational_warning_details(text: &str, details: Vec<(String, String)>) -> Diagnostic {
        Diagnostic::warning_details(Code::Operational, text, details)
    }

    pub fn raw(severity: Severity, code: Code, text: &str) -> Diagnostic {
        Diagnostic {
            severity,
            code,
            text: text.to_string(),
            details: Vec::new(),
        }
    }

    pub fn render(&self) -> String {
        let mut s = format!(
            "{} {} {}",
            self.severity.as_str(),
            self.code.as_str(),
            self.text
        );
        for (k, v) in &self.details {
            s.push_str("\n  ");
            s.push_str(k);
            s.push('=');
            s.push_str(v);
        }
        s
    }

    pub fn to_jval(&self) -> JVal {
        let mut obj = JuliaDictStorage::from_pairs(vec![
            (
                "severity".to_string(),
                JVal::Str(self.severity.as_str().to_string()),
            ),
            (
                "code".to_string(),
                JVal::Str(self.code.as_str().to_string()),
            ),
            ("text".to_string(), JVal::Str(self.text.clone())),
        ]);
        if !self.details.is_empty() {
            let pairs = self
                .details
                .iter()
                .map(|(k, v)| (k.clone(), JVal::Str(v.clone())))
                .collect();
            obj.insert(
                "details".to_string(),
                JVal::Obj(JuliaDictStorage::from_pairs(pairs)),
            );
        }
        JVal::Obj(obj)
    }

    pub fn to_json(&self) -> String {
        emit_jval(&self.to_jval())
    }
}
