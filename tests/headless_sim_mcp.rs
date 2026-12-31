//! Phase 3 gated MCP runtime-tool tests with a generated stub engine.
//!
//! No real Visual Pinball process is launched: the stub parses `-HeadlessSim`
//! and emits a synthetic `vpxsim/1` JSON-lines stream.
use serde_json::{Map, Value, json};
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

fn stub_engine(dir: &Path) -> anyhow::Result<PathBuf> {
    #[cfg(windows)]
    {
        let path = dir.join("stub-engine.cmd");
        let body = "@echo off\r\n\
setlocal\r\n\
set \"SPEC=\"\r\n\
:loop\r\n\
if \"%~1\"==\"\" goto done\r\n\
if /I \"%~1\"==\"-HeadlessSim\" (\r\n\
  set \"SPEC=%~2\"\r\n\
  shift\r\n\
)\r\n\
shift\r\n\
goto loop\r\n\
:done\r\n\
if not defined SPEC exit /b 2\r\n\
if defined STUB_STREAM_FILE type \"%STUB_STREAM_FILE%\"\r\n\
if defined STUB_SLEEP_SECONDS ping -n %STUB_SLEEP_SECONDS% 127.0.0.1 >nul\r\n\
if defined STUB_EXIT_CODE exit /b %STUB_EXIT_CODE%\r\n\
exit /b 0\r\n";
        std::fs::write(&path, body)?;
        Ok(path)
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("stub-engine.sh");
        let body = "#!/bin/sh\n\
spec=\"\"\n\
while [ $# -gt 0 ]; do\n\
  if [ \"$1\" = \"-HeadlessSim\" ]; then\n\
    shift\n\
    spec=\"$1\"\n\
  fi\n\
  shift\n\
done\n\
[ -n \"$spec\" ] || exit 2\n\
[ -z \"$STUB_STREAM_FILE\" ] || cat \"$STUB_STREAM_FILE\"\n\
[ -z \"$STUB_SLEEP_SECONDS\" ] || sleep \"$STUB_SLEEP_SECONDS\"\n\
[ -z \"$STUB_EXIT_CODE\" ] || exit \"$STUB_EXIT_CODE\"\n\
exit 0\n";
        std::fs::write(&path, body)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;
        Ok(path)
    }
}

fn make_table(dir: &Path) -> anyhow::Result<PathBuf> {
    let tables = dir.join("tables");
    std::fs::create_dir_all(&tables)?;
    let table = tables.join("Stub.vpx");
    vpin::vpx::new_minimal_vpx(&table)?;
    let mut parsed = vpin::vpx::read(&table)?;
    parsed.set_script("Option Explicit\r\n".to_string());
    vpin::vpx::write(&table, &parsed)?;
    Ok(table)
}

fn write_stream(dir: &Path, name: &str, lines: &[String]) -> anyhow::Result<PathBuf> {
    let path = dir.join(name);
    let mut body = lines.join("\r\n");
    if !body.is_empty() {
        body.push_str("\r\n");
    }
    std::fs::write(&path, body)?;
    Ok(path)
}

fn sim_line(seq: u64, t_ms: u64, event: &str, extra: Value) -> String {
    let mut object = Map::new();
    object.insert("protocol".into(), json!("vpxsim/1"));
    object.insert("seq".into(), json!(seq));
    object.insert("tMs".into(), json!(t_ms));
    object.insert("event".into(), json!(event));
    if let Value::Object(extra) = extra {
        for (key, value) in extra {
            object.insert(key, value);
        }
    }
    format!("VPXSIM {}", Value::Object(object))
}

