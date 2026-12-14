use grove_core::{handle_message, run_cli, serialize, Kind, McpServer, Node, State, COMMAND_NAMES};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

static ENV_LOCK: Mutex<()> = Mutex::new(());

struct EnvGuard {
    saved: Vec<(&'static str, Option<String>)>,
}

impl EnvGuard {
    fn set(home: &Path) -> EnvGuard {
        let saved = vec![
            ("GROVE_HOME", std::env::var("GROVE_HOME").ok()),
            ("GROVE_PROJECT", std::env::var("GROVE_PROJECT").ok()),
            ("GROVE_SESSION", std::env::var("GROVE_SESSION").ok()),
        ];
        std::env::set_var("GROVE_HOME", home);
        std::env::remove_var("GROVE_PROJECT");
        std::env::remove_var("GROVE_SESSION");
        EnvGuard { saved }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        for (k, v) in &self.saved {
            match v {
                Some(v) => std::env::set_var(k, v),
                None => std::env::remove_var(k),
            }
        }
    }
}

fn temp_dir(tag: &str) -> PathBuf {
    static CTR: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = CTR.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let uniq = format!(
        "grove-mcptest-{tag}-{}-{n}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    let dir = std::env::temp_dir().join(uniq);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

struct Fixture {
    root: PathBuf,
    _home: PathBuf,
    _env: EnvGuard,
}

fn fixture(tag: &str) -> Fixture {
    let root = temp_dir(tag);
    let home = temp_dir(&format!("{tag}-home"));
    let env = EnvGuard::set(&home);
    Fixture {
        root,
        _home: home,
        _env: env,
    }
}

fn server(root: &Path) -> McpServer {
    McpServer::new(
        root.to_string_lossy().into_owned(),
        "mcp-test-token".to_string(),
    )
}

fn bind_role(s: &mut McpServer, role: &str, tools: &[&str]) {
    s.role = Some(role.to_string());
    s.scope.roles.insert(
        role.to_string(),
        grove_core::RoleScope {
            tools: tools.iter().map(|t| t.to_string()).collect(),
            instructions: None,
        },
    );
}

fn rpc(s: &mut McpServer, msg: &str) -> serde_json::Value {
    let resp = handle_message(s, msg).expect("expected a response");
    serde_json::from_str(&resp).expect("response must parse as JSON")
}

fn call(s: &mut McpServer, id: i64, name: &str, args: serde_json::Value) -> serde_json::Value {
    let msg = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":\"tools/call\",\"params\":{{\"name\":\"{name}\",\"arguments\":{args}}}}}"
    );
    rpc(s, &msg)
}

fn compile_validator_helper(home: &Path) -> PathBuf {
    let helper = home.join(if cfg!(windows) {
        "validator-helper.exe"
    } else {
        "validator-helper"
    });
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../core/tests/fixtures/external_validator_helper.rs");
    assert!(std::process::Command::new(
        std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into())
    )
    .arg(source)
    .arg("-o")
    .arg(&helper)
    .status()
    .unwrap()
    .success());
    helper
}

#[test]
fn mcp_write_uses_external_validator_transaction_seam() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let fixture = fixture("external-validator");
    assert_eq!(
        run_cli(&[
            "init".to_string(),
            format!("--root={}", fixture.root.display())
        ])
        .code,
        0
    );
    let managed = ["state.lock", "index.md", "journal.log", "glossary.md"];
    let before: Vec<_> = managed
        .iter()
        .map(|name| std::fs::read(fixture.root.join(".grove").join(name)).ok())
        .collect();
    std::fs::write(
        fixture._home.join("validators.toml"),
        "[[validators]]\nname=\"missing\"\ncommand=[\"grove-validator-that-does-not-exist\"]\n",
    )
    .unwrap();
    let mut server = server(&fixture.root);
    handshake(&mut server);
    let response = call(
        &mut server,
        9,
        "add",
        serde_json::json!({"kind":"q","title":"x"}),
    );
    assert!(is_error(&response));
    assert_eq!(
        response["result"]["structuredContent"]["diagnostics"][0]["code"],
        "SYSTEM"
    );
    let after: Vec<_> = managed
        .iter()
        .map(|name| std::fs::read(fixture.root.join(".grove").join(name)).ok())
        .collect();
    assert_eq!(after, before);
    assert!(!fixture.root.join(".grove/transaction").exists());
    assert!(!fixture.root.join(".grove/transaction-cleanup").exists());
}

#[test]
fn mcp_mutations_use_differential_findings_and_validate_uses_full_state() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let fixture = fixture("differential-validator");
    assert_eq!(
        run_cli(&[
            "init".to_string(),
            format!("--root={}", fixture.root.display())
        ])
        .code,
        0
    );
    assert_eq!(
        run_cli(&[
            "add".to_string(),
            "q".to_string(),
            "--title=POLICY_VIOLATION".to_string(),
            format!("--root={}", fixture.root.display())
        ])
        .code,
        0
    );
    let helper = compile_validator_helper(&fixture._home);
    let escaped = helper.to_string_lossy().replace('\\', "\\\\");
    std::fs::write(
        fixture._home.join("validators.toml"),
        format!(
            "[[validators]]\nname=\"differential\"\ncommand=[\"{escaped}\",\"differential\"]\n"
        ),
    )
    .unwrap();
    let mut server = server(&fixture.root);
    handshake(&mut server);

    let unrelated = call(
        &mut server,
        40,
        "add",
        serde_json::json!({"kind":"q","title":"unrelated"}),
    );
    assert!(!is_error(&unrelated));

    let managed = ["state.lock", "index.md", "journal.log", "glossary.md"];
    let before: Vec<_> = managed
        .iter()
        .map(|name| std::fs::read(fixture.root.join(".grove").join(name)).ok())
        .collect();
    let introduced = call(
        &mut server,
        41,
        "add",
        serde_json::json!({"kind":"q","title":"POLICY_VIOLATION"}),
    );
    assert!(is_error(&introduced));
    let introduced_report = &introduced["result"]["structuredContent"];
    assert_eq!(
        introduced_report["data"]["validators"][0]["details"][0]["details"]["severity"],
        "low"
    );
    assert_eq!(
        introduced_report["diagnostics"],
        serde_json::json!([{
            "severity": "error",
            "code": "INVARIANT",
            "issue": "external validator denied candidate"
        }])
    );
    assert!(!introduced_report.to_string().contains("diagnostic_000"));
    let after: Vec<_> = managed
        .iter()
        .map(|name| std::fs::read(fixture.root.join(".grove").join(name)).ok())
        .collect();
    assert_eq!(after, before);

    let validation = call(&mut server, 42, "validate", serde_json::json!({}));
    assert_eq!(validation["result"]["structuredContent"]["exitCode"], 3);
    let report = &validation["result"]["structuredContent"];
    let validator = &report["data"]["validators"][0];
    assert_eq!(validator.as_object().unwrap().len(), 3);
    assert_eq!(validator["name"], "differential");
    assert_eq!(validator["status"], "deny");
    assert_eq!(validator["details"][0].as_object().unwrap().len(), 2);
    assert_eq!(validator["details"][0]["issue"], "policy violation");
    assert_eq!(validator["details"][0]["details"]["severity"], "low");
}

