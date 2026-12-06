use crate::api_compat::dashboard_decay_count;
use crate::api_compat::serialize;
use crate::command_result::CommandValue;
use crate::context::CliCtx;
use crate::diagnostic::Diagnostic;
use crate::diagnostic_code::Code;
use crate::execution_context::CommandContext;
use crate::json_emit::emit_jval;
use crate::json_value::JVal;
use crate::julia_dict::JuliaDictStorage;
use crate::ops::*;
use crate::project_path::abspath;
use crate::render::render_index;
use crate::session::effective_session_token;
use crate::severity::Severity;
use crate::state::State;
use crate::transaction::{commit, ManagedCandidate, MutationIntent, TransactionOutcome};

pub const EXIT_CHECKSUM: i32 = 2;

pub const HELP: &str = "grove (graph-driven reasoning over verified evidence)\n\nRead:\n  ready                        list work items ready to start (critical first)\n  next                         propose single next W with full execution packet\n  packet    <W-NN>             full execution packet for a W [--cone --cone-depth=N --cone-max=N]\n  deps      <ID>               transitive blocks-predecessors\n  impact    <ID>               transitive blocks-successors\n  path                         critical path (longest unfinished blocks chain)\n  triage                       rank open W by discovery need (cov, \u{3c7}, fragility; read-only advisory)\n  dor       <W-NN>             DoR conjunct breakdown\n  show      <ID>               record dump\n  list      <kind>             list nodes (g|w|d|q|b|t|y|a) [--status= --cynefin=]\n  check                        verify lock checksum and invariants\n  validate                     run configured validators over complete current state
  status                       summary: progress work, alignment triggers, invariant notes\n  stats                        read-only telemetry from journal + lock (cycle time, DoR, bets, discovery, undo, surprise, C/V)\n  diff                         structural diff vs git ref (--since=REF, default HEAD)\n  projects                     registry table: name, path, last opened\n  log       [<ID>]             timeline from t_* on nodes/edges + journal.log (--limit=N, default 200; 0=unlimited)\n  gate                         report-only distillation gate: tw delta, surface overflows, invalidated B, accepted D [--theta=N] [--n=N]\n\nMutate:\n  init                                       create .grove/state.lock + index.md + glossary.md [--id-stride=N] [--id-offset=K] [--id-width=W]\n  add         <kind> --title=\"\u{2026}\" [...]       create node; prints assigned ID\n  set         <ID> <key>=<value>             guarded transitions\n  field       <ID> <field> add|rm|clear \"\u{2026}\"  append one entry, remove the nth, or clear all\n  link        <from> <label> <to>            labels: blocks|implements|asks|tests|targets|produces|causes|supersedes|distills\n  unlink      <from> <label> <to>            remove an edge\n  evidence    <W-NN> \"\u{2026}\"                     append evidence line\n  fitness     <W-NN> <G-NN> <\u{b1}N>             set per-goal delta\n  archive     <G-NN>                         archive G + exclusive w/d/q/b/t (requires distillation: a linked Discovery or `grove distill G-NN --null`)\n  distill     <G-NN> [--null]                distillation worksheet for a verified goal; --null writes a null-distill attestation (journal, non-mutation)\n  renumber    <ID> --to=<NEW-ID>             rewrite record + refs (not if id in done evidence)\n  undo        [--steps=N]                    revert last N mutations (truncates `.grove/journal.log`)\n  resume      <W-NN>                         adopt session token on a `progress` W (journal undo restores prior claim)\n  handoff     <W-NN> --to=<token>            transfer ownership (holder only)\n  revert      <W-NN>                         `progress` -> `ready`, clear session (holder or stale claim)\n  revalidate  <Y-NN> --surface=\u{2026}|--from=ID   `stale` Discovery -> `active`, paid with a fresh anchor\n  promote     <Y-NN> --to=<project>          copy a Discovery into another project with origin provenance; copy starts `proposed`\n  glossary    rename <old> <new>             rewrite glossary.md term + Discovery tags atomically\n  render                                     regenerate index.md\n  repair      --confirm                      accept current lock contents (recompute checksum)\n\nGlobal flags: --root=<path> --project=<name|path> --quiet --json --no-render [--session=<token>]  (--since for diff; --limit for log; --steps for undo)\nRoot resolution: --root wins; else --project / GROVE_PROJECT (directory or registry name); else walk up from cwd to the first dir containing .grove/state.lock.\n\nCanonical read data:\n  check {ok,errors}; validate {validators:[{name,status,details}]}; status {progress,alignment_triggers,invariants}; ready {items}; next/packet {structured packet[,cone]}\n  deps {id,predecessors}; impact {id,successors}; path {chain}; dor {work,conjuncts,dor}; triage {rows}\n  show {record}; list {kind,rows,filter_*}; log {limit,rows,id_filter}; gate {baseline,tw_now,tw_delta,dones,due,...}\n  stats {records,mutations,cycle_time,dor,bets,discovery,...}; diff {since,semantic_change,nodes,edges}; projects {projects}\n  Default output is NestedText data; --json emits the versioned command result envelope.\n";

