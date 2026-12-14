use crate::diagnostic_code::{validate_diag_issue, Code};
use crate::json_emit::emit_jval;
use crate::json_value::JVal;
use crate::julia_dict::JuliaDictStorage;
use crate::severity::Severity;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub severity: Severity,
    pub code: Code,
    pub issue: String,
    pub details: Vec<(String, String)>,
}

impl Diagnostic {
    pub fn new(severity: Severity, code: Code, issue: &str) -> Result<Diagnostic, String> {
        Diagnostic::with_details(severity, code, issue, Vec::new())
    }

    pub fn with_details(
        severity: Severity,
        code: Code,
        issue: &str,
        details: Vec<(String, String)>,
    ) -> Result<Diagnostic, String> {
        validate_diag_issue(issue)?;
        Ok(Diagnostic {
            severity,
            code,
            issue: issue.to_string(),
            details,
        })
    }

    pub fn error(code: Code, issue: &str) -> Diagnostic {
        Diagnostic::new(Severity::Error, code, issue).expect("authored diagnostic issue is valid")
    }

    pub fn warning(code: Code, issue: &str) -> Diagnostic {
        Diagnostic::new(Severity::Warning, code, issue).expect("authored diagnostic issue is valid")
    }

    pub fn info(code: Code, issue: &str) -> Diagnostic {
        Diagnostic::new(Severity::Info, code, issue).expect("authored diagnostic issue is valid")
    }

    pub fn error_details(code: Code, issue: &str, details: Vec<(String, String)>) -> Diagnostic {
        Diagnostic::with_details(Severity::Error, code, issue, details)
            .expect("authored diagnostic issue is valid")
    }

    pub fn warning_details(code: Code, issue: &str, details: Vec<(String, String)>) -> Diagnostic {
        Diagnostic::with_details(Severity::Warning, code, issue, details)
            .expect("authored diagnostic issue is valid")
    }

    pub fn info_details(code: Code, issue: &str, details: Vec<(String, String)>) -> Diagnostic {
        Diagnostic::with_details(Severity::Info, code, issue, details)
            .expect("authored diagnostic issue is valid")
    }

    pub fn system_error(issue: &str) -> Diagnostic {
        Diagnostic::error(Code::System, issue)
    }

    pub fn system_error_details(issue: &str, details: Vec<(String, String)>) -> Diagnostic {
        Diagnostic::error_details(Code::System, issue, details)
    }

    pub fn system_warning(issue: &str) -> Diagnostic {
        Diagnostic::warning(Code::System, issue)
    }

    pub fn system_warning_details(issue: &str, details: Vec<(String, String)>) -> Diagnostic {
        Diagnostic::warning_details(Code::System, issue, details)
    }

    pub fn interface_error(issue: &str) -> Diagnostic {
        Diagnostic::error(Code::Interface, issue)
    }

    pub fn interface_error_details(issue: &str, details: Vec<(String, String)>) -> Diagnostic {
        Diagnostic::error_details(Code::Interface, issue, details)
    }

    pub fn invariant_error(issue: &str) -> Diagnostic {
        Diagnostic::error(Code::Invariant, issue)
    }

    pub fn invariant_error_details(issue: &str, details: Vec<(String, String)>) -> Diagnostic {
        Diagnostic::error_details(Code::Invariant, issue, details)
    }

    pub fn operational_info(issue: &str) -> Diagnostic {
        Diagnostic::info(Code::Operational, issue)
    }

    pub fn operational_info_details(issue: &str, details: Vec<(String, String)>) -> Diagnostic {
        Diagnostic::info_details(Code::Operational, issue, details)
    }

    pub fn operational_warning(issue: &str) -> Diagnostic {
        Diagnostic::warning(Code::Operational, issue)
    }

    pub fn operational_warning_details(issue: &str, details: Vec<(String, String)>) -> Diagnostic {
        Diagnostic::warning_details(Code::Operational, issue, details)
    }

    pub fn raw(severity: Severity, code: Code, issue: &str) -> Diagnostic {
        Diagnostic {
            severity,
            code,
            issue: issue.to_string(),
            details: Vec::new(),
        }
    }

    pub fn render(&self) -> String {
        let mut s = format!(
            "{} {} {}",
            self.severity.as_str(),
            self.code.as_str(),
            self.issue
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
            ("issue".to_string(), JVal::Str(self.issue.clone())),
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
        let mut output = String::from("{\"severity\":");
        output.push_str(&emit_jval(&JVal::Str(self.severity.as_str().to_string())));
        output.push_str(",\"code\":");
        output.push_str(&emit_jval(&JVal::Str(self.code.as_str().to_string())));
        output.push_str(",\"issue\":");
        output.push_str(&emit_jval(&JVal::Str(self.issue.clone())));
        if !self.details.is_empty() {
            output.push_str(",\"details\":{");
            for (index, (key, value)) in self.details.iter().enumerate() {
                if index > 0 {
                    output.push(',');
                }
                output.push_str(&emit_jval(&JVal::Str(key.clone())));
                output.push(':');
                output.push_str(&emit_jval(&JVal::Str(value.clone())));
            }
            output.push('}');
        }
        output.push('}');
        output
    }
}