#[test]
fn mcp_validate_matches_cli_exit_output_and_diagnostics() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let fixture = fixture("validate-parity");
    assert_eq!(
        run_cli(&[
            "init".to_string(),
            format!("--root={}", fixture.root.display())
        ])
        .code,
        0
    );
    let helper = compile_validator_helper(&fixture._home);
    let escaped = helper.to_string_lossy().replace('\\', "\\\\");
    let mut server = server(&fixture.root);
    handshake(&mut server);

    let pass = call(&mut server, 30, "validate", serde_json::json!({}));
    assert_eq!(pass["result"]["structuredContent"]["exitCode"], 0);
    assert_eq!(
        pass["result"]["structuredContent"]["data"]["validators"],
        serde_json::json!([])
    );
    assert_eq!(text_of(&pass), "Validators: []\n");
    assert_eq!(
        pass["result"]["structuredContent"]["diagnostics"],
        serde_json::json!([])
    );

    std::fs::write(
        fixture._home.join("validators.toml"),
        format!("[[validators]]\nname=\"deny\"\ncommand=[\"{escaped}\",\"deny\"]\n"),
    )
    .unwrap();
    let deny = call(&mut server, 31, "validate", serde_json::json!({}));
    assert_eq!(deny["result"]["structuredContent"]["exitCode"], 3);
    let deny_text = text_of(&deny);
    assert!(deny_text.contains("Name: deny"));
    assert!(deny_text.contains("Status: deny"));
    assert!(deny_text.contains("Issue: fixture denied"));
    assert_eq!(
        deny["result"]["structuredContent"]["data"]["validators"][0]["status"],
        "deny"
    );
    assert_eq!(
        deny["result"]["structuredContent"]["diagnostics"],
        serde_json::json!([])
    );

    std::fs::write(
        fixture._home.join("validators.toml"),
        "[[validators]]\nname=\"missing\"\ncommand=[\"grove-validator-that-does-not-exist\"]\n",
    )
    .unwrap();
    let failure = call(&mut server, 32, "validate", serde_json::json!({}));
    assert_eq!(failure["result"]["structuredContent"]["exitCode"], 1);
    let failure_text = text_of(&failure);
    assert!(failure_text.contains("Name: missing"));
    assert!(failure_text.contains("Status: error"));
    assert!(failure_text.contains("Code: SYSTEM"));
    assert!(failure_text.contains("external validator execution failed"));
    assert_eq!(
        failure["result"]["structuredContent"]["data"]["validators"][0]["status"],
        "error"
    );
    assert_eq!(
        failure["result"]["structuredContent"]["diagnostics"][0]["code"],
        "SYSTEM"
    );
}

fn handshake(s: &mut McpServer) {
    let r = rpc(
        s,
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-06-18\",\"capabilities\":{},\"clientInfo\":{\"name\":\"test\",\"version\":\"0\"}}}",
    );
    assert_eq!(r["result"]["serverInfo"]["name"], "grove-mcp");
    let instructions = r["result"]["instructions"].as_str().unwrap();
    assert!(instructions.contains("Start every session with the status and next tools"));
    assert!(handle_message(
        s,
        "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}"
    )
    .is_none());
}

fn text_of(v: &serde_json::Value) -> &str {
    v["result"]["content"][0]["text"].as_str().unwrap()
}

fn is_error(v: &serde_json::Value) -> bool {
    v["result"]["isError"].as_bool().unwrap()
}

fn structured_of(v: &serde_json::Value) -> &serde_json::Value {
    &v["result"]["structuredContent"]
}

fn assert_structured_envelope(v: &serde_json::Value) {
    let structured = structured_of(v);
    assert_eq!(structured.as_object().unwrap().len(), 5);
    assert_eq!(structured["version"], 1);
    assert!(structured["command"].is_string());
    assert!(structured["exitCode"].is_i64());
    assert!(structured["data"].is_object() || structured["data"].is_null());
    let diagnostics = structured["diagnostics"].as_array().unwrap();
    for diagnostic in diagnostics {
        let object = diagnostic.as_object().unwrap();
        assert!(object.len() == 3 || object.len() == 4);
        assert!(["error", "warning", "info"].contains(&diagnostic["severity"].as_str().unwrap()));
        assert!(["SYSTEM", "INTERFACE", "INVARIANT", "OPERATIONAL"]
            .contains(&diagnostic["code"].as_str().unwrap()));
        assert!(diagnostic["issue"].is_string());
        if !diagnostic["details"].is_null() {
            assert!(diagnostic["details"].is_object());
        }
    }
}

#[test]
fn malformed_json_returns_parse_error() {
    let _g = ENV_LOCK.lock().unwrap();
    let f = fixture("parse");
    let mut s = server(&f.root);
    let v = rpc(&mut s, "{not json");
    assert_eq!(v["jsonrpc"], "2.0");
    assert!(v["id"].is_null());
    assert_eq!(v["error"]["code"], -32700);
    assert!(v["error"]["message"]
        .as_str()
        .unwrap()
        .starts_with("error INTERFACE request could not be parsed\n  error="));
    assert_eq!(v["error"]["data"]["diagnostics"][0]["code"], "INTERFACE");
    assert!(v["error"]["data"]["diagnostics"][0]["details"]["error"].is_string());
}

#[test]
fn batch_request_is_rejected() {
    let _g = ENV_LOCK.lock().unwrap();
    let f = fixture("batch");
    let mut s = server(&f.root);
    let v = rpc(
        &mut s,
        "[{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}]",
    );
    assert!(v["id"].is_null());
    assert_eq!(v["error"]["code"], -32600);
}

#[test]
fn unknown_method_returns_method_not_found() {
    let _g = ENV_LOCK.lock().unwrap();
    let f = fixture("method");
    let mut s = server(&f.root);
    let v = rpc(
        &mut s,
        "{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"bogus/thing\"}",
    );
    assert_eq!(v["id"], 7);
    assert_eq!(v["error"]["code"], -32601);
}

#[test]
fn notifications_never_get_responses() {
    let _g = ENV_LOCK.lock().unwrap();
    let f = fixture("notif");
    let mut s = server(&f.root);
    assert!(handle_message(
        &mut s,
        "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}"
    )
    .is_none());
    assert!(handle_message(&mut s, "{\"jsonrpc\":\"2.0\",\"method\":\"tools/list\"}").is_none());
    assert!(handle_message(&mut s, "{\"jsonrpc\":\"2.0\",\"method\":\"bogus/thing\"}").is_none());
    assert!(handle_message(&mut s, "   ").is_none());
}

#[test]
fn initialize_handshake_shape_and_negotiation() {
    let _g = ENV_LOCK.lock().unwrap();
    let f = fixture("init-shake");
    let mut s = server(&f.root);
    let v = rpc(
        &mut s,
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2024-11-05\"}}",
    );
    assert_eq!(v["id"], 1);
    assert_eq!(v["result"]["protocolVersion"], "2024-11-05");
    assert!(v["result"]["capabilities"]["tools"].is_object());
    assert_eq!(v["result"]["serverInfo"]["name"], "grove-mcp");
    assert!(v["result"]["serverInfo"]["version"].is_string());
    let v2 = rpc(
        &mut s,
        "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"1999-01-01\"}}",
    );
    assert_eq!(v2["result"]["protocolVersion"], "2025-06-18");
}

#[test]
fn requests_before_initialized_are_refused() {
    let _g = ENV_LOCK.lock().unwrap();
    let f = fixture("gate32002");
    let mut s = server(&f.root);
    let v = rpc(
        &mut s,
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}",
    );
    assert_eq!(v["error"]["code"], -32002);
    let v = rpc(&mut s, "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}");
    assert!(v["result"].is_object());
    rpc(
        &mut s,
        "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-06-18\"}}",
    );
    let v = rpc(
        &mut s,
        "{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"tools/list\"}",
    );
    assert_eq!(v["error"]["code"], -32002);
    assert!(handle_message(
        &mut s,
        "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}"
    )
    .is_none());
    let v = rpc(
        &mut s,
        "{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"tools/list\"}",
    );
    assert!(v["result"]["tools"].is_array());
}