pub fn parse_args(args: &[String]) -> (CliCtx, Vec<String>, Vec<(String, String)>) {
    let cwd = std::env::current_dir()
        .map(|d| d.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut ctx = CliCtx::new(cwd);
    let mut pos = Vec::new();
    let mut kw: Vec<(String, String)> = Vec::new();
    for a in args {
        if let Some(rest) = a.strip_prefix("--") {
            let (key, val) = match rest.find('=') {
                Some(eq) => (&rest[..eq], &rest[eq + 1..]),
                None => (rest, "true"),
            };
            match key {
                "root" => ctx.root = abspath(val),
                "quiet" => ctx.quiet = val == "true",
                "json" => ctx.json = val == "true",
                "no-render" => ctx.no_render = val == "true",
                _ => kw.push((key.to_string(), val.to_string())),
            }
        } else {
            pos.push(a.clone());
        }
    }
    (ctx, pos, kw)
}

pub fn info(ctx: &impl CommandContext, r: &mut OpResult, msg: &str) {
    if !ctx.quiet() {
        r.push_info(Code::Operational, msg);
    }
}

pub fn json_cli_out(obj: JuliaDictStorage<JVal>) -> String {
    let mut s = emit_jval(&JVal::Obj(obj));
    s.push('\n');
    s
}

pub fn load(ctx: &impl CommandContext, verify: bool) -> Result<State, OpResult> {
    let p = ctx.lockpath();
    if !p.is_file() {
        return Err(OpResult::fail_diag(
            EXIT_ERR,
            Diagnostic::error_details(
                Code::System,
                "lock file is absent, initialize the project first",
                vec![("path".to_string(), p.display().to_string())],
            ),
        ));
    }
    let text = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(_) => {
            return Err(OpResult::fail_diag(
                EXIT_ERR,
                Diagnostic::error_details(
                    Code::System,
                    "lock file is absent, initialize the project first",
                    vec![("path".to_string(), p.display().to_string())],
                ),
            ))
        }
    };
    let text = text.replace("\r\n", "\n");
    match crate::parse::parse_internal(&text, crate::parse::ParseMode::Strict) {
        Ok((st, body, expected)) => {
            if verify {
                let actual = crate::checksum::checksum_of(&body);
                if actual != expected {
                    return Err(OpResult::fail_diag(
                        EXIT_CHECKSUM,
                        Diagnostic::error_details(
                            Code::System,
                            "lock checksum mismatch, the file may have been edited by hand, accept the current contents with a repair",
                            vec![
                                ("expected".to_string(), expected),
                                ("actual".to_string(), actual),
                            ],
                        ),
                    ));
                }
            }
            Ok(st)
        }
        Err(e) => Err(OpResult::fail_diag(
            EXIT_ERR,
            Diagnostic::error_details(
                Code::System,
                "lock file could not be parsed",
                vec![("error".to_string(), e.to_string())],
            ),
        )),
    }
}

fn append_lines(mut base: Vec<u8>, lines: &[String]) -> Vec<u8> {
    if !base.is_empty() && !base.ends_with(b"\n") {
        base.push(b'\n');
    }
    for line in lines {
        base.extend_from_slice(line.as_bytes());
        base.push(b'\n');
    }
    base
}

pub fn persist_managed(
    ctx: &impl CommandContext,
    command: &str,
    st: &mut State,
    journal: &[String],
    glossary: Option<&str>,
    journal_base: Option<Vec<u8>>,
) -> Result<TransactionOutcome, Diagnostic> {
    crate::algebra::rederive_artifacts(st);
    let mut candidate = ManagedCandidate::from_current(ctx)?;
    candidate.set("state.lock", serialize(st));
    if !ctx.no_render() {
        let decay = dashboard_decay_count(ctx, st);
        candidate.set("index.md", render_index(st, decay));
    }
    let had_journal = candidate.get("journal.log").is_some();
    let explicit_journal = journal_base.is_some();
    let base = match journal_base {
        Some(bytes) => bytes,
        None => candidate.get("journal.log").unwrap_or_default().to_vec(),
    };
    if command == "init" || had_journal || explicit_journal || !journal.is_empty() {
        candidate.set("journal.log", append_lines(base, journal));
    }
    if let Some(text) = glossary {
        candidate.set("glossary.md", text);
    }
    commit(ctx, &MutationIntent::new(command, ctx), &candidate)
}

pub fn persist(
    ctx: &impl CommandContext,
    command: &str,
    st: &mut State,
    journal: Option<&str>,
) -> Result<TransactionOutcome, Diagnostic> {
    let lines = journal
        .map(|line| vec![line.to_string()])
        .unwrap_or_default();
    persist_managed(ctx, command, st, &lines, None, None)
}

pub fn persist_journal(
    ctx: &impl CommandContext,
    command: &str,
    lines: &[String],
) -> Result<TransactionOutcome, Diagnostic> {
    let mut candidate = ManagedCandidate::from_current(ctx)?;
    let base = candidate.get("journal.log").unwrap_or_default().to_vec();
    candidate.set("journal.log", append_lines(base, lines));
    commit(ctx, &MutationIntent::new(command, ctx), &candidate)
}

