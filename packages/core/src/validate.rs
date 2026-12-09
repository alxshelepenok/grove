use crate::command_result::CommandValue;
use crate::diagnostic::Diagnostic;
use crate::diagnostic_code::Code;
use crate::execution_context::CommandContext;
use crate::ops::{OpResult, EXIT_ERR, EXIT_INVARIANT, EXIT_OK};
use crate::transaction::ManagedCandidate;
use crate::validator_result::validation_data;
use crate::validators::{validate_current_state, ValidationReport, ValidatorStatus};

fn command_result(code: i32, data: CommandValue, diagnostics: Vec<Diagnostic>) -> OpResult {
    OpResult {
        code,
        out: String::new(),
        diags: diagnostics,
        raw_err: String::new(),
        journal: Vec::new(),
        data: Some(Box::new(data)),
    }
}

fn report_result(report: ValidationReport) -> OpResult {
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

    command_result(code, validation_data(&report.results), report.diagnostics)
}

fn failure_result(diagnostic: Diagnostic) -> OpResult {
    command_result(EXIT_ERR, CommandValue::Null, vec![diagnostic])
}

pub fn cmd_validate(
    ctx: &impl CommandContext,
    _pos: &[String],
    _kw: &[(String, String)],
) -> OpResult {
    if let Err(diagnostic) = crate::session_lock::ensure_shared_ownership(ctx) {
        return failure_result(diagnostic);
    }
    if crate::transaction::recovery_pending(ctx) {
        return failure_result(Diagnostic::error(
            Code::System,
            "transaction recovery is pending and read-only validation refuses recovery",
        ));
    }

    let current = match ManagedCandidate::from_current(ctx) {
        Ok(current) if current.get("state.lock").is_some() => current,
        Ok(_) => {
            return failure_result(Diagnostic::error_details(
                Code::System,
                "lock file is absent, initialize the project first",
                vec![("path".to_string(), ctx.lockpath().display().to_string())],
            ))
        }
        Err(diagnostic) => return failure_result(diagnostic),
    };
    if let Err(diagnostic) = crate::session_lock::ensure_shared_ownership(ctx) {
        return failure_result(diagnostic);
    }

    let result = match validate_current_state(ctx, &current) {
        Ok(report) => report_result(report),
        Err(diagnostic) => failure_result(diagnostic),
    };
    if let Err(diagnostic) = crate::session_lock::ensure_shared_ownership(ctx) {
        return failure_result(diagnostic);
    }
    result
}