fn state_ball(id: u64, x: f64, y: f64, z: f64) -> Value {
    json!([{
        "id": id,
        "x": x,
        "y": y,
        "z": z,
        "vx": 0.0,
        "vy": 0.0,
        "vz": 0.0,
        "radius": 25.0
    }])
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
                "clientInfo": {"name": "headless-sim-mcp-test", "version": "1"}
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

    fn tools(&mut self) -> Vec<Value> {
        let reply = self.request("tools/list", json!({}));
        assert!(reply.get("error").is_none(), "tools/list failed: {reply}");
        reply["result"]["tools"]
            .as_array()
            .cloned()
            .expect("tools array")
    }

    fn tool_names(&mut self) -> Vec<String> {
        self.tools()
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

#[test]
fn runtime_tools_are_absent_by_default_and_require_both_gates() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let tables = dir.path().join("tables-root");
    let output = dir.path().join("output-root");
    std::fs::create_dir_all(&tables)?;
    std::fs::create_dir_all(&output)?;
    make_table(&tables)?;
    let stub = stub_engine(dir.path())?;
    let tables_text = tables.display().to_string();
    let output_text = output.display().to_string();
    let stub_text = stub.display().to_string();
    let runtime_names = [
        "vpx_headless_sim_run",
        "vpx_headless_sim_read",
        "vpx_headless_sim_validate",
    ];

    // Default: no runtime opt-in env, no runtime tools.
    let mut default = McpClient::spawn(&[("VPX_TABLES_ROOT", &tables_text)]);
    let names = default.tool_names();
    for name in runtime_names {
        assert!(!names.contains(&name.to_string()), "default exposed {name}");
    }
    default.call_error("vpx_headless_sim_validate", json!({"path": "missing.json"}));

    // Only one of the two gates set: still absent.
    for env in [
        vec![
            ("VPX_TABLES_ROOT", tables_text.as_str()),
            ("VPX_OUTPUT_ROOT", output_text.as_str()),
            ("VPX_ENABLE_RUNTIME_MCP", "1"),
        ],
        vec![
            ("VPX_TABLES_ROOT", tables_text.as_str()),
            ("VPX_OUTPUT_ROOT", output_text.as_str()),
            ("VPX_ENABLE_HEADLESS_SIM", "1"),
        ],
    ] {
        let mut client = McpClient::spawn(&env);
        let names = client.tool_names();
        for name in runtime_names {
            assert!(
                !names.contains(&name.to_string()),
                "gates {env:?} exposed {name}"
            );
        }
    }

    let gated_env = [
        ("VPX_TABLES_ROOT", tables_text.as_str()),
        ("VPX_OUTPUT_ROOT", output_text.as_str()),
        ("VPX_PLAYER_EXE", stub_text.as_str()),
        ("VPX_ENABLE_RUNTIME_MCP", "1"),
        ("VPX_ENABLE_HEADLESS_SIM", "1"),
    ];
    // Full/default profile exposes the gated tools with their annotations.
    let mut gated = McpClient::spawn(&gated_env);
    let tools = gated.tools();
    for name in runtime_names {
        let tool = tools
            .iter()
            .find(|tool| tool["name"] == name)
            .unwrap_or_else(|| panic!("missing gated tool {name}"));
        let expected_read_only = name != "vpx_headless_sim_run";
        assert_eq!(
            tool["annotations"]["readOnlyHint"],
            json!(expected_read_only),
            "{name}: {tool}"
        );
    }
    // The runtime profile exposes only the runtime tools.
    let mut runtime_profile = McpClient::spawn(&[
        ("VPX_TABLES_ROOT", tables_text.as_str()),
        ("VPX_OUTPUT_ROOT", output_text.as_str()),
        ("VPX_ENABLE_RUNTIME_MCP", "1"),
        ("VPX_ENABLE_HEADLESS_SIM", "1"),
        ("VPX_TOOL_PROFILES", "runtime"),
    ]);
    let mut profile_names = runtime_profile.tool_names();
    profile_names.sort();
    let mut expected: Vec<String> = runtime_names.iter().map(|name| name.to_string()).collect();
    expected.sort();
    assert_eq!(profile_names, expected);

    // The inspect profile never exposes runtime tools even with both gates.
    let mut inspect = McpClient::spawn(&[
        ("VPX_TABLES_ROOT", tables_text.as_str()),
        ("VPX_OUTPUT_ROOT", output_text.as_str()),
        ("VPX_ENABLE_RUNTIME_MCP", "1"),
        ("VPX_ENABLE_HEADLESS_SIM", "1"),
        ("VPX_TOOL_PROFILES", "inspect"),
    ]);
    let names = inspect.tool_names();
    for name in runtime_names {
        assert!(!names.contains(&name.to_string()), "inspect exposed {name}");
    }
    Ok(())
}

#[test]
fn mcp_runtime_run_read_and_validate_return_bounded_simulation_evidence() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let tables = dir.path().join("tables-root");
    let output = dir.path().join("output-root");
    std::fs::create_dir_all(&tables)?;
    std::fs::create_dir_all(&output)?;
    let table = make_table(&tables)?;
    let source_before = std::fs::read(&table)?;
    let stub = stub_engine(dir.path())?;
    let stream = write_stream(
        dir.path(),
        "stream.jsonl",
        &[
            sim_line(
                0,
                0,
                "start",
                json!({"version": "10.9-test", "build": 9001}),
            ),
            sim_line(1, 0, "ready", json!({"parts": 1})),
            sim_line(
                2,
                100,
                "state",
                json!({
                    "frame": 10,
                    "full": true,
                    "balls": state_ball(1, 100.0, 200.0, 25.0),
                }),
            ),
            sim_line(
                3,
                1000,
                "done",
                json!({"reason": "duration", "exitCode": 0}),
            ),
        ],
    )?;
    let tables_text = tables.display().to_string();
    let output_text = output.display().to_string();
    let stub_text = stub.display().to_string();
    let stream_text = stream.display().to_string();
    let mut client = McpClient::spawn(&[
        ("VPX_TABLES_ROOT", &tables_text),
        ("VPX_OUTPUT_ROOT", &output_text),
        ("VPX_PLAYER_EXE", &stub_text),
        ("VPX_ENABLE_RUNTIME_MCP", "1"),
        ("VPX_ENABLE_HEADLESS_SIM", "1"),
        ("STUB_STREAM_FILE", &stream_text),
    ]);
    let run = client.call_ok(
        "vpx_headless_sim_run",
        json!({
            "path": "tables/Stub.vpx",
            "id": "mcp-run",
            "simulation": { "duration_ms": 1000 },
            "steps": [
                { "id": "wait1", "kind": "wait", "ms": 100 },
                {
                    "id": "where",
                    "kind": "expect_ball",
                    "region": { "min_x": 90, "max_x": 110, "min_y": 190, "max_y": 210 },
                    "timeout_ms": 500
                }
            ]
        }),
    );
    assert_eq!(run["schema_version"], 1, "{run}");
    assert_eq!(run["runtime_tested"], false);
    assert_eq!(run["report"]["id"], "mcp-run");
    assert_eq!(run["report"]["result"], "completed");
    assert_eq!(run["report"]["runtime_tested"], false);
    assert_eq!(run["report"]["receipt"]["source"], "headless_sim");
    assert_eq!(run["receipt"]["source"], "headless_sim");
    assert_eq!(run["receipt"]["simulation"]["protocol"], "vpxsim/1");
    assert_eq!(run["receipt"]["simulation"]["engine_build"], 9001);
    assert_eq!(run["receipt"]["simulation"]["engine_version"], "10.9-test");
    assert_eq!(run["validation"]["verdict"], "simulation_verified", "{run}");
    assert_eq!(run["validation"]["source"], "headless_sim");
    assert_eq!(run["validation"]["issues"], json!([]));
    assert_eq!(run["validation"]["runtime_tested"], false);
    assert_eq!(
        run["validation"]["not_applicable"],
        json!([
            "rendering",
            "captures",
            "controller_emulation",
            "nvram",
            "full_player_compatibility"
        ])
    );
    assert!(
        run["note"]
            .as_str()
            .unwrap_or_default()
            .contains("engine/script/physics"),
        "{run}"
    );
    assert_eq!(
        std::fs::read(&table)?,
        source_before,
        "source table changed"
    );
    let output_canonical = dunce::canonicalize(&output)?;
    for key in ["work_dir", "report_path", "receipt_path", "sim_jsonl"] {
        let relative = run[key]
            .as_str()
            .unwrap_or_else(|| panic!("missing {key}: {run}"));
        assert!(!Path::new(relative).is_absolute(), "{key}: {relative}");
        let absolute = dunce::canonicalize(output_canonical.join(relative))?;
        assert!(absolute.starts_with(&output_canonical), "{key}: {relative}");
        if key == "work_dir" {
            assert!(absolute.is_dir(), "{key} does not exist: {absolute:?}");
        } else {
            assert!(absolute.is_file(), "{key} does not exist: {absolute:?}");
        }
    }
    let report_path = run["report_path"].as_str().unwrap();
    let receipt_path = run["receipt_path"].as_str().unwrap();
    let sim_jsonl = output_canonical.join(run["sim_jsonl"].as_str().unwrap());
    assert!(
        std::fs::read_to_string(&sim_jsonl)?.contains("VPXSIM {\"protocol\":\"vpxsim/1\""),
        "raw sim.jsonl lacks protocol lines"
    );
    let report_file: Value =
        serde_json::from_slice(&std::fs::read(output_canonical.join(report_path))?)?;
    assert_eq!(report_file["id"], "mcp-run");
    assert_eq!(report_file["receipt"]["source"], "headless_sim");
    let receipt_file: Value =
        serde_json::from_slice(&std::fs::read(output_canonical.join(receipt_path))?)?;
    assert_eq!(receipt_file["receipt"]["source"], "headless_sim");
    assert_eq!(receipt_file["scenario"]["id"], "mcp-run");

    // Read the report and runtime receipt artifacts through the read-only tool.
    let read_report = client.call_ok("vpx_headless_sim_read", json!({"path": report_path}));
    assert_eq!(read_report["schema_version"], 1);
    assert_eq!(read_report["kind"], "report");
    assert_eq!(read_report["document"]["id"], "mcp-run");
    assert_eq!(read_report["receipt"]["source"], "headless_sim");
    assert_eq!(read_report["runtime_tested"], false);
    let read_receipt = client.call_ok("vpx_headless_sim_read", json!({"path": receipt_path}));
    assert_eq!(read_receipt["kind"], "runtime_request");
    assert_eq!(
        read_receipt["document"]["receipt"]["source"],
        "headless_sim"
    );
    assert_eq!(read_receipt["receipt"]["source"], "headless_sim");

    // Validate the runtime receipt document separately as engine simulation evidence.
    let validated = client.call_ok("vpx_headless_sim_validate", json!({"path": receipt_path}));
    assert_eq!(validated["schema_version"], 1);
    assert_eq!(validated["verdict"], "simulation_verified", "{validated}");
    assert_eq!(validated["issues"], json!([]));
    assert_eq!(validated["runtime_tested"], false);
    assert_eq!(validated["validation"]["source"], "headless_sim");
    assert_eq!(
        validated["validation"]["simulation"]["protocol"],
        "vpxsim/1"
    );
    assert_eq!(
        validated["validation"]["not_applicable"],
        json!([
            "rendering",
            "captures",
            "controller_emulation",
            "nvram",
            "full_player_compatibility"
        ])
    );
    // A report without a scenario is not a runtime validation request.
    client.call_error("vpx_headless_sim_validate", json!({"path": report_path}));
    // Read-only access refuses traversal, absolute paths and missing files.
    for path in [
        "../outside.json",
        report_path,
        "missing.json",
        output_canonical.join(report_path).to_str().unwrap(),
    ] {
        if path == report_path {
            continue;
        }
        let _ = client.call_error("vpx_headless_sim_read", json!({"path": path}));
    }
    client.call_error(
        "vpx_headless_sim_read",
        json!({"path": output_canonical.join(report_path).to_str().unwrap()}),
    );
    // Invalid run steps fail closed before launch.
    let error = client.call_error(
        "vpx_headless_sim_run",
        json!({
            "path": "tables/Stub.vpx",
            "steps": [{ "id": "shot", "kind": "capture", "window": "playfield", "out": "shots" }]
        }),
    );
    assert!(error.contains("capture"), "{error}");
    Ok(())
}