pub fn persist_result(
    ctx: &impl CommandContext,
    command: &str,
    st: &mut State,
    r: &mut OpResult,
    session: &str,
) {
    let stamped: Vec<String> = r
        .journal
        .iter()
        .map(|l| crate::journal::stamp_journal_session(l, session))
        .collect();
    let result = if r.code == EXIT_OK {
        persist_managed(ctx, command, st, &stamped, None, None)
    } else {
        Ok(TransactionOutcome::default())
    };
    match result {
        Ok(outcome) => r.diags.extend_from_slice(outcome.diagnostics()),
        Err(diag) => {
            r.code = EXIT_ERR;
            r.push_diag(diag);
        }
    }
}

pub fn load_glossary(ctx: &impl CommandContext) -> Option<String> {
    std::fs::read_to_string(ctx.glossarypath()).ok()
}

pub fn eff_token(ctx: &impl CommandContext, kw: &[(String, String)]) -> String {
    effective_session_token(ctx.root(), kw_get(kw, "session"))
}

pub fn journal_session_token(ctx: &impl CommandContext, kw: &[(String, String)]) -> String {
    let t = eff_token(ctx, kw);
    let t = t.trim();
    if t.is_empty() {
        "none".to_string()
    } else {
        t.to_string()
    }
}

pub fn cmd_init(ctx: &impl CommandContext, _pos: &[String], kw: &[(String, String)]) -> OpResult {
    if ctx.lockpath().is_file() {
        return OpResult::fail_diag(
            EXIT_ERR,
            Diagnostic::error_details(
                Code::System,
                "lock already exists",
                vec![("path".to_string(), ctx.lockpath().display().to_string())],
            ),
        );
    }
    let mut st = State::default();
    if let Some(v) = kw_get(kw, "id-stride") {
        match v.parse::<i64>() {
            Ok(n) if n >= 1 => st.id_stride = n,
            Ok(_) => return OpResult::fail(EXIT_ERR, Code::Interface, "--id-stride must be ≥ 1"),
            Err(_) => {
                return OpResult::fail(
                    EXIT_ERR,
                    Code::Interface,
                    "bad --id-stride (expected integer)",
                )
            }
        }
    }
    if let Some(v) = kw_get(kw, "id-offset") {
        match v.parse::<i64>() {
            Ok(n) if n >= 1 => st.id_offset = n,
            Ok(_) => return OpResult::fail(EXIT_ERR, Code::Interface, "--id-offset must be ≥ 1"),
            Err(_) => {
                return OpResult::fail(
                    EXIT_ERR,
                    Code::Interface,
                    "bad --id-offset (expected integer)",
                )
            }
        }
    }
    if let Some(v) = kw_get(kw, "id-width") {
        match v.parse::<i64>() {
            Ok(n) if n >= 2 => st.id_pad_width = n,
            Ok(_) => return OpResult::fail(EXIT_ERR, Code::Interface, "--id-width must be ≥ 2"),
            Err(_) => {
                return OpResult::fail(
                    EXIT_ERR,
                    Code::Interface,
                    "bad --id-width (expected integer)",
                )
            }
        }
    } else if st.id_stride != 1 || st.id_offset != 1 {
        st.id_pad_width = st.id_pad_width.max(3);
    }
    let glossary = if ctx.glossarypath().is_file() {
        load_glossary(ctx)
    } else {
        Some("# Glossary\n\n| Term | Definition | Source |\n| --- | --- | --- |\n".to_string())
    };
    let mut r = OpResult::ok();
    match persist_managed(ctx, "init", &mut st, &[], glossary.as_deref(), None) {
        Ok(outcome) => r.diags.extend_from_slice(outcome.diagnostics()),
        Err(diag) => return OpResult::fail_diag(EXIT_ERR, diag),
    }
    if !ctx.quiet() {
        r.push_diag(Diagnostic::info_details(
            Code::Operational,
            "initialised",
            vec![("path".to_string(), ctx.devdir().display().to_string())],
        ));
    }
    r
}

pub const USAGE_ADD: &str = "usage: grove add <kind> --title=\"\u{2026}\" [...]";

pub fn cmd_add(ctx: &impl CommandContext, pos: &[String], kw: &[(String, String)]) -> OpResult {
    if kw_get(kw, "help").is_some() {
        let mut r = OpResult::ok();
        r.out.push_str(USAGE_ADD);
        r.out.push('\n');
        return r;
    }
    if pos.is_empty() {
        return usage_fail("add", USAGE_ADD);
    }
    if pos.len() > 1 {
        let text = format!("add received unexpected positional argument {}", pos[1]);
        return OpResult::fail_diag(
            EXIT_ERR,
            interface_error_with_user_value(
                text,
                "add received an unexpected positional argument",
                "argument",
                &pos[1],
            ),
        );
    }
    if kw.is_empty() && pos[0].as_str() != "a" && pos[0].as_str() != "y" {
        return usage_fail("add", USAGE_ADD);
    }
    let mut st = match load(ctx, true) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let mut r = op_add(&mut st, &pos[0], kw);
    persist_result(ctx, "add", &mut st, &mut r, &journal_session_token(ctx, kw));
    r
}

pub fn cmd_set(ctx: &impl CommandContext, pos: &[String], kw: &[(String, String)]) -> OpResult {
    if pos.len() < 2 {
        return OpResult::fail(
            EXIT_ERR,
            Code::Interface,
            "set requires an id and key=value",
        );
    }
    let id = &pos[0];
    let Some(eq) = pos[1].find('=') else {
        return OpResult::fail(EXIT_ERR, Code::Interface, "expected key=value");
    };
    let (key, val) = (&pos[1][..eq], &pos[1][eq + 1..]);
    let mut st = match load(ctx, true) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let eff = eff_token(ctx, kw);
    let mut r = op_set(&mut st, id, key, val, &eff);
    persist_result(ctx, "set", &mut st, &mut r, &journal_session_token(ctx, kw));
    r
}