#[test]
fn tools_list_covers_all_commands_with_valid_schemas() {
    let _g = ENV_LOCK.lock().unwrap();
    let f = fixture("toolslist");
    let mut s = server(&f.root);
    handshake(&mut s);
    let v = rpc(
        &mut s,
        "{\"jsonrpc\":\"2.0\",\"id\":9,\"method\":\"tools/list\"}",
    );
    let tools = v["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), COMMAND_NAMES.len());
    let mut names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    names.sort_unstable();
    let mut expected: Vec<&str> = COMMAND_NAMES.to_vec();
    expected.sort_unstable();
    assert_eq!(names, expected);
    for t in tools {
        assert!(
            t["description"].as_str().unwrap().len() > 3,
            "{}",
            t["name"]
        );
        assert!(
            t["title"].as_str().unwrap().len() > 3,
            "{}: title missing or too short",
            t["name"]
        );
        assert!(t["annotations"].is_object(), "{}", t["name"]);
        assert!(
            t["annotations"]["openWorldHint"].is_boolean()
                && t["annotations"]["readOnlyHint"].is_boolean()
                && t["annotations"]["destructiveHint"].is_boolean()
                && t["annotations"]["idempotentHint"].is_boolean(),
            "{}: annotation hints must be booleans",
            t["name"]
        );
        assert_eq!(t["inputSchema"]["type"], "object");
        assert!(t["inputSchema"]["properties"].is_object(), "{}", t["name"]);
        assert!(t["inputSchema"]["required"].is_array(), "{}", t["name"]);
        let schema = &t["outputSchema"];
        assert_eq!(schema["type"], "object", "{}", t["name"]);
        assert_eq!(schema["additionalProperties"], false, "{}", t["name"]);
        assert_eq!(
            schema["required"],
            serde_json::json!(["version", "command", "exitCode", "data", "diagnostics"]),
            "{}",
            t["name"]
        );
        assert_eq!(schema["properties"].as_object().unwrap().len(), 5);
        assert_eq!(schema["properties"]["version"]["const"], 1);
        assert_eq!(schema["properties"]["command"]["type"], "string");
        assert_eq!(
            schema["properties"]["command"]["const"], t["name"],
            "{}",
            t["name"]
        );
        assert_eq!(
            schema["properties"]["data"]["anyOf"][1],
            serde_json::json!({"type": "null"})
        );
        assert_eq!(schema["properties"]["exitCode"]["type"], "integer");
        let diagnostic = &schema["properties"]["diagnostics"]["items"];
        assert_eq!(diagnostic["type"], "object");
        assert_eq!(diagnostic["additionalProperties"], false);
        assert_eq!(
            diagnostic["required"],
            serde_json::json!(["severity", "code", "issue"])
        );
        assert_eq!(
            diagnostic["properties"]["details"],
            serde_json::json!({
                "type": "object",
                "additionalProperties": {"type": "string"}
            })
        );
    }
    let find = |n: &str| tools.iter().find(|t| t["name"] == n).unwrap().clone();
    let legacy_phrases = [
        "markdown",
        "tab-separated",
        "plain text",
        "table",
        "worksheet",
        "one line",
        "per line",
        "nothing is printed",
        "no output",
    ];
    for tool in tools {
        let description = tool["description"].as_str().unwrap();
        let normalized = description.to_ascii_lowercase();
        assert!(
            description.contains("canonical NestedText"),
            "{}: description does not identify canonical text content",
            tool["name"]
        );
        for phrase in legacy_phrases {
            assert!(
                !normalized.contains(phrase),
                "{}: description contains legacy presentation phrase {phrase:?}",
                tool["name"]
            );
        }
    }
    assert_eq!(
        find("ready")["description"],
        "List work items in status ready, critical-path first. Canonical data contains rows with id, title and critical; text content is canonical NestedText. Use this for the whole queue; use next when you want a single recommendation, or packet for one item's full context."
    );
    assert_eq!(
        find("packet")["description"],
        "Fetch the full execution context for one work item. Canonical data contains work, goals, fitness, rationale, reproduction, hypothesis, exit and acceptance criteria, evidence strategy, plan, evidence, linked decisions, dependencies and readiness; text content is canonical NestedText. Fetch this before starting or resuming any work item; next returns the same context only for its single proposal, and show returns the node record without execution context. cone=true adds multi-hop structural context over blocks edges (cone-depth default 4, cone-max default 50 nodes); deps returns just the blocker ids. An unknown id fails with `not found` (exit 5)."
    );
    assert_eq!(
        find("list")["description"],
        "List nodes filtered by required kind (g, w, d, q, b, t, y or a). Canonical data contains kind and rows with id, status, title and optional cynefin, plus applied filters; text content is canonical NestedText. Optional status and cynefin filters (cynefin = the clear/complicated/complex/chaotic complexity class) narrow the set. show returns one record in full; status summarises the whole project."
    );
    assert_eq!(
        find("status")["description"],
        "Summarise the current project. Canonical data contains progress, alignment_triggers and invariants; text content is canonical NestedText. stats is the historical counterpart; check is pass-or-fail on invariants."
    );
    let ready_data = &find("ready")["outputSchema"]["properties"]["data"]["anyOf"][0];
    assert_eq!(ready_data["required"], serde_json::json!(["rows"]));
    assert!(ready_data["properties"].get("items").is_none());
    let dor_data = &find("dor")["outputSchema"]["properties"]["data"]["anyOf"][0];
    assert_eq!(
        dor_data["required"],
        serde_json::json!(["work", "conjuncts", "ready"])
    );
    assert!(dor_data["properties"].get("dor").is_none());
    let projects_data = &find("projects")["outputSchema"]["properties"]["data"]["anyOf"][0];
    assert_eq!(projects_data["required"], serde_json::json!(["rows"]));
    assert!(projects_data["properties"].get("projects").is_none());
    let project_row = &projects_data["properties"]["rows"]["items"];
    assert_eq!(
        project_row["required"],
        serde_json::json!(["name", "path", "created", "last_opened"])
    );
    assert_eq!(project_row["additionalProperties"], false);
    let check_data = &find("check")["outputSchema"]["properties"]["data"]["anyOf"][0];
    assert_eq!(check_data["required"], serde_json::json!(["ok", "details"]));
    assert_eq!(check_data["additionalProperties"], false);
    let check_detail = &check_data["properties"]["details"]["items"];
    assert_eq!(
        check_detail["required"],
        serde_json::json!(["severity", "code", "issue"])
    );
    assert_eq!(check_detail["additionalProperties"], false);
    assert_eq!(
        check_detail["properties"]["details"]["additionalProperties"],
        serde_json::json!({"type": "string"})
    );
    assert!(check_data["properties"].get("errors").is_none());
    let status_data = &find("status")["outputSchema"]["properties"]["data"]["anyOf"][0];
    assert_eq!(
        status_data["required"],
        serde_json::json!(["progress", "alignment_triggers", "invariants"])
    );
    assert_eq!(status_data["additionalProperties"], false);
    let progress = &status_data["properties"]["progress"]["items"];
    assert_eq!(
        progress["required"],
        serde_json::json!([
            "id",
            "title",
            "session",
            "stale_for_agent",
            "session_detail",
            "options_hint"
        ])
    );
    assert_eq!(progress["additionalProperties"], false);
    let invariants = &status_data["properties"]["invariants"];
    assert_eq!(invariants["required"], serde_json::json!(["ok", "details"]));
    assert_eq!(invariants["additionalProperties"], false);
    assert!(invariants["properties"].get("findings").is_none());
    assert_eq!(
        invariants["properties"]["details"]["items"]["properties"]["details"]
            ["additionalProperties"],
        serde_json::json!({"type": "string"})
    );
    let validate_data = &find("validate")["outputSchema"]["properties"]["data"]["anyOf"][0];
    assert_eq!(validate_data["required"], serde_json::json!(["validators"]));
    assert_eq!(validate_data["additionalProperties"], false);
    let validator = &validate_data["properties"]["validators"]["items"];
    assert_eq!(
        validator["required"],
        serde_json::json!(["name", "status", "details"])
    );
    assert_eq!(validator["additionalProperties"], false);
    assert_eq!(
        validator["properties"]["status"]["enum"],
        serde_json::json!(["allow", "deny", "error"])
    );
    let validator_detail = &validator["properties"]["details"]["items"];
    assert_eq!(validator_detail["required"], serde_json::json!(["issue"]));
    assert_eq!(validator_detail["additionalProperties"], false);
    assert_eq!(
        validator_detail["properties"]["details"]["additionalProperties"],
        serde_json::json!({"type": "string"})
    );
    let show = find("show");
    assert_eq!(show["annotations"]["readOnlyHint"], true);
    assert_eq!(show["annotations"]["idempotentHint"], true);
    let undo = find("undo");
    assert_eq!(undo["annotations"]["destructiveHint"], true);
    let init = find("init");
    assert_eq!(init["annotations"]["readOnlyHint"], false);
    let add = find("add");
    let add_req: Vec<&str> = add["inputSchema"]["required"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap())
        .collect();
    assert_eq!(add_req, ["kind", "title"]);
    assert_eq!(
        add["inputSchema"]["properties"]["kind"]["enum"]
            .as_array()
            .unwrap()
            .len(),
        8
    );
    assert!(add["inputSchema"]["properties"]["goals"].is_object());
    assert!(add["inputSchema"]["properties"]["surface"].is_object());
    let set = find("set");
    let set_req: Vec<&str> = set["inputSchema"]["required"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap())
        .collect();
    assert_eq!(set_req, ["id", "key", "value"]);
    let packet = find("packet");
    let packet_req: Vec<&str> = packet["inputSchema"]["required"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap())
        .collect();
    assert_eq!(packet_req, ["id"]);
    assert_eq!(
        packet["inputSchema"]["properties"]["cone"]["type"],
        "boolean"
    );
    assert_eq!(
        packet["inputSchema"]["properties"]["cone_depth"]["type"],
        "integer"
    );
    assert_eq!(
        packet["inputSchema"]["properties"]["cone_max"]["type"],
        "integer"
    );
}

#[test]
fn projects_returns_rows_through_mcp() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let fixture = fixture("projects");
    std::fs::write(
        fixture._home.join("projects.toml"),
        "[[projects]]\nname = \"first\"\npath = \"/first\"\ncreated = \"2031-01-01T00:00:00Z\"\nlast_opened = \"2031-01-02T00:00:00Z\"\n\n[[projects]]\nname = \"second\"\npath = \"/second\"\ncreated = \"2031-01-03T00:00:00Z\"\nlast_opened = \"2031-01-04T00:00:00Z\"\n",
    )
    .unwrap();
    let mut server = server(&fixture.root);
    handshake(&mut server);

    let response = call(&mut server, 10, "projects", serde_json::json!({}));
    let data = &response["result"]["structuredContent"]["data"];
    assert_eq!(
        data,
        &serde_json::json!({
            "rows": [
                {
                    "name": "first",
                    "path": "/first",
                    "created": "2031-01-01T00:00:00Z",
                    "last_opened": "2031-01-02T00:00:00Z"
                },
                {
                    "name": "second",
                    "path": "/second",
                    "created": "2031-01-03T00:00:00Z",
                    "last_opened": "2031-01-04T00:00:00Z"
                }
            ]
        })
    );
    assert!(data.get("projects").is_none());
    assert_eq!(
        response["result"]["content"][0]["text"],
        "Rows:\n    -\n        Name: first\n        Path: /first\n        Created: 2031-01-01T00:00:00Z\n        Last opened: 2031-01-02T00:00:00Z\n    -\n        Name: second\n        Path: /second\n        Created: 2031-01-03T00:00:00Z\n        Last opened: 2031-01-04T00:00:00Z\n"
    );
}

