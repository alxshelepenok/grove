use crate::cli::json_cli_out;
use crate::diagnostic::Diagnostic;
use crate::diagnostic_code::Code;
use crate::execution_context::CommandContext;
use crate::json_value::JVal;
use crate::julia_dict::JuliaDictStorage;
use crate::ops::{OpResult, EXIT_ERR, EXIT_INVARIANT, EXIT_OK};
use crate::transaction::ManagedCandidate;
use crate::validators::{
    validate_current_state, ValidationReport, ValidatorResult, ValidatorStatus,
};

fn status_name(status: ValidatorStatus) -> &'static str {
    match status {
        ValidatorStatus::Allow => "allow",
        ValidatorStatus::Deny => "deny",
        ValidatorStatus::Error => "error",
    }
}

fn result_jval(result: &ValidatorResult) -> JVal {
    JVal::Obj(JuliaDictStorage::from_pairs(vec![
        ("name".to_string(), JVal::Str(result.name.clone())),
        (
            "status".to_string(),
            JVal::Str(status_name(result.status).to_string()),
        ),
        (
            "diagnostics".to_string(),
            JVal::Arr(result.diagnostics.iter().map(Diagnostic::to_jval).collect()),
        ),
    ]))
}

fn report_result(ctx: &impl CommandContext, report: ValidationReport) -> OpResult {
    let diagnostics = report
        .results
        .iter()
        .flat_map(|result| result.diagnostics.iter().cloned())
        .collect::<Vec<_>>();
    let has_error = report
        .results
        .iter()
        .any(|result| result.status == ValidatorStatus::Error);
    let has_denial = report
        .results
        .iter()
        .any(|result| result.status == ValidatorStatus::Deny);
    let code = if has_error {
        EXIT_ERR
    } else if has_denial {
        EXIT_INVARIANT
    } else {
        EXIT_OK
    };

    if ctx.json() {
        return OpResult {
            code,
            out: json_cli_out(JuliaDictStorage::from_pairs(vec![
                ("command".to_string(), JVal::Str("validate".to_string())),
                ("ok".to_string(), JVal::Bool(code == EXIT_OK)),
                (
                    "validators".to_string(),
                    JVal::Arr(report.results.iter().map(result_jval).collect()),
                ),
                (
                    "diagnostics".to_string(),
                    JVal::Arr(diagnostics.iter().map(Diagnostic::to_jval).collect()),
                ),
            ])),
            diags: diagnostics,
            raw_err: String::new(),
            journal: Vec::new(),
        };
    }

    let mut out = String::new();
    for result in &report.results {
        out.push_str(&result.name);
        out.push('\t');
        out.push_str(status_name(result.status));
        out.push('\n');
    }

    OpResult {
        code,
        out,
        diags: diagnostics,
        raw_err: String::new(),
        journal: Vec::new(),
    }
}

fn failure_result(ctx: &impl CommandContext, diagnostic: Diagnostic) -> OpResult {
    if !ctx.json() {
        return OpResult::fail_diag(EXIT_ERR, diagnostic);
    }

    json_failure_result(diagnostic)
}

pub(crate) fn json_failure_result(diagnostic: Diagnostic) -> OpResult {
    json_diagnostics_result(EXIT_ERR, vec![diagnostic])
}

pub(crate) fn json_diagnostics_result(code: i32, diagnostics: Vec<Diagnostic>) -> OpResult {
    OpResult {
        code,
        out: json_cli_out(JuliaDictStorage::from_pairs(vec![
            ("command".to_string(), JVal::Str("validate".to_string())),
            ("ok".to_string(), JVal::Bool(code == EXIT_OK)),
            ("validators".to_string(), JVal::Arr(Vec::new())),
            (
                "diagnostics".to_string(),
                JVal::Arr(diagnostics.iter().map(Diagnostic::to_jval).collect()),
            ),
        ])),
        diags: Vec::new(),
        raw_err: String::new(),
        journal: Vec::new(),
    }
}

pub(crate) fn finalize_json_result(mut result: OpResult, diagnostics: Vec<Diagnostic>) -> OpResult {
    match merge_json_diagnostics(&result.out, result.code == EXIT_OK, &diagnostics) {
        Ok(output) => {
            result.out = output;
            result.diags.clear();
            result
        }
        Err(diagnostic) => json_failure_result(diagnostic),
    }
}

fn parsed_jval(value: crate::json_parse::Json) -> JVal {
    match value {
        crate::json_parse::Json::Null => JVal::Null,
        crate::json_parse::Json::Bool(value) => JVal::Bool(value),
        crate::json_parse::Json::Int(value) => JVal::Int(value),
        crate::json_parse::Json::Float(value) => JVal::Float(value),
        crate::json_parse::Json::Str(value) => JVal::Str(value),
        crate::json_parse::Json::Arr(values) => {
            JVal::Arr(values.into_iter().map(parsed_jval).collect())
        }
        crate::json_parse::Json::Obj(values) => JVal::Obj(JuliaDictStorage::from_pairs(
            values
                .into_iter()
                .map(|(key, value)| (key, parsed_jval(value)))
                .collect(),
        )),
    }
}