pub fn cmd_field(ctx: &impl CommandContext, pos: &[String], kw: &[(String, String)]) -> OpResult {
    if pos.len() < 3 {
        return OpResult::fail(
            EXIT_ERR,
            Code::Interface,
            "field requires an id, field, and operation",
        );
    }
    let mut st = match load(ctx, true) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let eff = eff_token(ctx, kw);
    let value = pos.get(3).map(String::as_str);
    let mut r = op_field(&mut st, &pos[0], &pos[1], &pos[2], value, &eff);
    persist_result(
        ctx,
        "field",
        &mut st,
        &mut r,
        &journal_session_token(ctx, kw),
    );
    r
}

pub fn cmd_link(ctx: &impl CommandContext, pos: &[String], kw: &[(String, String)]) -> OpResult {
    if pos.len() < 3 {
        return OpResult::fail(
            EXIT_ERR,
            Code::Interface,
            "link requires a source, label, and target",
        );
    }
    let mut st = match load(ctx, true) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let eff = eff_token(ctx, kw);
    let mut r = op_link(&mut st, &pos[0], &pos[1], &pos[2], &eff);
    persist_result(
        ctx,
        "link",
        &mut st,
        &mut r,
        &journal_session_token(ctx, kw),
    );
    r
}

pub fn cmd_unlink(ctx: &impl CommandContext, pos: &[String], kw: &[(String, String)]) -> OpResult {
    if pos.len() < 3 {
        return OpResult::fail(
            EXIT_ERR,
            Code::Interface,
            "unlink requires a source, label, and target",
        );
    }
    let mut st = match load(ctx, true) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let eff = eff_token(ctx, kw);
    let mut r = op_unlink(&mut st, &pos[0], &pos[1], &pos[2], &eff);
    persist_result(
        ctx,
        "unlink",
        &mut st,
        &mut r,
        &journal_session_token(ctx, kw),
    );
    r
}

pub fn cmd_evidence(
    ctx: &impl CommandContext,
    pos: &[String],
    kw: &[(String, String)],
) -> OpResult {
    if pos.len() < 2 {
        return OpResult::fail(
            EXIT_ERR,
            Code::Interface,
            "evidence requires a work id and text",
        );
    }
    let args = vec![
        pos[0].clone(),
        "evidence".to_string(),
        "add".to_string(),
        pos[1].clone(),
    ];
    cmd_field(ctx, &args, kw)
}

pub fn cmd_fitness(ctx: &impl CommandContext, pos: &[String], kw: &[(String, String)]) -> OpResult {
    if pos.len() < 3 {
        return OpResult::fail(
            EXIT_ERR,
            Code::Interface,
            "fitness requires a work id, goal id, and delta",
        );
    }
    let delta: i64 = match pos[2].parse() {
        Ok(d) => d,
        Err(_) => return OpResult::fail(EXIT_ERR, Code::Interface, "bad delta (expected integer)"),
    };
    let mut st = match load(ctx, true) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let eff = eff_token(ctx, kw);
    let mut r = op_fitness(&mut st, &pos[0], &pos[1], delta, &eff);
    persist_result(
        ctx,
        "fitness",
        &mut st,
        &mut r,
        &journal_session_token(ctx, kw),
    );
    r
}

pub fn cmd_renumber(
    ctx: &impl CommandContext,
    pos: &[String],
    kw: &[(String, String)],
) -> OpResult {
    if pos.is_empty() {
        return OpResult::fail(
            EXIT_ERR,
            Code::Interface,
            "renumber requires an id and target id",
        );
    }
    let Some(new_id) = kw_get(kw, "to") else {
        return OpResult::fail(EXIT_ERR, Code::Interface, "missing --to=<NEW-ID>");
    };
    let old_id = pos[0].trim();
    let new_id = new_id.trim();
    if new_id.is_empty() {
        return OpResult::fail(EXIT_ERR, Code::Interface, "bad --to");
    }
    if old_id == new_id {
        return OpResult::ok();
    }
    let mut st = match load(ctx, true) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let eff = eff_token(ctx, kw);
    let mut r = op_renumber(&mut st, old_id, new_id, &eff);
    persist_result(
        ctx,
        "renumber",
        &mut st,
        &mut r,
        &journal_session_token(ctx, kw),
    );
    r
}

pub fn cmd_resume(ctx: &impl CommandContext, pos: &[String], kw: &[(String, String)]) -> OpResult {
    if pos.is_empty() {
        return OpResult::fail(EXIT_ERR, Code::Interface, "resume requires a work id");
    }
    let mut st = match load(ctx, true) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let eff = eff_token(ctx, kw);
    let mut r = op_resume(&mut st, &pos[0], &eff);
    persist_result(
        ctx,
        "resume",
        &mut st,
        &mut r,
        &journal_session_token(ctx, kw),
    );
    r
}