#[test]
fn structured_results_are_canonical_command_envelopes() {
    let _g = ENV_LOCK.lock().unwrap();
    let f = fixture("structured-output");
    let mut s = server(&f.root);
    handshake(&mut s);
    init_project(&mut s, 10);

    let created = call(
        &mut s,
        11,
        "add",
        serde_json::json!({"kind": "a", "title": "Structured area"}),
    );
    assert_eq!(structured_of(&created)["command"], "add");
    assert_eq!(structured_of(&created)["data"]["id"], "A-01");
    assert_eq!(structured_of(&created)["data"]["kind"], "a");
    assert_eq!(text_of(&created), "ID: A-01\nKind: a\n");

    let shown = call(&mut s, 12, "show", serde_json::json!({"id": "A-01"}));
    assert_eq!(
        structured_of(&shown)["data"]["record"]["title"],
        "Structured area"
    );
    assert!(text_of(&shown).contains("Structured area"));
    let cli_shown = run_cli(&[
        "show".to_string(),
        "A-01".to_string(),
        format!("--root={}", f.root.display()),
    ]);
    assert_eq!(text_of(&shown), cli_shown.out);

    let status = call(&mut s, 13, "status", serde_json::json!({}));
    assert!(structured_of(&status)["data"]["progress"].is_array());
    assert_eq!(
        structured_of(&status)["data"]["invariants"],
        serde_json::json!({"ok": true, "details": []})
    );
    assert!(text_of(&status).starts_with("Progress:"));

    let check = call(&mut s, 14, "check", serde_json::json!({}));
    assert_eq!(structured_of(&check)["data"]["ok"], true);
    assert!(structured_of(&check)["data"].get("errors").is_none());
    assert_eq!(
        structured_of(&check)["data"]["details"],
        serde_json::json!([])
    );
    assert!(structured_of(&check)["diagnostics"]
        .as_array()
        .unwrap()
        .is_empty());
    assert_eq!(text_of(&check), "Ok: true\nDetails: []\n");
    let cli_check = run_cli(&["check".to_string(), format!("--root={}", f.root.display())]);
    assert_eq!(text_of(&check), cli_check.out);

    let missing = call(&mut s, 15, "show", serde_json::json!({"id": "A-99"}));
    assert!(is_error(&missing));
    assert!(structured_of(&missing)["data"].is_null());
    assert_eq!(structured_of(&missing)["exitCode"], 5);
    assert_eq!(
        structured_of(&missing)["diagnostics"][0]["code"],
        "INTERFACE"
    );

    for response in [&created, &shown, &status, &check, &missing] {
        assert_structured_envelope(response);
    }
}

#[test]
fn check_and_status_runtime_details_preserve_nested_string_maps() {
    let _g = ENV_LOCK.lock().unwrap();
    let fixture = fixture("runtime-details");
    let mut server = server(&fixture.root);
    handshake(&mut server);
    init_project(&mut server, 10);
    let mut state = State::default();
    for index in 1..=3 {
        let id = format!("W-{index:02}");
        let mut work = Node::new(Kind::W, id.clone());
        work.title = format!("Work {index}");
        work.status = "progress".to_string();
        work.wtype = Some("feature".to_string());
        work.cynefin = Some("clear".to_string());
        state.nodes.insert(id, work);
    }
    std::fs::write(fixture.root.join(".grove/state.lock"), serialize(&state)).unwrap();

    let check = call(&mut server, 11, "check", serde_json::json!({}));
    assert!(is_error(&check));
    let check_data = &structured_of(&check)["data"];
    assert_eq!(check_data.as_object().unwrap().len(), 2);
    assert!(check_data.get("ok").is_some());
    assert!(check_data.get("details").is_some());
    let check_wip = check_data["details"]
        .as_array()
        .unwrap()
        .iter()
        .find(|detail| detail["issue"] == "WIP count exceeds the limit")
        .unwrap();
    assert_eq!(
        check_wip["details"],
        serde_json::json!({"wip": "3", "limit": "2"})
    );

    let status = call(&mut server, 12, "status", serde_json::json!({}));
    assert!(!is_error(&status));
    let invariants = &structured_of(&status)["data"]["invariants"];
    assert_eq!(invariants.as_object().unwrap().len(), 2);
    assert!(invariants.get("ok").is_some());
    assert!(invariants.get("details").is_some());
    let status_wip = invariants["details"]
        .as_array()
        .unwrap()
        .iter()
        .find(|detail| detail["issue"] == "WIP count exceeds the limit")
        .unwrap();
    assert_eq!(
        status_wip["details"],
        serde_json::json!({"wip": "3", "limit": "2"})
    );
}