fn exact_fields<'a>(
    value: &'a crate::json_parse::Json,
    expected: &[&str],
) -> Result<&'a [(String, crate::json_parse::Json)], Diagnostic> {
    let fields = value
        .as_obj()
        .ok_or_else(|| Diagnostic::system_error("validate JSON result could not be merged"))?;
    let names = fields
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    let expected = expected
        .iter()
        .copied()
        .collect::<std::collections::BTreeSet<_>>();
    if fields.len() != expected.len() || names != expected {
        return Err(Diagnostic::system_error(
            "validate JSON result could not be merged",
        ));
    }
    Ok(fields)
}

fn validate_validator_json(value: &crate::json_parse::Json) -> Result<(), Diagnostic> {
    let fields = exact_fields(value, &["name", "status", "diagnostics"])?;
    if fields
        .iter()
        .find(|(name, _)| name == "name")
        .and_then(|(_, value)| value.as_str())
        .is_none()
    {
        return Err(Diagnostic::system_error(
            "validate JSON result could not be merged",
        ));
    }
    let status = fields
        .iter()
        .find(|(name, _)| name == "status")
        .and_then(|(_, value)| value.as_str());
    if !matches!(status, Some("allow" | "deny" | "error")) {
        return Err(Diagnostic::system_error(
            "validate JSON result could not be merged",
        ));
    }
    let diagnostics = fields
        .iter()
        .find(|(name, _)| name == "diagnostics")
        .and_then(|(_, value)| value.as_arr())
        .ok_or_else(|| Diagnostic::system_error("validate JSON result could not be merged"))?;
    for diagnostic in diagnostics {
        crate::validators::validate_diagnostic_json(diagnostic)
            .map_err(|_| Diagnostic::system_error("validate JSON result could not be merged"))?;
    }
    Ok(())
}

pub(crate) fn merge_json_diagnostics(
    output: &str,
    ok: bool,
    diagnostics: &[Diagnostic],
) -> Result<String, Diagnostic> {
    let parsed = crate::json_parse::parse_json(output).map_err(|reason| {
        Diagnostic::system_error_details(
            "validate JSON result could not be merged",
            vec![("reason".to_string(), reason)],
        )
    })?;
    crate::validators::reject_duplicate_keys(&parsed)
        .map_err(|_| Diagnostic::system_error("validate JSON result could not be merged"))?;
    exact_fields(&parsed, &["command", "ok", "validators", "diagnostics"])?;
    let command = parsed
        .get("command")
        .and_then(crate::json_parse::Json::as_str);
    let existing_ok = parsed.get("ok").and_then(crate::json_parse::Json::as_bool);
    let validators = parsed
        .get("validators")
        .and_then(crate::json_parse::Json::as_arr);
    let original_diagnostics = parsed
        .get("diagnostics")
        .and_then(crate::json_parse::Json::as_arr);
    if command != Some("validate")
        || existing_ok.is_none()
        || validators.is_none()
        || original_diagnostics.is_none()
    {
        return Err(Diagnostic::system_error(
            "validate JSON result could not be merged",
        ));
    }
    for validator in validators.cloned().unwrap_or_default() {
        validate_validator_json(&validator)?;
    }
    for diagnostic in original_diagnostics.cloned().unwrap_or_default() {
        crate::validators::validate_diagnostic_json(&diagnostic)
            .map_err(|_| Diagnostic::system_error("validate JSON result could not be merged"))?;
    }

    Ok(json_cli_out(JuliaDictStorage::from_pairs(vec![
        ("command".to_string(), JVal::Str("validate".to_string())),
        ("ok".to_string(), JVal::Bool(ok)),
        (
            "validators".to_string(),
            parsed_jval(crate::json_parse::Json::Arr(
                validators.cloned().unwrap_or_default(),
            )),
        ),
        (
            "diagnostics".to_string(),
            JVal::Arr(
                original_diagnostics
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .map(parsed_jval)
                    .chain(diagnostics.iter().map(Diagnostic::to_jval))
                    .collect(),
            ),
        ),
    ])))
}