pub fn cmd_handoff(ctx: &impl CommandContext, pos: &[String], kw: &[(String, String)]) -> OpResult {
    if pos.is_empty() {
        return OpResult::fail(
            EXIT_ERR,
            Code::Interface,
            "handoff requires a work id and target session",
        );
    }
    let mut st = match load(ctx, true) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let eff = eff_token(ctx, kw);
    let mut r = op_handoff(&mut st, &pos[0], kw_get(kw, "to"), &eff);
    persist_result(
        ctx,
        "handoff",
        &mut st,
        &mut r,
        &journal_session_token(ctx, kw),
    );
    r
}

pub fn cmd_revert(ctx: &impl CommandContext, pos: &[String], kw: &[(String, String)]) -> OpResult {
    if pos.is_empty() {
        return OpResult::fail(EXIT_ERR, Code::Interface, "revert requires a work id");
    }
    let mut st = match load(ctx, true) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let eff = eff_token(ctx, kw);
    let mut r = op_revert(&mut st, &pos[0], &eff);
    persist_result(
        ctx,
        "revert",
        &mut st,
        &mut r,
        &journal_session_token(ctx, kw),
    );
    r
}

pub fn cmd_undo(ctx: &impl CommandContext, _pos: &[String], kw: &[(String, String)]) -> OpResult {
    let mut st = match load(ctx, true) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let mut glossary = load_glossary(ctx);
    let mut r = op_undo(
        &mut st,
        &ctx.journalpath(),
        glossary.as_mut(),
        kw_get(kw, "steps"),
        &journal_session_token(ctx, kw),
    );
    if r.code == EXIT_OK {
        let steps = kw_get(kw, "steps")
            .and_then(|value| value.parse::<i64>().ok())
            .map(|value| value.max(0) as usize)
            .unwrap_or(1);
        if steps == 0 {
            return r;
        }
        let (_, records) = crate::journal::journal_read_nonempty_pairs(&ctx.journalpath());
        let Some(indices) = crate::journal::journal_tail_mutation_view(&records, steps) else {
            return OpResult::fail(
                EXIT_ERR,
                Code::System,
                "could not stage the journal truncation",
            );
        };
        let base = crate::journal::journal_without_lines(&ctx.journalpath(), &indices);
        match persist_managed(
            ctx,
            "undo",
            &mut st,
            &r.journal,
            glossary.as_deref(),
            Some(base),
        ) {
            Ok(outcome) => r.diags.extend_from_slice(outcome.diagnostics()),
            Err(diag) => {
                r.code = EXIT_ERR;
                r.push_diag(diag);
            }
        }
    }
    r
}

pub fn cmd_glossary(
    ctx: &impl CommandContext,
    pos: &[String],
    kw: &[(String, String)],
) -> OpResult {
    if !pos.is_empty() && pos[0] == "rename" {
        return cmd_glossary_rename(ctx, &pos[1..], kw);
    }
    OpResult::fail(
        EXIT_ERR,
        Code::Interface,
        "glossary requires the rename operation",
    )
}

pub fn cmd_glossary_rename(
    ctx: &impl CommandContext,
    pos: &[String],
    kw: &[(String, String)],
) -> OpResult {
    if pos.len() < 2 {
        return OpResult::fail(
            EXIT_ERR,
            Code::Interface,
            "glossary rename requires old and new terms",
        );
    }
    let mut st = match load(ctx, true) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let mut glossary = load_glossary(ctx);
    let mut r = op_glossary_rename(&mut st, &mut glossary, &pos[0], &pos[1]);
    if r.code == EXIT_OK {
        let stamped: Vec<String> = r
            .journal
            .iter()
            .map(|line| {
                crate::journal::stamp_journal_session(line, &journal_session_token(ctx, kw))
            })
            .collect();
        match persist_managed(
            ctx,
            "glossary",
            &mut st,
            &stamped,
            glossary.as_deref(),
            None,
        ) {
            Ok(outcome) => r.diags.extend_from_slice(outcome.diagnostics()),
            Err(diag) => {
                r.code = EXIT_ERR;
                r.push_diag(diag);
            }
        }
    } else {
        persist_result(
            ctx,
            "glossary",
            &mut st,
            &mut r,
            &journal_session_token(ctx, kw),
        );
    }
    r
}