#[test]
fn tools_call_unknown_tool_and_argument_validation() {
    let _g = ENV_LOCK.lock().unwrap();
    let f = fixture("callvalid");
    let mut s = server(&f.root);
    handshake(&mut s);
    let v = call(&mut s, 1, "bogus", serde_json::json!({}));
    assert_eq!(v["error"]["code"], -32602);
    let v = call(
        &mut s,
        2,
        "add",
        serde_json::json!({"kind": "a", "title": "x", "bogus": 1}),
    );
    assert!(v["error"].is_null());
    assert!(is_error(&v));
    let t = text_of(&v);
    assert!(t.contains("Code: INTERFACE"), "{t}");
    assert!(t.contains("Issue: unknown arguments"), "{t}");
    assert!(t.contains("Unknown: bogus"), "{t}");
    assert!(t.contains("kind"), "{t}");
    assert!(t.contains("title"), "{t}");
    assert_eq!(v["result"]["structuredContent"]["exitCode"], 1);
    assert_eq!(
        v["result"]["structuredContent"]["diagnostics"][0]["code"],
        "INTERFACE"
    );
    let v = call(&mut s, 3, "add", serde_json::json!({"title": "x"}));
    assert!(is_error(&v));
    assert!(text_of(&v).contains("Issue: missing required arguments"));
    assert!(text_of(&v).contains("Missing: kind"));
    let v = rpc(
        &mut s,
        "{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"tools/call\",\"params\":{\"name\":\"add\",\"arguments\":[1]}}",
    );
    assert_eq!(v["error"]["code"], -32602);
}

#[test]
fn removed_tools_are_absent_and_rejected_by_roleless_and_role_bound_servers() {
    let _g = ENV_LOCK.lock().unwrap();
    let f = fixture("removed-tools");
    let mut roleless = server(&f.root);
    handshake(&mut roleless);
    let listed = rpc(
        &mut roleless,
        "{\"jsonrpc\":\"2.0\",\"id\":9,\"method\":\"tools/list\"}",
    );
    let tools = listed["result"]["tools"].as_array().unwrap();

    for (index, name) in ["skill", "specification", "graph"].iter().enumerate() {
        assert!(tools.iter().all(|tool| tool["name"] != *name));
        let response = call(
            &mut roleless,
            i64::try_from(index).unwrap() + 10,
            name,
            serde_json::json!({}),
        );
        assert_eq!(response["error"]["code"], -32602);
    }

    let mut role_bound = server(&f.root);
    bind_role(
        &mut role_bound,
        "removed",
        &["skill", "specification", "graph"],
    );
    handshake(&mut role_bound);
    let listed = rpc(
        &mut role_bound,
        "{\"jsonrpc\":\"2.0\",\"id\":20,\"method\":\"tools/list\"}",
    );
    assert!(listed["result"]["tools"].as_array().unwrap().is_empty());

    for (index, name) in ["skill", "specification", "graph"].iter().enumerate() {
        let response = call(
            &mut role_bound,
            i64::try_from(index).unwrap() + 21,
            name,
            serde_json::json!({}),
        );
        assert_eq!(response["error"]["code"], -32602);
    }
}

fn init_project(s: &mut McpServer, id: i64) {
    let v = call(s, id, "init", serde_json::json!({}));
    assert!(!is_error(&v), "{}", text_of(&v));
}

#[test]
fn tools_call_maps_arguments_to_cli() {
    let _g = ENV_LOCK.lock().unwrap();
    let f = fixture("argvmap");
    let mut s = server(&f.root);
    handshake(&mut s);
    init_project(&mut s, 10);
    let v = call(
        &mut s,
        11,
        "add",
        serde_json::json!({"kind": "a", "title": "Area one"}),
    );
    assert_eq!(text_of(&v), "ID: A-01\nKind: a\n");
    let v = call(
        &mut s,
        12,
        "add",
        serde_json::json!({"kind": "g", "title": "Goal one", "area": "A-01", "fitness_kind": "manual"}),
    );
    assert_eq!(text_of(&v), "ID: G-01\nKind: g\n");
    let v = call(
        &mut s,
        13,
        "add",
        serde_json::json!({
            "kind": "w",
            "title": "Map the argv",
            "type": "feature",
            "cynefin": "clear",
            "goals": "G-01",
            "surface": "src/a.rs,src/b.rs"
        }),
    );
    assert_eq!(text_of(&v), "ID: W-01\nKind: w\n");
    let v = call(&mut s, 14, "show", serde_json::json!({"id": "W-01"}));
    let shown = text_of(&v).to_string();
    assert!(shown.contains("Map the argv"), "{shown}");
    assert!(shown.contains("G-01"), "{shown}");
    assert!(shown.contains("src/a.rs"), "{shown}");
    let v = call(
        &mut s,
        15,
        "field",
        serde_json::json!({"id": "W-01", "field": "ac", "op": "add", "value": "acceptance here"}),
    );
    assert!(!is_error(&v), "{}", text_of(&v));
    let v = call(
        &mut s,
        16,
        "fitness",
        serde_json::json!({"id": "W-01", "goal": "G-01", "delta": 1}),
    );
    assert!(!is_error(&v), "{}", text_of(&v));
    let v = call(
        &mut s,
        17,
        "evidence",
        serde_json::json!({"id": "W-01", "text": "evidence line"}),
    );
    assert!(!is_error(&v), "{}", text_of(&v));
    let v = call(
        &mut s,
        18,
        "set",
        serde_json::json!({"id": "W-01", "key": "status", "value": "ready"}),
    );
    assert!(!is_error(&v), "{}", text_of(&v));
    let v = call(&mut s, 19, "show", serde_json::json!({"id": "W-01"}));
    let shown = text_of(&v).to_string();
    assert!(shown.contains("ready"), "{shown}");
    assert!(shown.contains("acceptance here"), "{shown}");
    assert!(shown.contains("evidence line"), "{shown}");
    let v = call(
        &mut s,
        20,
        "packet",
        serde_json::json!({"id": "W-01", "cone": true, "cone_depth": 2, "cone_max": 10}),
    );
    assert!(!is_error(&v), "{}", text_of(&v));
    assert!(text_of(&v).contains("Backward"), "{}", text_of(&v));
    let v = call(&mut s, 21, "dor", serde_json::json!({"id": "W-01"}));
    assert!(v["result"]["structuredContent"]["data"]["ready"].is_boolean());
    assert!(v["result"]["structuredContent"]["data"]
        .get("dor")
        .is_none());
    let v = call(&mut s, 22, "ready", serde_json::json!({}));
    assert!(v["result"]["structuredContent"]["data"]["rows"].is_array());
    assert!(v["result"]["structuredContent"]["data"]
        .get("items")
        .is_none());
    let v = call(&mut s, 23, "check", serde_json::json!({}));
    assert!(!is_error(&v), "{}", text_of(&v));
    assert!(text_of(&v).contains("Ok"), "{}", text_of(&v));
    let v = call(&mut s, 24, "stats", serde_json::json!({}));
    assert!(!is_error(&v), "{}", text_of(&v));
    assert!(text_of(&v).contains("Cycle time:"), "{}", text_of(&v));
}

#[test]
fn guard_refusal_is_tool_error_not_protocol_error() {
    let _g = ENV_LOCK.lock().unwrap();
    let f = fixture("guard");
    let mut s = server(&f.root);
    handshake(&mut s);
    init_project(&mut s, 10);
    let v = call(
        &mut s,
        11,
        "add",
        serde_json::json!({"kind": "a", "title": "Area"}),
    );
    assert_eq!(text_of(&v), "ID: A-01\nKind: a\n");
    let v = call(
        &mut s,
        12,
        "add",
        serde_json::json!({"kind": "g", "title": "Goal", "area": "A-01", "fitness_kind": "manual"}),
    );
    assert_eq!(text_of(&v), "ID: G-01\nKind: g\n");
    let v = call(
        &mut s,
        13,
        "add",
        serde_json::json!({"kind": "w", "title": "Not ready", "type": "feature", "cynefin": "clear", "goals": "G-01"}),
    );
    assert_eq!(text_of(&v), "ID: W-01\nKind: w\n");
    let v = call(
        &mut s,
        14,
        "set",
        serde_json::json!({"id": "W-01", "key": "status", "value": "progress"}),
    );
    assert!(v["error"].is_null(), "{v}");
    assert!(is_error(&v));
    let t = text_of(&v);
    assert!(t.contains("Code: INVARIANT"), "{t}");
    assert!(t.contains("DoR"), "{t}");
    assert!(!t.contains("exit code"), "{t}");
    assert!(!t.contains("--- stderr ---"), "{t}");
    assert_eq!(v["result"]["structuredContent"]["exitCode"], 4);
    assert_eq!(
        v["result"]["structuredContent"]["diagnostics"][0]["code"],
        "INVARIANT"
    );
}