pub fn cmd_validate(
    ctx: &impl CommandContext,
    _pos: &[String],
    _kw: &[(String, String)],
) -> OpResult {
    if let Err(diagnostic) = crate::session_lock::ensure_shared_ownership(ctx) {
        return failure_result(ctx, diagnostic);
    }
    if crate::transaction::recovery_pending(ctx) {
        return failure_result(
            ctx,
            Diagnostic::error(
                Code::System,
                "transaction recovery is pending and read-only validation refuses recovery",
            ),
        );
    }

    let current = match ManagedCandidate::from_current(ctx) {
        Ok(current) if current.get("state.lock").is_some() => current,
        Ok(_) => {
            return failure_result(
                ctx,
                Diagnostic::error_details(
                    Code::System,
                    "lock file is absent, initialize the project first",
                    vec![("path".to_string(), ctx.lockpath().display().to_string())],
                ),
            )
        }
        Err(diagnostic) => return failure_result(ctx, diagnostic),
    };
    if let Err(diagnostic) = crate::session_lock::ensure_shared_ownership(ctx) {
        return failure_result(ctx, diagnostic);
    }

    let result = match validate_current_state(ctx, &current) {
        Ok(report) => report_result(ctx, report),
        Err(diagnostic) => failure_result(ctx, diagnostic),
    };
    if let Err(diagnostic) = crate::session_lock::ensure_shared_ownership(ctx) {
        return failure_result(ctx, diagnostic);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn invalid_result(output: &str) -> OpResult {
        finalize_json_result(
            OpResult {
                code: EXIT_OK,
                out: output.to_string(),
                diags: Vec::new(),
                raw_err: String::new(),
                journal: Vec::new(),
            },
            Vec::new(),
        )
    }

    fn assert_internal_failure(output: &str) {
        let first = invalid_result(output);
        let second = invalid_result(output);
        assert_eq!(first.code, EXIT_ERR);
        assert!(first.diags.is_empty());
        assert!(first.err_rendered(false).is_empty());
        assert_eq!(first.out, second.out);
        let parsed = crate::json_parse::parse_json(&first.out).unwrap();
        let diagnostics = parsed.get("diagnostics").unwrap().as_arr().unwrap();
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].get("code").unwrap().as_str(), Some("SYSTEM"));
    }

    #[test]
    fn internal_json_merge_failures_are_embedded_once() {
        assert_internal_failure("{");
        assert_internal_failure("{\"command\":\"validate\"}");
    }

    #[test]
    fn nested_json_schema_failures_are_embedded_once() {
        let cases = [
            r#"{"command":"validate","ok":true,"validators":[{"name":"v","status":"allow","diagnostics":[],"extra":1}],"diagnostics":[]}"#,
            r#"{"command":"validate","ok":true,"validators":[{"name":1,"status":"allow","diagnostics":[]}],"diagnostics":[]}"#,
            r#"{"command":"validate","ok":true,"validators":[{"name":"v","status":1,"diagnostics":[]}],"diagnostics":[]}"#,
            r#"{"command":"validate","ok":true,"validators":[{"name":"v","status":"maybe","diagnostics":[]}],"diagnostics":[]}"#,
            r#"{"command":"validate","ok":true,"validators":[{"name":"v","status":"allow","diagnostics":{}}],"diagnostics":[]}"#,
            r#"{"command":"validate","ok":false,"validators":[],"diagnostics":[{"severity":"error","code":"SYSTEM","text":"bad","extra":1}]}"#,
            r#"{"command":"validate","ok":false,"validators":[],"diagnostics":[{"severity":"fatal","code":"SYSTEM","text":"bad"}]}"#,
            r#"{"command":"validate","ok":false,"validators":[],"diagnostics":[{"severity":"error","code":"UNKNOWN","text":"bad"}]}"#,
            r#"{"command":"validate","ok":false,"validators":[],"diagnostics":[{"severity":"error","code":"SYSTEM","text":"bad","details":[]}]}"#,
            r#"{"command":"validate","ok":true,"validators":[{"name":"v","name":"x","status":"allow","diagnostics":[]}],"diagnostics":[]}"#,
            r#"{"command":"validate","ok":false,"validators":[],"diagnostics":[{"severity":"error","severity":"warning","code":"SYSTEM","text":"bad"}]}"#,
            r#"{"command":"validate","ok":false,"validators":[],"diagnostics":[{"severity":"error","code":"SYSTEM","text":"bad","details":{"path":"a","path":"b"}}]}"#,
        ];
        for case in cases {
            assert_internal_failure(case);
        }
    }

    #[test]
    fn finalization_preserves_embedded_diagnostics_before_warnings() {
        let existing = Diagnostic::system_error("existing validation failure");
        let warning = Diagnostic::system_warning("shared lock warning");
        let first =
            finalize_json_result(json_failure_result(existing.clone()), vec![warning.clone()]);
        let second = finalize_json_result(json_failure_result(existing), vec![warning]);
        assert_eq!(first.code, EXIT_ERR);
        assert!(first.diags.is_empty());
        assert!(first.err_rendered(false).is_empty());
        assert_eq!(first.out, second.out);
        let parsed = crate::json_parse::parse_json(&first.out).unwrap();
        assert_eq!(parsed.get("ok").unwrap().as_bool(), Some(false));
        let diagnostics = parsed.get("diagnostics").unwrap().as_arr().unwrap();
        assert_eq!(diagnostics.len(), 2);
        assert_eq!(
            diagnostics[0].get("text").unwrap().as_str(),
            Some("existing validation failure")
        );
        assert_eq!(
            diagnostics[1].get("text").unwrap().as_str(),
            Some("shared lock warning")
        );
    }
}