pub fn dispatch(ctx: &CliCtx, cmd: &str, pos: &[String], kw: &[(String, String)]) -> OpResult {
    match cmd {
        "init" => cmd_init(ctx, pos, kw),
        "add" => cmd_add(ctx, pos, kw),
        "set" => cmd_set(ctx, pos, kw),
        "field" => cmd_field(ctx, pos, kw),
        "link" => cmd_link(ctx, pos, kw),
        "unlink" => cmd_unlink(ctx, pos, kw),
        "evidence" => cmd_evidence(ctx, pos, kw),
        "fitness" => cmd_fitness(ctx, pos, kw),
        "renumber" => cmd_renumber(ctx, pos, kw),
        "resume" => cmd_resume(ctx, pos, kw),
        "handoff" => cmd_handoff(ctx, pos, kw),
        "revert" => cmd_revert(ctx, pos, kw),
        "undo" => cmd_undo(ctx, pos, kw),
        "glossary" => cmd_glossary(ctx, pos, kw),
        "archive" => crate::archive::cmd_archive(ctx, pos, kw),
        "distill" => crate::distill::cmd_distill(ctx, pos, kw),
        "revalidate" => crate::revalidate::cmd_revalidate(ctx, pos, kw),
        "render" => crate::render::cmd_render(ctx, pos, kw),
        "repair" => crate::check::cmd_repair(ctx, pos, kw),
        "check" => crate::check::cmd_check(ctx, pos, kw),
        "validate" => crate::validate::cmd_validate(ctx, pos, kw),
        "ready" => crate::packet::cmd_ready(ctx, pos, kw),
        "next" => crate::packet::cmd_next(ctx, pos, kw),
        "packet" => crate::packet::cmd_packet(ctx, pos, kw),
        "deps" => crate::report::cmd_deps(ctx, pos, kw),
        "impact" => crate::report::cmd_impact(ctx, pos, kw),
        "path" => crate::report::cmd_path(ctx, pos, kw),
        "triage" => crate::report::cmd_triage(ctx, pos, kw),
        "dor" => crate::report::cmd_dor(ctx, pos, kw),
        "show" => crate::report::cmd_show(ctx, pos, kw),
        "list" => crate::report::cmd_list(ctx, pos, kw),
        "status" => crate::report::cmd_status(ctx, pos, kw),
        "stats" => crate::stats::cmd_stats(ctx, pos, kw),
        "diff" => crate::lockdiff::cmd_diff(ctx, pos, kw),
        "log" => crate::report::cmd_log(ctx, pos, kw),
        "gate" => crate::gate::cmd_gate(ctx, pos, kw),
        "projects" => crate::projects::cmd_projects(ctx, pos, kw),
        "promote" => crate::projects::cmd_promote(ctx, pos, kw),
        _ => unknown_command_result(cmd),
    }
}

pub const COMMAND_NAMES: [&str; 38] = [
    "init",
    "add",
    "set",
    "field",
    "link",
    "unlink",
    "evidence",
    "fitness",
    "archive",
    "distill",
    "render",
    "repair",
    "ready",
    "next",
    "packet",
    "deps",
    "impact",
    "path",
    "triage",
    "dor",
    "show",
    "list",
    "check",
    "validate",
    "status",
    "stats",
    "diff",
    "log",
    "renumber",
    "resume",
    "handoff",
    "revert",
    "undo",
    "gate",
    "revalidate",
    "glossary",
    "projects",
    "promote",
];

pub fn unknown_command_result(cmd: &str) -> OpResult {
    let text = format!("unknown command {cmd}");
    let mut r = OpResult::fail_diag(
        EXIT_ERR,
        interface_error_with_user_value(text, "unknown command", "command", cmd),
    );
    r.raw_err.push_str(HELP);
    r
}

fn interface_error_with_user_value(
    text: String,
    fallback: &str,
    detail_key: &str,
    detail_value: &str,
) -> Diagnostic {
    Diagnostic::new(Severity::Error, Code::Interface, &text).unwrap_or_else(|_| {
        Diagnostic::error_details(
            Code::Interface,
            fallback,
            vec![(detail_key.to_string(), detail_value.to_string())],
        )
    })
}

pub const SESSION_READ_COMMANDS: [&str; 18] = [
    "ready", "next", "packet", "deps", "impact", "path", "dor", "triage", "show", "list", "check",
    "validate", "status", "diff", "log", "stats", "projects", "promote",
];

pub const SESSION_MUTATE_COMMANDS: [&str; 20] = [
    "init",
    "add",
    "set",
    "field",
    "link",
    "unlink",
    "evidence",
    "fitness",
    "archive",
    "distill",
    "repair",
    "render",
    "undo",
    "renumber",
    "resume",
    "handoff",
    "revert",
    "gate",
    "revalidate",
    "glossary",
];

const CANONICAL_READ_COMMANDS: [&str; 18] = [
    "check", "status", "ready", "next", "packet", "deps", "impact", "path", "dor", "triage",
    "show", "list", "log", "gate", "stats", "diff", "projects", "validate",
];

enum CliRequest {
    Immediate(OpResult),
    Dispatch {
        ctx: CliCtx,
        cmd: String,
        pos: Vec<String>,
        kw: Vec<(String, String)>,
        note: Option<Diagnostic>,
    },
}

fn is_global_arg(arg: &str) -> bool {
    let Some(option) = arg.strip_prefix("--") else {
        return false;
    };
    let name = option.split_once('=').map_or(option, |(name, _)| name);
    matches!(name, "root" | "quiet" | "json" | "no-render")
}

fn command_index(args: &[String]) -> Option<usize> {
    args.iter().position(|arg| !is_global_arg(arg))
}

fn string_entry(key: &str, value: impl Into<String>) -> (String, CommandValue) {
    (key.to_string(), CommandValue::String(value.into()))
}

