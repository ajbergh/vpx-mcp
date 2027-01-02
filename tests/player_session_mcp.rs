//! Gated MCP player-session tool tests with a generated stub player.
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Duration,
};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_vpx-mcp")
}

fn stub_player(dir: &Path, log: &Path) -> anyhow::Result<PathBuf> {
    #[cfg(windows)]
    {
        let path = dir.join("stub-player.cmd");
        let body = format!(
            "@echo off\r\necho VPX_MCP_STATE ball_count=1 t_ms=100 ball=in_play ball_x=10 ball_y=20>>\"{}\"\r\nping -n 4 127.0.0.1 >nul\r\n",
            log.display()
        );
        std::fs::write(&path, body)?;
        Ok(path)
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("stub-player.sh");
        let body = format!(
            "#!/bin/sh\necho 'VPX_MCP_STATE ball_count=1 t_ms=100 ball=in_play ball_x=10 ball_y=20' >> '{}'\nsleep 2\n",
            log.display()
        );
        std::fs::write(&path, body)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;
        Ok(path)
    }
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
                if let Some(id) = message.get("id").and_then(Value::as_u64)
                    && let Some(sender) = reader_pending.lock().unwrap().remove(&id)
                {
                    let _ = sender.send(message);
                }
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
                "clientInfo": {"name": "player-session-mcp-test", "version": "1"}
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

    fn request(&mut self, method: &str, params: Value) -> Value {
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
            .recv_timeout(Duration::from_secs(120))
            .unwrap_or_else(|_| panic!("timed out waiting for {method} response"))
    }

    fn tool_names(&mut self) -> Vec<String> {
        let reply = self.request("tools/list", json!({}));
        assert!(reply.get("error").is_none(), "tools/list failed: {reply}");
        reply["result"]["tools"]
            .as_array()
            .cloned()
            .expect("tools array")
            .iter()
            .filter_map(|tool| tool["name"].as_str().map(str::to_string))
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
        let content = result["content"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("{name} returned no text content: {reply}"));
        serde_json::from_str(content).unwrap_or_else(|_| Value::String(content.to_string()))
    }

    fn call_error(&mut self, name: &str, arguments: Value) -> String {
        let reply = self.request("tools/call", json!({"name": name, "arguments": arguments}));
        let error = reply.get("error").is_some()
            || reply["result"].get("isError").and_then(Value::as_bool) == Some(true);
        assert!(error, "{name} unexpectedly succeeded: {reply}");
        if let Some(message) = reply
            .get("error")
            .and_then(|error| error.get("message"))
            .and_then(Value::as_str)
        {
            return message.to_string();
        }
        reply["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    }
}

impl Drop for McpClient {
    fn drop(&mut self) {
        self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn make_table(tables: &Path) -> anyhow::Result<PathBuf> {
    let dir = tables.join("tables");
    std::fs::create_dir_all(&dir)?;
    let table = dir.join("Stub.vpx");
    std::fs::write(&table, b"placeholder table fixture")?;
    Ok(table)
}

fn session_request(table: &str, player: &Path, log: &Path) -> Value {
    json!({
        "schema_version": 1,
        "table": table,
        "candidate_sha256": "a".repeat(64),
        "effective_script_sha256": "b".repeat(64),
        "player": { "exe": player.display().to_string(), "build": 7328 },
        "keys": {},
        "log": log.display().to_string(),
        "steps": [],
        "stop": { "max_seconds": 10 }
    })
}

#[test]
fn player_session_mcp_tool_is_gated_and_runtime_profile_only() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let tables = dir.path().join("tables-root");
    let output = dir.path().join("output-root");
    std::fs::create_dir_all(&tables)?;
    std::fs::create_dir_all(&output)?;
    make_table(&tables)?;
    let tables_text = tables.display().to_string();
    let output_text = output.display().to_string();
    let name = "vpx_player_session_run";

    let mut default = McpClient::spawn(&[("VPX_TABLES_ROOT", &tables_text)]);
    assert!(!default.tool_names().contains(&name.to_string()));
    let error = default.call_error(name, json!({"request": {}}));
    assert!(
        error.contains("vpx_player_session_run") || error.contains("not found"),
        "{error}"
    );

    for env in [
        vec![
            ("VPX_TABLES_ROOT", tables_text.as_str()),
            ("VPX_OUTPUT_ROOT", output_text.as_str()),
            ("VPX_ENABLE_RUNTIME_MCP", "1"),
        ],
        vec![
            ("VPX_TABLES_ROOT", tables_text.as_str()),
            ("VPX_OUTPUT_ROOT", output_text.as_str()),
            ("VPX_ENABLE_PLAYER_SESSION", "1"),
        ],
    ] {
        let mut client = McpClient::spawn(&env);
        assert!(
            !client.tool_names().contains(&name.to_string()),
            "gates {env:?}"
        );
    }

    // Both gates: full profile exposes the non-read-only tool.
    let mut gated = McpClient::spawn(&[
        ("VPX_TABLES_ROOT", tables_text.as_str()),
        ("VPX_OUTPUT_ROOT", output_text.as_str()),
        ("VPX_ENABLE_RUNTIME_MCP", "1"),
        ("VPX_ENABLE_PLAYER_SESSION", "1"),
    ]);
    let tools_reply = gated.request("tools/list", json!({}));
    let tool = tools_reply["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == name)
        .expect("gated player session tool");
    assert_eq!(tool["annotations"]["readOnlyHint"], json!(false));

    // Runtime profile exposes only the player-session tool when only its gates are set.
    let mut runtime_profile = McpClient::spawn(&[
        ("VPX_TABLES_ROOT", tables_text.as_str()),
        ("VPX_OUTPUT_ROOT", output_text.as_str()),
        ("VPX_ENABLE_RUNTIME_MCP", "1"),
        ("VPX_ENABLE_PLAYER_SESSION", "1"),
        ("VPX_TOOL_PROFILES", "runtime"),
    ]);
    let names = runtime_profile.tool_names();
    assert!(names.contains(&name.to_string()), "{names:?}");
    assert!(!names.contains(&"vpx_headless_sim_run".to_string()));

    // Inspect never exposes runtime tools.
    let mut inspect = McpClient::spawn(&[
        ("VPX_TABLES_ROOT", tables_text.as_str()),
        ("VPX_OUTPUT_ROOT", output_text.as_str()),
        ("VPX_ENABLE_RUNTIME_MCP", "1"),
        ("VPX_ENABLE_PLAYER_SESSION", "1"),
        ("VPX_TOOL_PROFILES", "inspect"),
    ]);
    assert!(!inspect.tool_names().contains(&name.to_string()));
    Ok(())
}

#[test]
fn player_session_mcp_runs_request_and_expands_macros_without_touching_source() -> anyhow::Result<()>
{
    let dir = tempfile::tempdir()?;
    let tables = dir.path().join("tables-root");
    let output = dir.path().join("output-root");
    let assets = dir.path().join("assets");
    std::fs::create_dir_all(&tables)?;
    std::fs::create_dir_all(&output)?;
    std::fs::create_dir_all(&assets)?;
    let table = make_table(&tables)?;
    let source_before = std::fs::read(&table)?;
    let log = assets.join("vpinball.log");
    let player = stub_player(&assets, &log)?;
    let tables_text = tables.display().to_string();
    let output_text = output.display().to_string();
    let mut client = McpClient::spawn(&[
        ("VPX_TABLES_ROOT", &tables_text),
        ("VPX_OUTPUT_ROOT", &output_text),
        ("VPX_ENABLE_RUNTIME_MCP", "1"),
        ("VPX_ENABLE_PLAYER_SESSION", "1"),
    ]);

    let mut request = session_request("tables/Stub.vpx", &player, &log);
    request["scenario"] = json!("boot_smoke");
    let run = client.call_ok("vpx_player_session_run", json!({"request": request}));
    assert_eq!(run["schema_version"], 1, "{run}");
    assert_eq!(run["runtime_tested"], false);
    assert_eq!(run["report"]["receipt"]["source"], "player");
    assert_eq!(run["report"]["result"], "completed", "{run}");
    let steps = run["report"]["steps"].as_array().expect("steps");
    assert_eq!(steps.len(), 2, "{steps:?}");
    assert!(
        steps[0]["id"]
            .as_str()
            .unwrap()
            .starts_with("macro_boot_smoke_")
    );
    assert_eq!(steps[0]["kind"], "wait");
    assert_eq!(steps[1]["kind"], "expect_ball");
    assert_eq!(steps[1]["ok"], true, "{steps:?}");
    assert_eq!(
        std::fs::read(&table)?,
        source_before,
        "source table changed"
    );

    let output_canonical = dunce::canonicalize(&output)?;
    for key in ["work_dir", "report_path", "runtime_request_path"] {
        let relative = run[key].as_str().expect(key);
        assert!(!Path::new(relative).is_absolute(), "{key}: {relative}");
        let absolute = dunce::canonicalize(output_canonical.join(relative))?;
        assert!(absolute.starts_with(&output_canonical), "{key}: {relative}");
    }
    let report_file: Value = serde_json::from_slice(&std::fs::read(
        output_canonical.join(run["report_path"].as_str().unwrap()),
    )?)?;
    assert_eq!(report_file["receipt"]["source"], "player");
    let runtime_file: Value = serde_json::from_slice(&std::fs::read(
        output_canonical.join(run["runtime_request_path"].as_str().unwrap()),
    )?)?;
    assert_eq!(runtime_file["schema_version"], 1);
    assert_eq!(
        runtime_file["scenario"]["steps"].as_array().unwrap().len(),
        2
    );

    // Request file path under VPX_OUTPUT_ROOT with a macros array.
    let request_dir = output.join("requests");
    std::fs::create_dir_all(&request_dir)?;
    let mut path_request = session_request("tables/Stub.vpx", &player, &log);
    path_request["macros"] = json!(["drain_check"]);
    std::fs::write(
        request_dir.join("session.json"),
        serde_json::to_vec_pretty(&path_request)?,
    )?;
    let path_run = client.call_ok(
        "vpx_player_session_run",
        json!({"path": "requests/session.json"}),
    );
    let path_steps = path_run["report"]["steps"].as_array().expect("steps");
    assert_eq!(path_steps.len(), 2, "{path_steps:?}");
    assert!(
        path_steps[0]["id"]
            .as_str()
            .unwrap()
            .starts_with("macro_drain_check_")
    );

    // Unknown macros, traversal and malformed requests fail as tool errors.
    let mut bad_macro = session_request("tables/Stub.vpx", &player, &log);
    bad_macro["scenario"] = json!("no_such_macro");
    let error = client.call_error("vpx_player_session_run", json!({"request": bad_macro}));
    assert!(error.contains("unknown scenario macro"), "{error}");

    let outside_table = session_request("../outside.vpx", &player, &log);
    let error = client.call_error("vpx_player_session_run", json!({"request": outside_table}));
    assert!(error.contains("relative table path"), "{error}");

    let error = client.call_error("vpx_player_session_run", json!({"path": "../request.json"}));
    assert!(
        error.contains("relative path") || error.contains("traversal"),
        "{error}"
    );

    let error = client.call_error(
        "vpx_player_session_run",
        json!({"path": "requests/session.json", "request": path_request}),
    );
    assert!(error.contains("exactly one"), "{error}");
    Ok(())
}
