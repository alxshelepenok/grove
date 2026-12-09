use crate::api_compat::discovery_decay_errors;
use crate::cli::{load, persist};
use crate::command_result::CommandValue;
use crate::complete_op_result;
use crate::diagnostic::Diagnostic;
use crate::diagnostic_code::Code;
use crate::execution_context::CommandContext;
use crate::invariants::check_all;
use crate::ops::{kw_get, OpResult, EXIT_ERR, EXIT_INVARIANT, EXIT_OK};
use crate::parse::parse_strict;

pub fn cmd_check(ctx: &impl CommandContext, _pos: &[String], _kw: &[(String, String)]) -> OpResult {
    let st = match load(ctx, true) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let mut errs = check_all(&st);
    errs.extend(discovery_decay_errors(&st, ctx.root(), &ctx.glossarypath()));
    let ok = errs.is_empty();
    let findings = errs
        .iter()
        .map(|diagnostic| CommandValue::from_jval(&diagnostic.to_jval()))
        .collect();
    let mut result = OpResult::ok().with_data(CommandValue::dictionary(vec![
        ("ok".to_string(), CommandValue::Bool(ok)),
        ("details".to_string(), CommandValue::List(findings)),
    ]));
    result.code = if ok { EXIT_OK } else { EXIT_INVARIANT };
    complete_op_result("check", ctx.json(), result)
}

pub fn cmd_repair(ctx: &impl CommandContext, _pos: &[String], kw: &[(String, String)]) -> OpResult {
    if kw_get(kw, "confirm").is_none() {
        return OpResult::fail_diag(
            EXIT_ERR,
            Diagnostic::error(Code::Interface, "refusing without --confirm"),
        );
    }
    let p = ctx.lockpath();
    let text = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(_) => {
            return OpResult::fail_diag(
                EXIT_ERR,
                Diagnostic::error_details(
                    Code::System,
                    "lock file is absent, initialize the project first",
                    vec![("path".to_string(), p.display().to_string())],
                ),
            )
        }
    };
    let text = text.replace("\r\n", "\n");
    let mut st = match parse_strict(&text) {
        Ok(s) => s,
        Err(e) => return OpResult::fail(EXIT_ERR, Code::System, &e.to_string()),
    };
    let mut r = OpResult::ok();
    match persist(ctx, "repair", &mut st, None) {
        Ok(outcome) => r.diags.extend_from_slice(outcome.diagnostics()),
        Err(failure) => return OpResult::fail_transaction(failure),
    }
    if !ctx.quiet() {
        r.push_diag(Diagnostic::info_details(
            Code::Operational,
            "recanonicalized the lock",
            vec![("path".to_string(), p.display().to_string())],
        ));
    }
    r
}