#[test]
fn four_diagnostic_categories_flow_through_real_tool_calls() {
    let _g = ENV_LOCK.lock().unwrap();
    let f = fixture("four-codes");
    let mut s = server(&f.root);
    handshake(&mut s);

    let v = call(&mut s, 10, "init", serde_json::json!({}));
    assert!(!is_error(&v), "{}", text_of(&v));
    assert!(text_of(&v).starts_with("Diagnostics:"));
    assert!(text_of(&v).contains("Code: OPERATIONAL"));
    assert!(text_of(&v).contains("Issue: initialised"));

    let v = call(&mut s, 11, "init", serde_json::json!({}));
    assert!(is_error(&v));
    let system = text_of(&v);
    assert!(
        system.starts_with("Diagnostics:")
            && system.contains("Code: SYSTEM")
            && system.contains("Issue: lock already exists"),
        "{system}"
    );
    assert!(!system.contains("exit code"), "{system}");
    assert!(!system.contains("--- stderr ---"), "{system}");
    assert_eq!(v["result"]["structuredContent"]["exitCode"], 1);
    assert_eq!(
        v["result"]["structuredContent"]["diagnostics"][0]["code"],
        "SYSTEM"
    );

    let v = call(
        &mut s,
        12,
        "set",
        serde_json::json!({"id": "W-99", "key": "status", "value": "ready"}),
    );
    assert!(is_error(&v));
    let interface = text_of(&v);
    assert!(
        interface.starts_with("Diagnostics:")
            && interface.contains("Code: INTERFACE")
            && interface.contains("Issue: not found W-99"),
        "{interface}"
    );
    assert!(!interface.contains("exit code"), "{interface}");
    assert_eq!(v["result"]["structuredContent"]["exitCode"], 5);
    assert_eq!(
        v["result"]["structuredContent"]["diagnostics"][0]["code"],
        "INTERFACE"
    );

    let v = call(
        &mut s,
        13,
        "add",
        serde_json::json!({"kind": "d", "title": "Decision"}),
    );
    assert_eq!(text_of(&v), "ID: D-01\nKind: d\n");
    let v = call(
        &mut s,
        14,
        "set",
        serde_json::json!({"id": "D-01", "key": "status", "value": "accepted"}),
    );
    assert!(!is_error(&v), "{}", text_of(&v));
    let v = call(
        &mut s,
        15,
        "set",
        serde_json::json!({"id": "D-01", "key": "title", "value": "Changed"}),
    );
    assert!(is_error(&v));
    let invariant = text_of(&v);
    assert!(
        invariant.starts_with("Diagnostics:")
            && invariant.contains("Code: INVARIANT")
            && invariant.contains("Issue: decision D-01 is accepted"),
        "{invariant}"
    );
    assert!(!invariant.contains("grove undo"), "{invariant}");

    let v = call(&mut s, 16, "check", serde_json::json!({}));
    assert!(!is_error(&v), "{}", text_of(&v));
    assert_eq!(text_of(&v), "Ok: true\nDetails: []\n");
}

#[test]
fn scripted_session_drives_full_work_loop() {
    let _g = ENV_LOCK.lock().unwrap();
    let f = fixture("fullloop");
    let mut s = server(&f.root);
    handshake(&mut s);
    let token = "mcp-loop-session";
    s.session = token.to_string();
    let mut id = 100;
    let mut step = |s: &mut McpServer, name: &str, args: serde_json::Value| -> serde_json::Value {
        id += 1;
        let v = call(s, id, name, args);
        assert_eq!(v["jsonrpc"], "2.0", "{v}");
        assert_eq!(v["id"], id, "{v}");
        assert!(v["result"].is_object(), "{v}");
        v
    };
    let v = step(&mut s, "init", serde_json::json!({}));
    assert!(!is_error(&v), "{}", text_of(&v));
    let v = step(
        &mut s,
        "add",
        serde_json::json!({"kind": "a", "title": "Loop area"}),
    );
    assert_eq!(text_of(&v), "ID: A-01\nKind: a\n");
    let v = step(
        &mut s,
        "add",
        serde_json::json!({"kind": "g", "title": "Loop goal", "area": "A-01", "fitness_kind": "manual"}),
    );
    assert_eq!(text_of(&v), "ID: G-01\nKind: g\n");
    let v = step(
        &mut s,
        "add",
        serde_json::json!({"kind": "w", "title": "Loop work", "type": "feature", "cynefin": "clear", "goals": "G-01"}),
    );
    assert_eq!(text_of(&v), "ID: W-01\nKind: w\n");
    for field in ["ac", "hypothesis", "evidence_strategy"] {
        let v = step(
            &mut s,
            "field",
            serde_json::json!({"id": "W-01", "field": field, "op": "add", "value": "x"}),
        );
        assert!(!is_error(&v), "{field}: {}", text_of(&v));
    }
    let v = step(
        &mut s,
        "fitness",
        serde_json::json!({"id": "W-01", "goal": "G-01", "delta": 1}),
    );
    assert!(!is_error(&v), "{}", text_of(&v));
    let v = step(
        &mut s,
        "set",
        serde_json::json!({"id": "W-01", "key": "status", "value": "ready"}),
    );
    assert!(!is_error(&v), "{}", text_of(&v));
    let v = step(
        &mut s,
        "set",
        serde_json::json!({"id": "W-01", "key": "status", "value": "progress"}),
    );
    assert!(!is_error(&v), "{}", text_of(&v));
    let lock = std::fs::read_to_string(f.root.join(".grove").join("state.lock")).unwrap();
    assert!(
        lock.contains(token),
        "lock must hold the server session token:\n{lock}"
    );
    s.session = "mcp-other-session".to_string();
    let v = step(&mut s, "status", serde_json::json!({}));
    let status = text_of(&v);
    assert!(status.contains("ID: W-01"), "{status}");
    assert!(
        status.contains("Options hint: resume, revert, or handoff the claim"),
        "{status}"
    );
    assert!(!status.contains("grove resume"), "{status}");
    s.session = token.to_string();
    let v = step(
        &mut s,
        "evidence",
        serde_json::json!({"id": "W-01", "text": "loop evidence"}),
    );
    assert!(!is_error(&v), "{}", text_of(&v));
    let v = step(
        &mut s,
        "fitness",
        serde_json::json!({"id": "W-01", "goal": "G-01", "delta": 1}),
    );
    assert!(!is_error(&v), "{}", text_of(&v));
    let v = step(
        &mut s,
        "set",
        serde_json::json!({"id": "W-01", "key": "status", "value": "done"}),
    );
    assert!(!is_error(&v), "{}", text_of(&v));
    let v = step(&mut s, "check", serde_json::json!({}));
    assert!(!is_error(&v), "{}", text_of(&v));
    assert!(text_of(&v).contains("Ok"), "{}", text_of(&v));
}

