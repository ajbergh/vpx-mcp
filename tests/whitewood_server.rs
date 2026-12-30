//! Whitewood build follow-ups WW-02/WW-03: environment-aware availability and
//! bounded queueing for parallel MCP reads.
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Duration,
};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_vpx-mcp")
}

struct McpClient {
    child: Child,
    stdin: Option<ChildStdin>,
    pending: Arc<Mutex<HashMap<u64, mpsc::Sender<Value>>>>,
    next_id: u64,
}

impl McpClient {
    fn spawn(env: &[(&str, &str)]) -> Self {
        let mut command = Command::new(binary());
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (key, _) in std::env::vars() {
            if key.starts_with("VPX_") {
                command.env_remove(key);
            }
        }
        for (key, value) in env {
            command.env(key, value);
        }
        let mut child = command.spawn().expect("start vpx-mcp MCP server");
        let stdin = child.stdin.take().expect("server stdin");
        let stdout = child.stdout.take().expect("server stdout");
        let pending: Arc<Mutex<HashMap<u64, mpsc::Sender<Value>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let reader_pending = Arc::clone(&pending);
        thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines() {
                let Ok(line) = line else { break };
                let Ok(message) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if let Some(id) = message.get("id").and_then(Value::as_u64) {
                    if let Some(sender) = reader_pending.lock().unwrap().remove(&id) {
                        let _ = sender.send(message);
                    }
                }
            }
            let mut pending = reader_pending.lock().unwrap();
            for (_, sender) in pending.drain() {
                let _ = sender.send(json!({
                    "error": {"message": "vpx-mcp server exited before replying"}
                }));
            }
        });
        let mut client = Self {
            child,
            stdin: Some(stdin),
            pending,
            next_id: 0,
        };
        let init = client.request(
            "initialize",
            json!({
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "whitewood-server-test", "version": "1"}
            }),
        );
        assert!(init.get("result").is_some(), "initialize failed: {init}");
        client.notify("notifications/initialized", json!({}));
        client
    }

    fn write(&mut self, value: &Value) {
        let line = serde_json::to_string(value).expect("serialize request");
        let stdin = self.stdin.as_mut().expect("server stdin open");
        stdin.write_all(line.as_bytes()).expect("write request");
        stdin.write_all(b"\n").expect("write newline");
        stdin.flush().expect("flush request");
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.write(&json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    fn start_request(&mut self, method: &str, params: Value) -> mpsc::Receiver<Value> {
        self.next_id += 1;
        let id = self.next_id;
        let (sender, receiver) = mpsc::channel();
        self.pending.lock().unwrap().insert(id, sender);
        self.write(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        }));
        receiver
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let receiver = self.start_request(method, params);
        receiver
            .recv_timeout(Duration::from_secs(120))
            .unwrap_or_else(|_| panic!("timed out waiting for {method} response"))
    }

    fn request_existing(&self, receiver: &mpsc::Receiver<Value>) -> Value {
        receiver
            .recv_timeout(Duration::from_secs(120))
            .expect("timed out waiting for concurrent response")
    }

    fn tools(&mut self) -> Vec<String> {
        let reply = self.request("tools/list", json!({}));
        assert!(reply.get("error").is_none(), "tools/list failed: {reply}");
        reply["result"]["tools"]
            .as_array()
            .expect("tools array")
            .iter()
            .map(|tool| tool["name"].as_str().expect("tool name").to_string())
            .collect()
    }

    fn call_ok(&mut self, name: &str, arguments: Value) -> Value {
        let reply = self.request("tools/call", json!({"name": name, "arguments": arguments}));
        assert!(
            reply.get("error").is_none(),
            "{name} returned RPC error: {reply}"
        );
        let result = &reply["result"];
        assert_ne!(
            result.get("isError").and_then(Value::as_bool),
            Some(true),
            "{name} returned tool error: {reply}"
        );
        if let Some(structured) = result.get("structuredContent") {
            return structured.clone();
        }
        let text = result["content"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("{name} returned no structured content: {reply}"));
        serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_string()))
    }

    fn call_error_text(&mut self, name: &str, arguments: Value) -> String {
        let reply = self.request("tools/call", json!({"name": name, "arguments": arguments}));
        if let Some(error) = reply.get("error") {
            return error
                .get("message")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| error.to_string());
        }
        let result = &reply["result"];
        if result.get("isError").and_then(Value::as_bool) == Some(true) {
            return result["content"]
                .as_array()
                .and_then(|content| content.first())
                .and_then(|item| item["text"].as_str())
                .map(str::to_string)
                .unwrap_or_else(|| result.to_string());
        }
        panic!("{name} unexpectedly succeeded: {reply}");
    }
}