#[test]
fn mcp_headless_sim_timeout_returns_rejected_simulation_receipt() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let tables = dir.path().join("tables-root");
    let output = dir.path().join("output-root");
    std::fs::create_dir_all(&tables)?;
    std::fs::create_dir_all(&output)?;
    make_table(&tables)?;
    let stub = stub_engine(dir.path())?;
    let tables_text = tables.display().to_string();
    let output_text = output.display().to_string();
    let stub_text = stub.display().to_string();
    let mut client = McpClient::spawn(&[
        ("VPX_TABLES_ROOT", &tables_text),
        ("VPX_OUTPUT_ROOT", &output_text),
        ("VPX_PLAYER_EXE", &stub_text),
        ("VPX_ENABLE_RUNTIME_MCP", "1"),
        ("VPX_ENABLE_HEADLESS_SIM", "1"),
        ("STUB_SLEEP_SECONDS", "5"),
    ]);
    let started = std::time::Instant::now();
    let run = client.call_ok(
        "vpx_headless_sim_run",
        json!({
            "path": "tables/Stub.vpx",
            "simulation": { "duration_ms": 1000 },
            "timeout_ms": 300
        }),
    );
    assert_eq!(run["report"]["result"], "timeout", "{run}");
    assert_eq!(run["validation"]["verdict"], "rejected", "{run}");
    assert!(
        run["validation"]["issues"]
            .as_array()
            .unwrap()
            .contains(&json!("timeout")),
        "{run}"
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    Ok(())
}