fn canonical_mutation_data(
    ctx: &CliCtx,
    command: &str,
    pos: &[String],
    kw: &[(String, String)],
    result: &OpResult,
) -> Option<CommandValue> {
    if result.code != EXIT_OK || result.data.is_some() {
        return None;
    }

    let value = match command {
        "add" => {
            let id = result.out.trim();
            if id.is_empty() {
                return None;
            }
            CommandValue::dictionary(vec![
                string_entry("id", id),
                string_entry("kind", pos.first().cloned().unwrap_or_default()),
            ])
        }
        "set" => {
            let (key, value) = pos
                .get(1)
                .and_then(|assignment| assignment.split_once('='))
                .unwrap_or(("", ""));
            CommandValue::dictionary(vec![
                string_entry("id", pos.first().cloned().unwrap_or_default()),
                string_entry("key", key),
                string_entry("value", value),
            ])
        }
        "field" => CommandValue::dictionary(vec![
            string_entry("id", pos.first().cloned().unwrap_or_default()),
            string_entry("field", pos.get(1).cloned().unwrap_or_default()),
            string_entry("operation", pos.get(2).cloned().unwrap_or_default()),
            (
                "value".to_string(),
                pos.get(3)
                    .cloned()
                    .map(CommandValue::String)
                    .unwrap_or(CommandValue::Null),
            ),
        ]),
        "link" | "unlink" => CommandValue::dictionary(vec![
            string_entry("from", pos.first().cloned().unwrap_or_default()),
            string_entry("label", pos.get(1).cloned().unwrap_or_default()),
            string_entry("to", pos.get(2).cloned().unwrap_or_default()),
        ]),
        "evidence" => CommandValue::dictionary(vec![
            string_entry("work", pos.first().cloned().unwrap_or_default()),
            string_entry("text", pos.get(1).cloned().unwrap_or_default()),
        ]),
        "fitness" => CommandValue::dictionary(vec![
            string_entry("work", pos.first().cloned().unwrap_or_default()),
            string_entry("goal", pos.get(1).cloned().unwrap_or_default()),
            (
                "delta".to_string(),
                pos.get(2)
                    .and_then(|value| value.parse::<i64>().ok())
                    .map(CommandValue::Integer)
                    .unwrap_or(CommandValue::Null),
            ),
        ]),
        "renumber" => CommandValue::dictionary(vec![
            string_entry("from", pos.first().cloned().unwrap_or_default()),
            string_entry("to", kw_get(kw, "to").unwrap_or("")),
        ]),
        "resume" => CommandValue::dictionary(vec![
            string_entry("work", pos.first().cloned().unwrap_or_default()),
            string_entry("session", eff_token(ctx, kw)),
        ]),
        "handoff" => CommandValue::dictionary(vec![
            string_entry("work", pos.first().cloned().unwrap_or_default()),
            string_entry("session", kw_get(kw, "to").unwrap_or("")),
        ]),
        "revert" => CommandValue::dictionary(vec![
            string_entry("work", pos.first().cloned().unwrap_or_default()),
            string_entry("status", "ready"),
        ]),
        "undo" => CommandValue::dictionary(vec![(
            "steps".to_string(),
            CommandValue::Integer(
                kw_get(kw, "steps")
                    .and_then(|value| value.parse::<i64>().ok())
                    .unwrap_or(1)
                    .max(0),
            ),
        )]),
        "glossary" => CommandValue::dictionary(vec![
            string_entry("old", pos.get(1).cloned().unwrap_or_default()),
            string_entry("new", pos.get(2).cloned().unwrap_or_default()),
        ]),
        _ => return None,
    };
    Some(value)
}

fn cli_prepare(args: &[String]) -> CliRequest {
    if args.is_empty() {
        let mut r = OpResult::ok();
        r.out.push_str(HELP);
        return CliRequest::Immediate(r);
    }
    if matches!(args[0].as_str(), "-h" | "--help" | "help") {
        let mut r = OpResult::ok();
        r.out.push_str(HELP);
        return CliRequest::Immediate(r);
    }
    let Some(command_index) = command_index(args) else {
        return CliRequest::Immediate(unknown_command_result(&args[0]));
    };
    let cmd = args[command_index].clone();
    if !COMMAND_NAMES.contains(&cmd.as_str()) {
        return CliRequest::Immediate(unknown_command_result(&cmd));
    }
    let command_args: Vec<String> = args
        .iter()
        .enumerate()
        .filter(|(index, _)| *index != command_index)
        .map(|(_, arg)| arg.clone())
        .collect();
    let (mut ctx, pos, kw) = parse_args(&command_args);
    let root_given = command_args
        .iter()
        .any(|a| a == "--root" || a.starts_with("--root="));
    match crate::projects::resolve_root(ctx.root(), &kw, root_given) {
        Ok(Some(resolved)) => ctx.root = resolved,
        Ok(None) => {
            return CliRequest::Immediate(OpResult {
                code: EXIT_NOTFOUND,
                out: String::new(),
                diags: Vec::new(),
                raw_err: String::new(),
                journal: Vec::new(),
                data: None,
            })
        }
        Err(d) => return CliRequest::Immediate(OpResult::fail_diag(EXIT_NOTFOUND, d)),
    }
    let note = if cmd == "validate" {
        None
    } else {
        crate::projects::registry_note_open(ctx.root(), &cmd)
    };
    CliRequest::Dispatch {
        ctx,
        cmd,
        pos,
        kw,
        note,
    }
}