impl Drop for McpClient {
    fn drop(&mut self) {
        self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn fixture(directory: &Path, name: &str) -> anyhow::Result<()> {
    let path = directory.join(name);
    vpin::vpx::new_minimal_vpx(&path)?;
    let mut table = vpin::vpx::read(&path)?;
    table.set_script("Option Explicit\r\nSub Main()\r\nEnd Sub\r\n".to_string());
    vpin::vpx::write(&path, &table)?;
    Ok(())
}

#[test]
fn server_starts_without_vpx_roots_and_reports_availability() -> anyhow::Result<()> {
    let mut client = McpClient::spawn(&[]);
    let tools = client.tools();
    for required in [
        "vpx_get_write_capabilities",
        "vpx_project_discover",
        "vpx_project_open",
        "vpx_table_summary",
    ] {
        assert!(
            tools.iter().any(|tool| tool == required),
            "missing tool {required}"
        );
    }

    let capabilities = client.call_ok("vpx_get_write_capabilities", json!({}));
    assert_eq!(capabilities["source_writes_enabled"], false);
    assert_eq!(capabilities["large_script_replacement"]["ready"], false);
    let roots = capabilities["environment"]["roots"]
        .as_array()
        .expect("environment roots");
    let variables: Vec<&str> = roots
        .iter()
        .map(|root| root["variable"].as_str().expect("root variable"))
        .collect();
    assert_eq!(
        variables,
        [
            "VPX_TABLES_ROOT",
            "VPX_PROJECTS_ROOT",
            "VPX_ASSETS_ROOT",
            "VPX_OUTPUT_ROOT",
        ]
    );
    for root in roots {
        assert_eq!(root["configured"], false, "{root}");
        assert_eq!(root["available"], false, "{root}");
        assert_eq!(root["status"], "unset", "{root}");
        assert!(root["issue"].is_string(), "{root}");
        assert!(root["remedy"].is_string(), "{root}");
    }
    let unset = capabilities["environment"]["unset"]
        .as_array()
        .expect("unset roots");
    assert_eq!(unset.len(), 4, "{unset:?}");
    assert_eq!(
        capabilities["write_gates"]["embedded_vpxtool_ungated"],
        true
    );
    assert!(
        capabilities["write_gates"]["embedded_vpxtool_note"]
            .as_str()
            .unwrap_or_default()
            .contains("ungated")
    );
    assert_eq!(
        capabilities["write_gates"]["effective_source_writes"],
        false
    );
    assert_eq!(capabilities["write_gates"]["project_writes_enabled"], false);
    let availability = &capabilities["availability"];
    assert!(
        availability["ungated"]
            .as_array()
            .expect("ungated surfaces")
            .iter()
            .any(|surface| surface == "embedded_vpxtool_passthrough")
    );
    let surfaces = availability["surfaces"]
        .as_array()
        .expect("availability surfaces");
    let embedded = surfaces
        .iter()
        .find(|surface| surface["surface"] == "embedded_vpxtool_passthrough")
        .expect("embedded surface");
    assert_eq!(embedded["available"], true, "{embedded}");
    assert_eq!(embedded["ungated"], true, "{embedded}");
    let table_reads = surfaces
        .iter()
        .find(|surface| surface["surface"] == "mcp_table_reads")
        .expect("table read surface");
    assert_eq!(table_reads["available"], false, "{table_reads}");
    assert_eq!(table_reads["status"], "blocked", "{table_reads}");
    assert!(table_reads["reason"].is_string(), "{table_reads}");
    assert!(table_reads["remedy"].is_string(), "{table_reads}");
    let project_reads = surfaces
        .iter()
        .find(|surface| surface["surface"] == "mcp_project_reads")
        .expect("project read surface");
    assert_eq!(project_reads["available"], false, "{project_reads}");
    assert!(
        availability["blocked"]
            .as_array()
            .expect("blocked surfaces")
            .iter()
            .any(|surface| surface == "mcp_project_reads")
    );

    // The ungated embedded backend works without any roots.
    let version = client.call_ok("vpx_version", json!({}));
    assert_eq!(version["exit_success"], true, "{version}");

    let list_error = client.call_error_text("vpx_list_tables", json!({"limit": 5}));
    assert!(list_error.contains("VPX_TABLES_ROOT"), "{list_error}");
    assert!(
        list_error.contains("vpx_get_write_capabilities"),
        "{list_error}"
    );
    assert!(list_error.contains("--doctor"), "{list_error}");

    let project_error = client.call_error_text("vpx_project_discover", json!({}));
    assert!(project_error.contains("VPX_TABLES_ROOT"), "{project_error}");
    assert!(
        project_error.contains("vpx_get_write_capabilities"),
        "{project_error}"
    );
    assert!(project_error.contains("--doctor"), "{project_error}");
    Ok(())
}

#[test]
fn project_tools_return_actionable_preflight_without_projects_root() -> anyhow::Result<()> {
    let tables = tempfile::tempdir()?;
    fixture(tables.path(), "Fixture.vpx")?;
    let mut client = McpClient::spawn(&[("VPX_TABLES_ROOT", tables.path().to_str().unwrap())]);

    let capabilities = client.call_ok("vpx_get_write_capabilities", json!({}));
    let roots = capabilities["environment"]["roots"]
        .as_array()
        .expect("environment roots");
    let tables_root = roots
        .iter()
        .find(|root| root["variable"] == "VPX_TABLES_ROOT")
        .expect("tables root");
    assert_eq!(tables_root["configured"], true, "{tables_root}");
    assert_eq!(tables_root["available"], true, "{tables_root}");
    let projects_root = roots
        .iter()
        .find(|root| root["variable"] == "VPX_PROJECTS_ROOT")
        .expect("projects root");
    assert_eq!(projects_root["configured"], false, "{projects_root}");
    assert_eq!(projects_root["available"], false, "{projects_root}");
    assert_eq!(projects_root["status"], "unset", "{projects_root}");
    let surfaces = capabilities["availability"]["surfaces"]
        .as_array()
        .expect("availability surfaces");
    let table_reads = surfaces
        .iter()
        .find(|surface| surface["surface"] == "mcp_table_reads")
        .expect("table read surface");
    assert_eq!(table_reads["available"], true, "{table_reads}");
    let project_reads = surfaces
        .iter()
        .find(|surface| surface["surface"] == "mcp_project_reads")
        .expect("project read surface");
    assert_eq!(project_reads["available"], false, "{project_reads}");
    assert_eq!(project_reads["status"], "blocked", "{project_reads}");
    assert!(
        project_reads["reason"]
            .as_str()
            .unwrap_or_default()
            .contains("VPX_PROJECTS_ROOT"),
        "{project_reads}"
    );

    // Table reads still work with only VPX_TABLES_ROOT configured.
    let summary = client.call_ok("vpx_table_summary", json!({"path": "Fixture.vpx"}));
    assert!(summary["schema_version"].is_number(), "{summary}");

    // Project tools remain discoverable but fail early with a remedy.
    let tools = client.tools();
    assert!(
        tools.iter().any(|tool| tool == "vpx_project_discover"),
        "project tools should remain visible for compatibility"
    );
    for (tool, arguments) in [
        ("vpx_project_discover", json!({})),
        ("vpx_project_open", json!({"path": "Example"})),
    ] {
        let error = client.call_error_text(tool, arguments);
        assert!(error.contains("VPX_PROJECTS_ROOT"), "{tool}: {error}");
        assert!(
            error.contains("vpx_get_write_capabilities"),
            "{tool}: {error}"
        );
        assert!(error.contains("--doctor"), "{tool}: {error}");
    }
    Ok(())
}

#[test]
fn concurrent_mcp_reads_queue_without_spurious_busy_failures() -> anyhow::Result<()> {
    let tables = tempfile::tempdir()?;
    fixture(tables.path(), "Fixture.vpx")?;
    let mut client = McpClient::spawn(&[("VPX_TABLES_ROOT", tables.path().to_str().unwrap())]);

    let mut pending = Vec::new();
    for _ in 0..8 {
        pending.push((
            "vpx_table_summary",
            client.start_request(
                "tools/call",
                json!({"name": "vpx_table_summary", "arguments": {"path": "Fixture.vpx"}}),
            ),
        ));
    }
    for _ in 0..8 {
        pending.push((
            "vpx_verify_table",
            client.start_request(
                "tools/call",
                json!({"name": "vpx_verify_table", "arguments": {"path": "Fixture.vpx"}}),
            ),
        ));
    }
    for (tool, receiver) in pending {
        let reply = client.request_existing(&receiver);
        let rendered = reply.to_string();
        assert!(
            !rendered.contains("retry after an active operation completes"),
            "{tool} returned old immediate busy error: {reply}"
        );
        assert!(
            !rendered.contains("Native inspection busy"),
            "{tool} returned native busy error: {reply}"
        );
        assert!(
            !rendered.contains("Server busy after waiting"),
            "{tool} exhausted its bounded wait: {reply}"
        );
        assert!(reply.get("error").is_none(), "{tool} error: {reply}");
        let result = &reply["result"];
        assert_ne!(
            result.get("isError").and_then(Value::as_bool),
            Some(true),
            "{tool} tool error: {reply}"
        );
    }
    Ok(())
}

/// Reviewer regression: CLI plan JSON carries a top-level `script_lint`
/// report; `vpx_validate_change_plan` must accept that manifest and preserve
/// its plan id.
#[test]
fn cli_plan_json_with_script_lint_roundtrips_into_validate_change_plan() -> anyhow::Result<()> {
    let workspace = tempfile::tempdir()?;
    let tables = workspace.path().join("tables");
    let assets = workspace.path().join("assets");
    let output = workspace.path().join("output");
    let work = workspace.path().join("work");
    for directory in [&tables, &assets, &output, &work] {
        std::fs::create_dir_all(directory)?;
    }
    fixture(&tables, "Replace.vpx")?;
    fixture(&tables, "Edit.vpx")?;
    std::fs::write(
        assets.join("new.vbs"),
        "Sub Main()\r\n  If ShooterSensed Then Foo Else Bar\r\nEnd Sub\r\n",
    )?;
    let env = [
        ("VPX_TABLES_ROOT", tables.to_str().unwrap()),
        ("VPX_ASSETS_ROOT", assets.to_str().unwrap()),
        ("VPX_OUTPUT_ROOT", output.to_str().unwrap()),
    ];

    let replace_path = work.join("replace.plan.json");
    let replace = Command::new(binary())
        .args([
            "--script-replace",
            "plan",
            "--table",
            "Replace.vpx",
            "--vbs",
            "new.vbs",
            "--json",
            replace_path.to_str().unwrap(),
        ])
        .current_dir(&work)
        .env_remove("VPX_SCRIPT_ROOTS")
        .envs(env)
        .output()?;
    assert_eq!(
        replace.status.code(),
        Some(0),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&replace.stdout),
        String::from_utf8_lossy(&replace.stderr)
    );
    let replace_plan: Value = serde_json::from_slice(&std::fs::read(&replace_path)?)?;
    assert!(
        replace_plan["script_lint"]["findings"]
            .as_array()
            .is_some_and(|findings| findings
                .iter()
                .any(|finding| finding["rule"] == "dialect.then-bare-else")),
        "{replace_plan}"
    );
    assert_eq!(
        replace_plan["plan_id"].as_str().map(str::len),
        Some(64),
        "{replace_plan}"
    );

    let edit_path = work.join("edit.plan.json");
    let edit = Command::new(binary())
        .args([
            "--script-edit",
            "plan",
            "--table",
            "Edit.vpx",
            "--old-text",
            "Sub Main()",
            "--new-text",
            "Sub Main()\r\n  If True",
            "--json",
            edit_path.to_str().unwrap(),
        ])
        .current_dir(&work)
        .env_remove("VPX_SCRIPT_ROOTS")
        .envs(env)
        .output()?;
    assert_eq!(
        edit.status.code(),
        Some(0),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&edit.stdout),
        String::from_utf8_lossy(&edit.stderr)
    );
    let edit_plan: Value = serde_json::from_slice(&std::fs::read(&edit_path)?)?;
    assert!(
        edit_plan["script_lint"]["findings"]
            .as_array()
            .is_some_and(|findings| !findings.is_empty()),
        "{edit_plan}"
    );

    let mut client = McpClient::spawn(&env);
    for (path, plan) in [("Replace.vpx", &replace_plan), ("Edit.vpx", &edit_plan)] {
        let validation = client.call_ok(
            "vpx_validate_change_plan",
            json!({"path": path, "plan": plan}),
        );
        assert_eq!(
            validation["status"], "matches_current_source_preview_only",
            "{validation}"
        );
        assert_eq!(validation["plan_id"], plan["plan_id"], "{validation}");
        assert_eq!(validation["apply_enabled"], false, "{validation}");
    }
    Ok(())
}