#[test]
fn binary_smoke_ndjson_session() {
    let _g = ENV_LOCK.lock().unwrap();
    let f = fixture("binsmoke");
    let home = temp_dir("binsmoke-childhome");
    let root = f.root.to_string_lossy().into_owned();
    let r = run_cli(&["init".to_string(), format!("--root={root}")]);
    assert_eq!(r.code, 0, "{}", r.err_rendered(false));
    let script = [
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-06-18\",\"capabilities\":{},\"clientInfo\":{\"name\":\"smoke\",\"version\":\"0\"}}}",
        "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}",
        "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}",
        "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/list\"}",
        "{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"tools/call\",\"params\":{\"name\":\"add\",\"arguments\":{\"kind\":\"a\",\"title\":\"Smoke area\"}}}",
        "{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"tools/call\",\"params\":{\"name\":\"check\",\"arguments\":{}}}",
    ];
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_grove-mcp"))
        .arg(format!("--root={root}"))
        .arg("--session=smoke-token")
        .env("GROVE_HOME", &home)
        .env_remove("GROVE_PROJECT")
        .env_remove("GROVE_SESSION")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn grove-mcp");
    {
        let mut stdin = child.stdin.take().unwrap();
        use std::io::Write;
        for line in &script {
            writeln!(stdin, "{line}").unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = stdout.lines().filter(|l| !l.trim().is_empty()).collect();
    assert_eq!(lines.len(), 5, "{stdout}");
    let parsed: Vec<serde_json::Value> = lines
        .iter()
        .map(|l| serde_json::from_str(l).expect("each stdout line must parse as JSON"))
        .collect();
    assert_eq!(parsed[0]["result"]["serverInfo"]["name"], "grove-mcp");
    assert_eq!(parsed[1]["id"], 2);
    assert_eq!(
        parsed[2]["result"]["tools"].as_array().unwrap().len(),
        COMMAND_NAMES.len()
    );
    let add_text = parsed[3]["result"]["content"][0]["text"].as_str().unwrap();
    assert!(add_text.contains("A-01"), "{add_text}");
    assert!(!add_text.contains("--- stderr ---"), "{add_text}");
    assert_eq!(structured_of(&parsed[3])["data"]["id"], "A-01");
    let check = &parsed[4];
    assert_eq!(check["result"]["isError"], false);
    let check_text = check["result"]["content"][0]["text"].as_str().unwrap();
    assert_eq!(check_text, "Ok: true\nDetails: []\n");
    assert_eq!(structured_of(check)["data"]["ok"], true);
    assert_structured_envelope(&parsed[3]);
    assert_structured_envelope(check);
}

#[test]
fn roleless_instance_serves_every_tool_minus_disabled() {
    let _g = ENV_LOCK.lock().unwrap();
    let f = fixture("roleless");
    let mut s = server(&f.root);
    handshake(&mut s);
    s.scope.disabled = vec!["undo".to_string(), "repair".to_string()];
    let v = rpc(
        &mut s,
        "{\"jsonrpc\":\"2.0\",\"id\":9,\"method\":\"tools/list\"}",
    );
    let tools = v["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), COMMAND_NAMES.len() - 2);
    assert!(tools.iter().all(|t| t["name"] != "undo"));
    assert!(tools.iter().all(|t| t["name"] != "repair"));
    let v = call(&mut s, 10, "undo", serde_json::json!({}));
    assert_eq!(v["error"]["code"], -32602);
    let v = call(&mut s, 11, "zzbogus", serde_json::json!({}));
    assert_eq!(v["error"]["code"], -32602);
}

#[test]
fn role_allowlist_serves_allowlist_minus_disabled() {
    let _g = ENV_LOCK.lock().unwrap();
    let f = fixture("roleallow");
    let mut s = server(&f.root);
    handshake(&mut s);
    bind_role(&mut s, "worker", &["status", "check", "add"]);
    s.scope.disabled = vec!["add".to_string()];
    let v = rpc(
        &mut s,
        "{\"jsonrpc\":\"2.0\",\"id\":9,\"method\":\"tools/list\"}",
    );
    let tools = v["result"]["tools"].as_array().unwrap();
    let mut names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    names.sort_unstable();
    assert_eq!(names, vec!["check", "status"]);
    let v = call(&mut s, 10, "packet", serde_json::json!({}));
    assert_eq!(
        v["error"]["message"].as_str().unwrap(),
        "error INTERFACE unknown tool\n  tool=packet\n  known=check, status"
    );
    s.role = Some("stranger".to_string());
    let v = rpc(
        &mut s,
        "{\"jsonrpc\":\"2.0\",\"id\":11,\"method\":\"tools/list\"}",
    );
    assert_eq!(v["result"]["tools"].as_array().unwrap().len(), 0, "{v}");
}

#[test]
fn interdicted_call_mirrors_unknown_tool_error() {
    let _g = ENV_LOCK.lock().unwrap();
    let f = fixture("interdict");
    let mut s = server(&f.root);
    handshake(&mut s);
    bind_role(&mut s, "worker", &["status"]);
    let hidden = call(&mut s, 10, "packet", serde_json::json!({}));
    let bogus = call(&mut s, 11, "zzbogus", serde_json::json!({}));
    assert_eq!(hidden["error"]["code"], -32602);
    assert_eq!(bogus["error"]["code"], -32602);
    assert_eq!(
        hidden["error"]["message"].as_str().unwrap(),
        "error INTERFACE unknown tool\n  tool=packet\n  known=status"
    );
    assert_eq!(
        bogus["error"]["message"].as_str().unwrap(),
        "error INTERFACE unknown tool\n  tool=zzbogus\n  known=status"
    );
    assert_eq!(
        hidden["error"]["data"]["diagnostics"][0]["code"],
        "INTERFACE"
    );
}

#[test]
fn roleless_instructions_keep_default_text() {
    let _g = ENV_LOCK.lock().unwrap();
    let f = fixture("instruct-none");
    let mut s = server(&f.root);
    handshake(&mut s);
    let v = rpc(&mut s, "{\"jsonrpc\":\"2.0\",\"id\":30,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-06-18\"}}");
    let t = v["result"]["instructions"].as_str().unwrap();
    assert!(
        t.starts_with("Grove is a graph-driven workflow protocol."),
        "{t}"
    );
    assert!(!t.contains("Active grove role:"), "{t}");
    assert!(t.contains("Binary v"), "{t}");
}

#[test]
fn role_bound_instructions_carry_role_line_and_replacement() {
    let _g = ENV_LOCK.lock().unwrap();
    let f = fixture("instruct-role");
    let mut s = server(&f.root);
    handshake(&mut s);
    bind_role(&mut s, "keeper", &["check"]);
    let v = rpc(&mut s, "{\"jsonrpc\":\"2.0\",\"id\":30,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-06-18\"}}");
    let t = v["result"]["instructions"].as_str().unwrap();
    assert!(t.starts_with("Active grove role: keeper.\n"), "{t}");
    assert!(
        t.contains("Grove is a graph-driven workflow protocol."),
        "{t}"
    );
    let custom = "You only run invariant checks; do not mutate the graph.";
    s.scope.roles.get_mut("keeper").unwrap().instructions = Some(custom.to_string());
    let v = rpc(&mut s, "{\"jsonrpc\":\"2.0\",\"id\":31,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-06-18\"}}");
    let t = v["result"]["instructions"].as_str().unwrap();
    assert!(t.starts_with("Active grove role: keeper.\n"), "{t}");
    assert!(t.contains(custom), "{t}");
    assert!(
        !t.contains("Grove is a graph-driven workflow protocol."),
        "{t}"
    );
    assert!(t.contains("Binary v"), "{t}");
}

#[test]
fn binary_serves_role_instructions_from_config() {
    let _g = ENV_LOCK.lock().unwrap();
    let f = fixture("bininstruct");
    let root = f.root.to_string_lossy().into_owned();
    std::fs::write(
        f._home.join("mcp.toml"),
        "[roles.keeper]\ntools = [\"check\"]\ninstructions = \"Guard the invariants.\"\n",
    )
    .unwrap();
    let r = run_cli(&["init".to_string(), format!("--root={root}")]);
    assert_eq!(r.code, 0, "{}", r.err_rendered(false));
    let script = [
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-06-18\",\"capabilities\":{},\"clientInfo\":{\"name\":\"smoke\",\"version\":\"0\"}}}",
        "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}",
        "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}",
    ];
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_grove-mcp"))
        .arg(format!("--root={root}"))
        .arg("--role=keeper")
        .env("GROVE_HOME", &f._home)
        .env_remove("GROVE_PROJECT")
        .env_remove("GROVE_SESSION")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn grove-mcp");
    {
        let mut stdin = child.stdin.take().unwrap();
        use std::io::Write;
        for line in &script {
            writeln!(stdin, "{line}").unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = stdout.lines().filter(|l| !l.trim().is_empty()).collect();
    assert_eq!(lines.len(), 2, "{stdout}");
    let parsed: Vec<serde_json::Value> = lines
        .iter()
        .map(|l| serde_json::from_str(l).expect("each stdout line must parse as JSON"))
        .collect();
    let instructions = parsed[0]["result"]["instructions"].as_str().unwrap();
    assert!(
        instructions.starts_with("Active grove role: keeper.\nGuard the invariants."),
        "{instructions}"
    );
    assert!(
        !instructions.contains("Grove is a graph-driven"),
        "{instructions}"
    );
}

#[test]
fn binary_rejects_unknown_argument_with_diagnostic() {
    let _g = ENV_LOCK.lock().unwrap();
    let f = fixture("binaryarg");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_grove-mcp"))
        .arg("--bogus")
        .env("GROVE_HOME", &f._home)
        .env_remove("GROVE_PROJECT")
        .env_remove("GROVE_SESSION")
        .stdin(std::process::Stdio::null())
        .output()
        .expect("spawn grove-mcp");
    assert!(
        !out.status.success(),
        "unknown argument must refuse startup"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.starts_with("error INTERFACE unknown argument\n  argument=--bogus\n"),
        "{stderr}"
    );
    assert!(stderr.contains("usage: grove-mcp"), "{stderr}");
}

#[test]
fn binary_rejects_unknown_role() {
    let _g = ENV_LOCK.lock().unwrap();
    let f = fixture("binaryrole");
    let root = f.root.to_string_lossy().into_owned();
    let r = run_cli(&["init".to_string(), format!("--root={root}")]);
    assert_eq!(r.code, 0, "{}", r.err_rendered(false));
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_grove-mcp"))
        .arg(format!("--root={root}"))
        .arg("--role=stranger")
        .env("GROVE_HOME", &f._home)
        .env_remove("GROVE_PROJECT")
        .env_remove("GROVE_SESSION")
        .stdin(std::process::Stdio::null())
        .output()
        .expect("spawn grove-mcp");
    assert!(!out.status.success(), "unknown role must refuse startup");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("error INTERFACE unknown role"), "{stderr}");
    assert!(stderr.contains("role=stranger"), "{stderr}");
    assert!(stderr.contains("configured=none"), "{stderr}");
}

#[test]
fn binary_rejects_unknown_role_against_configured_set() {
    let _g = ENV_LOCK.lock().unwrap();
    let f = fixture("binaryrole2");
    let root = f.root.to_string_lossy().into_owned();
    let cfg = f._home.join("mcp.toml");
    std::fs::write(&cfg, "[roles.keeper]\ntools = [\"check\"]\n").unwrap();
    let r = run_cli(&["init".to_string(), format!("--root={root}")]);
    assert_eq!(r.code, 0, "{}", r.err_rendered(false));
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_grove-mcp"))
        .arg(format!("--root={root}"))
        .arg("--role=stranger")
        .env("GROVE_HOME", &f._home)
        .env_remove("GROVE_PROJECT")
        .env_remove("GROVE_SESSION")
        .stdin(std::process::Stdio::null())
        .output()
        .expect("spawn grove-mcp");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("configured=keeper"), "{stderr}");
}

#[test]
fn binary_warns_once_on_malformed_config_and_serves_all_tools() {
    let _g = ENV_LOCK.lock().unwrap();
    let f = fixture("binmalformed");
    let root = f.root.to_string_lossy().into_owned();
    std::fs::write(f._home.join("mcp.toml"), "not toml at all\n").unwrap();
    let r = run_cli(&["init".to_string(), format!("--root={root}")]);
    assert_eq!(r.code, 0, "{}", r.err_rendered(false));
    let script = [
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-06-18\",\"capabilities\":{},\"clientInfo\":{\"name\":\"smoke\",\"version\":\"0\"}}}",
        "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}",
        "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}",
    ];
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_grove-mcp"))
        .arg(format!("--root={root}"))
        .env("GROVE_HOME", &f._home)
        .env_remove("GROVE_PROJECT")
        .env_remove("GROVE_SESSION")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn grove-mcp");
    {
        let mut stdin = child.stdin.take().unwrap();
        use std::io::Write;
        for line in &script {
            writeln!(stdin, "{line}").unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "stderr: {stderr}");
    let warnings = stderr
        .lines()
        .filter(|l| l.contains("warning SYSTEM malformed") && l.contains("mcp.toml"))
        .count();
    assert_eq!(
        warnings, 1,
        "exactly one malformed-config warning expected: {stderr}"
    );
    let stdout = String::from_utf8(out.stdout).unwrap();
    let parsed: Vec<serde_json::Value> = stdout
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("each stdout line must parse as JSON"))
        .collect();
    assert!(parsed[1]["result"]["tools"].is_array(), "{stdout}");
    assert_eq!(
        parsed[1]["result"]["tools"].as_array().unwrap().len(),
        COMMAND_NAMES.len(),
        "fail open must serve the full tool set: {stdout}"
    );
}

#[test]
fn binary_malformed_config_warning_precedes_role_refusal() {
    let _g = ENV_LOCK.lock().unwrap();
    let f = fixture("binmalformedrole");
    let root = f.root.to_string_lossy().into_owned();
    std::fs::write(f._home.join("mcp.toml"), "not toml at all\n").unwrap();
    let r = run_cli(&["init".to_string(), format!("--root={root}")]);
    assert_eq!(r.code, 0, "{}", r.err_rendered(false));
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_grove-mcp"))
        .arg(format!("--root={root}"))
        .arg("--role=worker")
        .env("GROVE_HOME", &f._home)
        .env_remove("GROVE_PROJECT")
        .env_remove("GROVE_SESSION")
        .stdin(std::process::Stdio::null())
        .output()
        .expect("spawn grove-mcp");
    assert!(!out.status.success(), "unknown role must refuse startup");
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    let warn = stderr
        .find("warning SYSTEM malformed")
        .unwrap_or_else(|| panic!("malformed warning must print\n{stderr}"));
    let role = stderr
        .find("role=worker")
        .unwrap_or_else(|| panic!("role refusal must name the role\n{stderr}"));
    assert!(
        warn < role,
        "config warning must precede the role refusal: {stderr}"
    );
}

#[test]
fn config_backed_role_flow_via_binary() {
    let _g = ENV_LOCK.lock().unwrap();
    let f = fixture("binroleflow");
    let root = f.root.to_string_lossy().into_owned();
    let cfg = f._home.join("mcp.toml");
    std::fs::write(
        &cfg,
        "disabled = [\"add\"]\n\n[roles.keeper]\ntools = [\"check\"]\n",
    )
    .unwrap();
    let r = run_cli(&["init".to_string(), format!("--root={root}")]);
    assert_eq!(r.code, 0, "{}", r.err_rendered(false));
    let script = [
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-06-18\",\"capabilities\":{},\"clientInfo\":{\"name\":\"smoke\",\"version\":\"0\"}}}",
        "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}",
        "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}",
    ];
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_grove-mcp"))
        .arg(format!("--root={root}"))
        .arg("--role=keeper")
        .env("GROVE_HOME", &f._home)
        .env_remove("GROVE_PROJECT")
        .env_remove("GROVE_SESSION")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn grove-mcp");
    {
        let mut stdin = child.stdin.take().unwrap();
        use std::io::Write;
        for line in &script {
            writeln!(stdin, "{line}").unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = stdout.lines().filter(|l| !l.trim().is_empty()).collect();
    assert_eq!(lines.len(), 2, "{stdout}");
    let parsed: Vec<serde_json::Value> = lines
        .iter()
        .map(|l| serde_json::from_str(l).expect("each stdout line must parse as JSON"))
        .collect();
    assert_eq!(parsed[1]["result"]["tools"].as_array().unwrap().len(), 1);
    assert_eq!(parsed[1]["result"]["tools"][0]["name"], "check");
}
