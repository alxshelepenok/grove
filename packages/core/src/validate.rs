use crate::command_result::{
    CommandResult, CommandValue, JsonResultRenderer, NestedTextResultRenderer,
};
use crate::diagnostic::Diagnostic;
use crate::diagnostic_code::Code;
use crate::execution_context::CommandContext;
use crate::json_emit::emit_jval;
use crate::json_value::JVal;
use crate::julia_dict::JuliaDictStorage;
use crate::ops::{OpResult, EXIT_ERR, EXIT_INVARIANT, EXIT_OK};
use crate::transaction::ManagedCandidate;
use crate::validators::{
    validate_current_state, ValidationReport, ValidatorFinding, ValidatorResult, ValidatorStatus,
};

fn status_name(status: ValidatorStatus) -> &'static str {
    match status {
        ValidatorStatus::Allow => "allow",
        ValidatorStatus::Deny => "deny",
        ValidatorStatus::Error => "error",
    }
}

fn finding_value(finding: &ValidatorFinding) -> CommandValue {
    let mut entries = vec![(
        "text".to_string(),
        CommandValue::String(finding.text.clone()),
    )];
    if !finding.details.is_empty() {
        entries.push((
            "details".to_string(),
            CommandValue::Dictionary(
                finding
                    .details
                    .iter()
                    .map(|(key, value)| (key.clone(), CommandValue::String(value.clone())))
                    .collect(),
            ),
        ));
    }
    CommandValue::Dictionary(entries)
}

fn validator_value(result: &ValidatorResult) -> CommandValue {
    CommandValue::Dictionary(vec![
        (
            "name".to_string(),
            CommandValue::String(result.name.clone()),
        ),
        (
            "status".to_string(),
            CommandValue::String(status_name(result.status).to_string()),
        ),
        (
            "details".to_string(),
            CommandValue::List(result.details.iter().map(finding_value).collect()),
        ),
    ])
}

fn validation_data(results: &[ValidatorResult]) -> CommandValue {
    CommandValue::dictionary(vec![(
        "validators".to_string(),
        CommandValue::List(results.iter().map(validator_value).collect()),
    )])
}

fn render_result(
    ctx: &impl CommandContext,
    code: i32,
    data: CommandValue,
    diagnostics: Vec<Diagnostic>,
) -> OpResult {
    let result = CommandResult::new("validate", code, data, diagnostics)
        .expect("validate command result is valid");
    let out = if ctx.json() {
        result.render(&JsonResultRenderer)
    } else {
        result.render(&NestedTextResultRenderer)
    };
    OpResult {
        code,
        out,
        diags: Vec::new(),
        raw_err: String::new(),
        journal: Vec::new(),
        data: None,
    }
}

fn report_result(ctx: &impl CommandContext, report: ValidationReport) -> OpResult {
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

    render_result(
        ctx,
        code,
        validation_data(&report.results),
        report.diagnostics,
    )
}

fn failure_result(ctx: &impl CommandContext, diagnostic: Diagnostic) -> OpResult {
    render_result(ctx, EXIT_ERR, CommandValue::Null, vec![diagnostic])
}

pub(crate) fn json_failure_result(diagnostic: Diagnostic) -> OpResult {
    json_diagnostics_result(EXIT_ERR, vec![diagnostic])
}

pub(crate) fn json_diagnostics_result(code: i32, diagnostics: Vec<Diagnostic>) -> OpResult {
    let result = CommandResult::new("validate", code, CommandValue::Null, diagnostics)
        .expect("validate failure result is valid");
    let out = result.render(&JsonResultRenderer);
    OpResult {
        code,
        out,
        diags: Vec::new(),
        raw_err: String::new(),
        journal: Vec::new(),
        data: None,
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

pub(crate) fn finalize_json_result(mut result: OpResult, diagnostics: Vec<Diagnostic>) -> OpResult {
    if diagnostics.is_empty() {
        return result;
    }
    let parsed = match crate::json_parse::parse_json(&result.out) {
        Ok(parsed) => parsed,
        Err(_) => {
            return json_failure_result(Diagnostic::system_error(
                "validate JSON result could not be merged",
            ))
        }
    };
    let data = parsed
        .get("data")
        .cloned()
        .unwrap_or(crate::json_parse::Json::Null);
    let mut existing = parsed
        .get("diagnostics")
        .and_then(crate::json_parse::Json::as_arr)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(parsed_jval)
        .collect::<Vec<_>>();
    existing.extend(diagnostics.iter().map(Diagnostic::to_jval));
    result.out = emit_jval(&JVal::Obj(JuliaDictStorage::from_pairs(vec![
        ("version".to_string(), JVal::Int(1)),
        ("command".to_string(), JVal::Str("validate".to_string())),
        ("exitCode".to_string(), JVal::Int(result.code as i64)),
        ("data".to_string(), parsed_jval(data)),
        ("diagnostics".to_string(), JVal::Arr(existing)),
    ])));
    result
}

pub(crate) fn finalize_text_result(mut result: OpResult, diagnostics: Vec<Diagnostic>) -> OpResult {
    if diagnostics.is_empty() {
        return result;
    }
    let rendered = CommandResult::new("validate", result.code, CommandValue::Null, diagnostics)
        .expect("validate diagnostic result is valid")
        .render(&NestedTextResultRenderer);
    result.out.push_str(&rendered);
    result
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