pub fn run_cli_session_locked(args: &[String]) -> OpResult {
    match cli_prepare(args) {
        CliRequest::Immediate(r) => r,
        CliRequest::Dispatch {
            ctx,
            cmd,
            pos,
            kw,
            note,
        } => crate::session_lock::with_session_locks_enabled(|| {
            let locked = if cmd == "promote" {
                Ok((dispatch(&ctx, &cmd, &pos, &kw), Vec::new()))
            } else if cmd == "validate" {
                with_unrecovered_shared(&ctx, || dispatch(&ctx, &cmd, &pos, &kw))
            } else if SESSION_READ_COMMANDS.contains(&cmd.as_str()) {
                with_recovered_shared(&ctx, || dispatch(&ctx, &cmd, &pos, &kw))
            } else if SESSION_MUTATE_COMMANDS.contains(&cmd.as_str()) {
                crate::session_lock::with_session_exclusive(&ctx, || {
                    match crate::transaction::recover(&ctx) {
                        Ok(()) => dispatch(&ctx, &cmd, &pos, &kw),
                        Err(diag) => OpResult::fail_diag(EXIT_ERR, diag),
                    }
                })
            } else {
                Ok((dispatch(&ctx, &cmd, &pos, &kw), Vec::new()))
            };
            let mut pre: Vec<Diagnostic> = Vec::new();
            if let Some(w) = note {
                pre.push(w);
            }
            let mut result = match locked {
                Ok((mut r, warnings)) => {
                    pre.extend(warnings);
                    if cmd == "validate" {
                        pre.append(&mut r.diags);
                        r = if ctx.json() {
                            crate::validate::finalize_json_result(r, pre)
                        } else {
                            crate::validate::finalize_text_result(r, pre)
                        };
                    } else {
                        pre.append(&mut r.diags);
                        r.diags = pre;
                    }
                    r
                }
                Err(t) => {
                    pre.extend(t.warnings);
                    pre.push(t.diag);
                    if cmd == "validate" {
                        if ctx.json() {
                            crate::validate::json_diagnostics_result(EXIT_GUARD, pre)
                        } else {
                            let mut result = OpResult {
                                code: EXIT_GUARD,
                                out: String::new(),
                                diags: Vec::new(),
                                raw_err: String::new(),
                                journal: Vec::new(),
                                data: None,
                            };
                            result = crate::validate::finalize_text_result(result, pre);
                            result
                        }
                    } else {
                        OpResult {
                            code: EXIT_GUARD,
                            out: String::new(),
                            diags: pre,
                            raw_err: String::new(),
                            journal: Vec::new(),
                            data: None,
                        }
                    }
                }
            };
            if let Some(data) = canonical_mutation_data(&ctx, &cmd, &pos, &kw, &result) {
                result.data = Some(Box::new(data));
            }
            if (CANONICAL_READ_COMMANDS.contains(&cmd.as_str())
                || SESSION_MUTATE_COMMANDS.contains(&cmd.as_str())
                || cmd == "promote")
                && cmd != "validate"
            {
                crate::ops::render_op_result(&cmd, ctx.json(), &mut result);
            }
            result
        }),
    }
}

fn with_unrecovered_shared(
    ctx: &impl CommandContext,
    operation: impl Fn() -> OpResult,
) -> Result<(OpResult, Vec<Diagnostic>), crate::session_lock::SessionLockTimeout> {
    let mut warnings = Vec::new();
    let shared = crate::session_lock::acquire_shared(ctx, &mut warnings)?;
    if let Err(diagnostic) = crate::session_lock::ensure_shared_ownership(ctx) {
        crate::session_lock::release_shared(shared);
        let result = if ctx.json() {
            crate::validate::json_failure_result(diagnostic)
        } else {
            OpResult::fail_diag(EXIT_ERR, diagnostic)
        };
        return Ok((result, warnings));
    }
    let mut result = operation();
    if let Err(diagnostic) = crate::session_lock::ensure_shared_ownership(ctx) {
        result = if ctx.json() {
            crate::validate::json_failure_result(diagnostic)
        } else {
            OpResult::fail_diag(EXIT_ERR, diagnostic)
        };
    }
    crate::session_lock::release_shared(shared);
    Ok((result, warnings))
}

fn with_recovered_shared(
    ctx: &impl CommandContext,
    operation: impl Fn() -> OpResult,
) -> Result<(OpResult, Vec<Diagnostic>), crate::session_lock::SessionLockTimeout> {
    let mut warnings = Vec::new();
    loop {
        let shared = crate::session_lock::acquire_shared(ctx, &mut warnings)?;
        if let Err(diagnostic) = crate::session_lock::ensure_shared_ownership(ctx) {
            crate::session_lock::release_shared(shared);
            return Ok((OpResult::fail_diag(EXIT_ERR, diagnostic), warnings));
        }
        if !crate::transaction::recovery_pending(ctx) {
            let mut result = operation();
            if let Err(diagnostic) = crate::session_lock::ensure_shared_ownership(ctx) {
                result = OpResult::fail_diag(EXIT_ERR, diagnostic);
            }
            crate::session_lock::release_shared(shared);
            return Ok((result, warnings));
        }
        crate::session_lock::release_shared(shared);
        let exclusive = crate::session_lock::acquire_exclusive(ctx, &mut warnings)?;
        let recovered = crate::transaction::recover(ctx);
        crate::session_lock::release_exclusive(exclusive);
        if let Err(diag) = recovered {
            return Ok((OpResult::fail_diag(EXIT_ERR, diag), warnings));
        }
    }
}

pub fn run_cli(args: &[String]) -> OpResult {
    run_cli_session_locked(args)
}
