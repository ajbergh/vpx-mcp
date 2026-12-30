//! White-wood roadmap coverage for WW-07: embedded `assemble --dry-run [--json]`
//! and the reviewed MCP `vpx_apply_assemble_tree` bulk extracted-tree path.
//! Every fixture is generated; no VPX host is launched.
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Output, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Duration,
};
use vpin::vpx::gameitem::{
    GameItemEnum, dragpoint::DragPoint, light::Light, trigger::Trigger, wall::Wall,
};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_vpx-mcp")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn run(args: &[&str]) -> Output {
    Command::new(binary())
        .args(args)
        .output()
        .expect("run vpx-mcp")
}

fn points(x: f32, y: f32, width: f32, height: f32) -> Vec<DragPoint> {
    vec![
        DragPoint {
            x,
            y,
            ..Default::default()
        },
        DragPoint {
            x: x + width,
            y,
            ..Default::default()
        },
        DragPoint {
            x: x + width,
            y: y + height,
            ..Default::default()
        },
        DragPoint {
            x,
            y: y + height,
            ..Default::default()
        },
    ]
}

const WALLS: usize = 40;
const LIGHTS: usize = 35;
const TRIGGERS: usize = 25;

fn fixture_script(with_trigger_handlers: bool) -> String {
    let mut script = String::from("Option Explicit\r\nSub Main()\r\nEnd Sub\r\n");
    if with_trigger_handlers {
        for index in 0..TRIGGERS {
            script.push_str(&format!(
                "Sub Trig{index}_Hit()\r\nEnd Sub\r\nSub Trig{index}_UnHit()\r\nEnd Sub\r\n"
            ));
        }
    }
    script
}

/// Generates a 100-object table (walls, lights, triggers and script) and
/// extracts it into a real VPXTool tree, so assemble exercises the full path.
fn build_source_table(path: &Path) -> anyhow::Result<()> {
    vpin::vpx::new_minimal_vpx(path)?;
    let mut table = vpin::vpx::read(path)?;
    table.set_script(fixture_script(true));
    for index in 0..WALLS {
        let mut wall = Wall::default();
        wall.name = format!("Wall{index}");
        wall.timer.interval = 100;
        wall.drag_points = points(
            (index % 10) as f32 * 90.0,
            50.0 + (index / 10) as f32 * 100.0,
            30.0,
            30.0,
        );
        table.add_game_item(GameItemEnum::Wall(wall));
    }
    for index in 0..LIGHTS {
        let mut light = Light::default();
        light.name = format!("Light{index}");
        light.timer.interval = 100;
        light.drag_points = points(
            (index % 10) as f32 * 90.0,
            600.0 + (index / 10) as f32 * 100.0,
            10.0,
            10.0,
        );
        table.add_game_item(GameItemEnum::Light(light));
    }
    for index in 0..TRIGGERS {
        let mut trigger = Trigger::default();
        trigger.name = format!("Trig{index}");
        trigger.timer.interval = 100;
        trigger.drag_points = points(
            (index % 10) as f32 * 90.0,
            1200.0 + (index / 10) as f32 * 100.0,
            20.0,
            20.0,
        );
        table.add_game_item(GameItemEnum::Trigger(trigger));
    }
    vpin::vpx::write(path, &table)?;
    Ok(())
}

fn extract_tree(source: &Path, tree: &Path) -> anyhow::Result<PathBuf> {
    let output = run(&[
        "extract",
        "-o",
        tree.to_str().unwrap(),
        source.to_str().unwrap(),
    ]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&output.stdout),
        text(&output.stderr)
    );
    Ok(tree.to_path_buf())
}

fn copy_dir(source: &Path, destination: &Path) -> anyhow::Result<()> {
    fs::create_dir_all(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let target = destination.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn write_json(path: &Path, value: &Value) -> anyhow::Result<()> {
    fs::write(path, serde_json::to_vec_pretty(value)?)?;
    Ok(())
}

fn write_invalid_tree(dir: &Path) -> anyhow::Result<()> {
    fs::create_dir_all(dir.join("images"))?;
    fs::create_dir_all(dir.join("sounds"))?;
    fs::create_dir_all(dir.join("gameitems"))?;
    write_json(&dir.join("gamedata.json"), &json!({}))?;
    write_json(&dir.join("info.json"), &json!({}))?;
    write_json(&dir.join("collections.json"), &json!([]))?;
    write_json(&dir.join("materials.json"), &json!([]))?;
    write_json(&dir.join("images.json"), &json!([]))?;
    fs::write(dir.join("script.vbs"), b"Sub Noop()\r\nEnd Sub\r\n")?;
    write_json(
        &dir.join("gameitems").join("wall.Bad.json"),
        &json!({
            "Wall": {
                "name": "Bad",
                "drag_points": [{"x": 0.0, "y": 0.0, "z": 0.0}]
            }
        }),
    )?;
    write_json(
        &dir.join("gameitems.json"),
        &json!([{"file_name": "wall.Bad.json"}]),
    )?;
    Ok(())
}

fn tree_digest(root: &Path) -> anyhow::Result<String> {
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    fn walk(
        root: &Path,
        current: &Path,
        entries: &mut Vec<(String, Vec<u8>)>,
    ) -> anyhow::Result<()> {
        let mut children: Vec<_> = fs::read_dir(current)?.collect::<Result<Vec<_>, _>>()?;
        children.sort_by_key(|entry| entry.file_name());
        for entry in children {
            let path = entry.path();
            let relative = path
                .strip_prefix(root)?
                .to_string_lossy()
                .replace('\\', "/");
            if entry.file_type()?.is_dir() {
                entries.push((format!("{relative}/"), Vec::new()));
                walk(root, &path, entries)?;
            } else {
                entries.push((relative, fs::read(&path)?));
            }
        }
        Ok(())
    }
    walk(root, root, &mut entries)?;
    let mut digest = Sha256::new();
    for (name, bytes) in entries {
        digest.update(name.as_bytes());
        digest.update([0]);
        digest.update((bytes.len() as u64).to_le_bytes());
        digest.update(&bytes);
    }
    Ok(format!("{:x}", digest.finalize()))
}

fn sha256_file(path: &Path) -> anyhow::Result<String> {
    Ok(format!("{:x}", Sha256::digest(fs::read(path)?)))
}

#[test]
fn assemble_dry_run_json_human_and_actual_assemble_still_work() -> anyhow::Result<()> {
    let workspace = tempfile::tempdir()?;
    let projects = workspace.path().join("projects");
    let output_root = workspace.path().join("out");
    fs::create_dir_all(&projects)?;
    fs::create_dir_all(&output_root)?;
    let source = workspace.path().join("Fixture.vpx");
    build_source_table(&source)?;
    let tree = extract_tree(&source, &projects.join("Tree"))?;
    let output = output_root.join("DryRun.vpx");

    let dry = run(&[
        "assemble",
        "--dry-run",
        "--json",
        tree.to_str().unwrap(),
        output.to_str().unwrap(),
    ]);
    assert_eq!(
        dry.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&dry.stdout),
        text(&dry.stderr)
    );
    assert!(!output.exists(), "dry-run must not write the output");
    let report: Value = serde_json::from_slice(&dry.stdout)?;
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["mode"], "dry_run");
    assert_eq!(
        report["tree"].as_str().unwrap(),
        dunce::canonicalize(&tree)?.to_string_lossy()
    );
    assert_eq!(report["output"].as_str().unwrap(), output.to_str().unwrap());
    assert_eq!(report["output_exists"], false);
    assert_eq!(report["planned_output"]["write"], false);
    assert_eq!(
        report["planned_output"]["path"].as_str().unwrap(),
        output.to_str().unwrap()
    );
    assert!(
        report["planned_output"]["stream_summary"]
            .as_str()
            .unwrap_or_default()
            .contains("writes nothing")
    );
    assert_eq!(report["validation"]["status"], "clean");
    assert_eq!(report["validation"]["runtime_tested"], false);
    let counts = &report["validation"]["counts"];
    assert!(
        counts["game_items"].as_u64().unwrap_or(0) >= 100,
        "{counts}"
    );
    assert!(
        counts["walls"].as_u64().unwrap_or(0) >= WALLS as u64,
        "{counts}"
    );
    assert!(
        counts["lights"].as_u64().unwrap_or(0) >= LIGHTS as u64,
        "{counts}"
    );
    assert!(
        counts["triggers"].as_u64().unwrap_or(0) >= TRIGGERS as u64,
        "{counts}"
    );
    assert_eq!(counts["findings"], 0);
    assert_eq!(report["counts"], *counts);
    assert_eq!(report["findings"].as_array().map(Vec::len), Some(0));
    assert_eq!(
        report["validation"]["findings"].as_array().map(Vec::len),
        Some(0)
    );
    assert_eq!(report["runtime_tested"], false);

    // Human mode stays concise and still writes nothing.
    let human = run(&[
        "assemble",
        "--dry-run",
        tree.to_str().unwrap(),
        output.to_str().unwrap(),
    ]);
    assert_eq!(
        human.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&human.stdout),
        text(&human.stderr)
    );
    let summary = text(&human.stdout);
    assert!(summary.contains("assemble dry-run:"), "{summary}");
    assert!(summary.contains("clean"), "{summary}");
    assert!(summary.contains("game item"), "{summary}");
    assert!(!output.exists());

    // Omitted output path plans <tree>.vpx without creating it.
    let default_dry = run(&["assemble", "--dry-run", "--json", tree.to_str().unwrap()]);
    assert_eq!(
        default_dry.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&default_dry.stdout),
        text(&default_dry.stderr)
    );
    let default_report: Value = serde_json::from_slice(&default_dry.stdout)?;
    let default_output = tree.with_file_name("Tree.vpx");
    let expected_default = dunce::canonicalize(tree.parent().unwrap())?.join("Tree.vpx");
    assert_eq!(
        Path::new(default_report["output"].as_str().unwrap()),
        expected_default.as_path()
    );
    assert!(!default_output.exists());

    // The embedded CLI help exposes the new flags and keeps path metadata help.
    let help = run(&["assemble", "--help"]);
    assert_eq!(help.status.code(), Some(0), "{}", text(&help.stderr));
    let help_text = text(&help.stdout)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(help_text.contains("--dry-run"), "{help_text}");
    assert!(help_text.contains("--json"), "{help_text}");
    assert!(help_text.contains("metadata only"), "{help_text}");
    assert!(
        help_text.contains("matches extracted files by name under images/ and sounds/"),
        "{help_text}"
    );

    // Actual embedded assemble without --dry-run keeps working.
    let actual = run(&["assemble", tree.to_str().unwrap(), output.to_str().unwrap()]);
    assert_eq!(
        actual.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&actual.stdout),
        text(&actual.stderr)
    );
    assert!(output.is_file());
    assert!(text(&actual.stdout).contains("Successfully assembled"));
    assert!(matches!(
        vpin::vpx::verify(&output),
        vpin::vpx::VerifyResult::Ok(_)
    ));
    let table = vpin::vpx::read(&output)?;
    assert!(table.gameitems.len() >= 100);
    let mut file = vpin::vpx::open(&output)?;
    let data = file.read_gamedata()?;
    assert!(data.code.string.contains("Trig0_Hit"));
    Ok(())
}

#[test]
fn assemble_dry_run_findings_exit_3_and_invalid_input_exit_2() -> anyhow::Result<()> {
    let workspace = tempfile::tempdir()?;
    let tree = workspace.path().join("BadTree");
    write_invalid_tree(&tree)?;
    let output = workspace.path().join("BadOut.vpx");

    let findings = run(&[
        "assemble",
        "--dry-run",
        "--json",
        tree.to_str().unwrap(),
        output.to_str().unwrap(),
    ]);
    assert_eq!(
        findings.status.code(),
        Some(3),
        "stdout={} stderr={}",
        text(&findings.stdout),
        text(&findings.stderr)
    );
    assert!(!output.exists());
    let report: Value = serde_json::from_slice(&findings.stdout)?;
    assert_eq!(report["mode"], "dry_run");
    assert_eq!(report["validation"]["status"], "findings");
    assert!(report["counts"]["findings"].as_u64().unwrap_or(0) >= 1);
    assert!(
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|finding| finding["code"] == "geometry.points-too-few"),
        "{report}"
    );

    let human = run(&["assemble", "--dry-run", tree.to_str().unwrap()]);
    assert_eq!(human.status.code(), Some(3));
    assert!(text(&human.stdout).contains("findings"));
    assert!(!output.exists());

    let missing = workspace.path().join("NoTree");
    for args in [
        vec!["assemble", "--dry-run", missing.to_str().unwrap()],
        vec!["assemble", "--dry-run"],
        vec!["assemble", "--dry-run", tree.to_str().unwrap(), "--bogus"],
    ] {
        let output = run(&args);
        assert_eq!(
            output.status.code(),
            Some(2),
            "args={args:?} stdout={} stderr={}",
            text(&output.stdout),
            text(&output.stderr)
        );
    }

    let file = workspace.path().join("not-a-dir");
    fs::write(&file, b"x")?;
    let not_dir = run(&["assemble", "--dry-run", file.to_str().unwrap()]);
    assert_eq!(not_dir.status.code(), Some(2));
    Ok(())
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
                "clientInfo": {"name": "whitewood-assemble-test", "version": "1"}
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
            .recv_timeout(Duration::from_secs(180))
            .unwrap_or_else(|_| panic!("timed out waiting for {method} response"))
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

#[test]
fn mcp_assemble_tree_requires_gate_confirmation_roots_and_safe_paths() -> anyhow::Result<()> {
    let workspace = tempfile::tempdir()?;
    let projects = workspace.path().join("projects");
    let output = workspace.path().join("out");
    fs::create_dir_all(&projects)?;
    fs::create_dir_all(&output)?;
    let source = workspace.path().join("Fixture.vpx");
    build_source_table(&source)?;
    let tree = extract_tree(&source, &projects.join("Tree"))?;
    let projects_arg = projects.to_str().unwrap();
    let output_arg = output.to_str().unwrap();
    let base_args = json!({
        "directory": "Tree",
        "output_name": "Built.vpx",
        "confirm_apply": true
    });

    let mut no_env = McpClient::spawn(&[]);
    let error = no_env.call_error_text("vpx_apply_assemble_tree", base_args.clone());
    assert!(error.contains("VPX_ENABLE_WRITES=1"), "{error}");

    let mut gated_off = McpClient::spawn(&[
        ("VPX_PROJECTS_ROOT", projects_arg),
        ("VPX_OUTPUT_ROOT", output_arg),
    ]);
    let error = gated_off.call_error_text("vpx_apply_assemble_tree", base_args.clone());
    assert!(error.contains("VPX_ENABLE_WRITES=1"), "{error}");

    let mut configured = McpClient::spawn(&[
        ("VPX_PROJECTS_ROOT", projects_arg),
        ("VPX_OUTPUT_ROOT", output_arg),
        ("VPX_ENABLE_WRITES", "1"),
    ]);
    let tools = configured.tools();
    assert!(
        tools.iter().any(|tool| tool == "vpx_apply_assemble_tree"),
        "missing vpx_apply_assemble_tree"
    );

    let mut unconfirmed = base_args.clone();
    unconfirmed["confirm_apply"] = json!(false);
    let error = configured.call_error_text("vpx_apply_assemble_tree", unconfirmed);
    assert!(error.contains("confirm_apply=true"), "{error}");

    let mut bad_root = base_args.clone();
    bad_root["root"] = json!("cabinet");
    let error = configured.call_error_text("vpx_apply_assemble_tree", bad_root);
    assert!(
        error.contains("projects") && error.contains("assets"),
        "{error}"
    );

    let mut traversal = base_args.clone();
    traversal["directory"] = json!("../escape");
    let error = configured.call_error_text("vpx_apply_assemble_tree", traversal);
    assert!(error.contains("safe relative path"), "{error}");

    let mut absolute = base_args.clone();
    absolute["directory"] = json!(tree.to_string_lossy());
    let error = configured.call_error_text("vpx_apply_assemble_tree", absolute);
    assert!(error.contains("safe relative path"), "{error}");

    let mut missing = base_args.clone();
    missing["directory"] = json!("MissingTree");
    let error = configured.call_error_text("vpx_apply_assemble_tree", missing);
    assert!(
        error.contains("not found") || error.contains("MissingTree"),
        "{error}"
    );

    let mut no_projects =
        McpClient::spawn(&[("VPX_OUTPUT_ROOT", output_arg), ("VPX_ENABLE_WRITES", "1")]);
    let error = no_projects.call_error_text("vpx_apply_assemble_tree", base_args.clone());
    assert!(error.contains("VPX_PROJECTS_ROOT"), "{error}");
    assert!(error.contains("root=\"assets\""), "{error}");

    let mut no_output = McpClient::spawn(&[
        ("VPX_PROJECTS_ROOT", projects_arg),
        ("VPX_ENABLE_WRITES", "1"),
    ]);
    let error = no_output.call_error_text("vpx_apply_assemble_tree", base_args);
    assert!(error.contains("VPX_OUTPUT_ROOT"), "{error}");
    Ok(())
}

#[test]
fn mcp_apply_assemble_tree_publishes_verified_vpx_and_enforces_policy() -> anyhow::Result<()> {
    let workspace = tempfile::tempdir()?;
    let projects = workspace.path().join("projects");
    let assets = workspace.path().join("assets");
    let output_root = workspace.path().join("out");
    fs::create_dir_all(&projects)?;
    fs::create_dir_all(&assets)?;
    fs::create_dir_all(&output_root)?;
    let source = workspace.path().join("Fixture.vpx");
    build_source_table(&source)?;
    let tree = extract_tree(&source, &projects.join("Tree"))?;
    let asset_tree = extract_tree(&source, &assets.join("AssetsTree"))?;

    let invalid_tree = projects.join("InvalidTree");
    write_invalid_tree(&invalid_tree)?;
    let warning_tree = projects.join("WarningTree");
    copy_dir(&tree, &warning_tree)?;
    fs::write(
        warning_tree.join("script.vbs"),
        fixture_script(false).as_bytes(),
    )?;
    let compile_error_tree = projects.join("CompileErrorTree");
    copy_dir(&tree, &compile_error_tree)?;
    fs::write(
        compile_error_tree.join("script.vbs"),
        b"Option Explicit\r\nSub Main()\r\n  Dim count\r\n  Dim count\r\nEnd Sub\r\n",
    )?;

    let tree_before = tree_digest(&tree)?;
    let asset_tree_before = tree_digest(&asset_tree)?;
    let mut client = McpClient::spawn(&[
        ("VPX_PROJECTS_ROOT", projects.to_str().unwrap()),
        ("VPX_ASSETS_ROOT", assets.to_str().unwrap()),
        ("VPX_OUTPUT_ROOT", output_root.to_str().unwrap()),
        ("VPX_ENABLE_WRITES", "1"),
    ]);

    let report = client.call_ok(
        "vpx_apply_assemble_tree",
        json!({
            "directory": "Tree",
            "output_name": "Built.vpx",
            "confirm_apply": true
        }),
    );
    assert_eq!(report["schema_version"], 1, "{report}");
    assert_eq!(report["status"], "assembled", "{report}");
    assert_eq!(report["assembled"], true, "{report}");
    assert_eq!(report["root"], "projects", "{report}");
    assert_eq!(report["tree_path"], "Tree", "{report}");
    assert_eq!(report["output_name"], "Built.vpx", "{report}");
    let expected_output = dunce::canonicalize(&output_root)?.join("Built.vpx");
    let reported_output = report["output_path"]
        .as_str()
        .unwrap()
        .replace('/', std::path::MAIN_SEPARATOR_STR);
    assert_eq!(Path::new(&reported_output), expected_output.as_path());
    let output_bytes = fs::read(&expected_output)?;
    assert_eq!(
        report["output_size"].as_u64().unwrap(),
        output_bytes.len() as u64
    );
    assert_eq!(
        report["output_sha256"].as_str().unwrap(),
        sha256_file(&expected_output)?
    );
    assert_eq!(report["validation"]["status"], "clean", "{report}");
    assert!(
        report["validation"]["counts"]["game_items"]
            .as_u64()
            .unwrap_or(0)
            >= 100,
        "{report}"
    );
    assert_eq!(report["validation_summary"]["blocked"], false, "{report}");
    assert_eq!(report["validation_summary"]["errors"], 0, "{report}");
    let verification = &report["table_verification"];
    assert_eq!(verification["valid"], true, "{report}");
    assert_eq!(verification["mac_state"], "valid", "{report}");
    assert_eq!(verification["path"], "Built.vpx", "{report}");
    let mac = verification["mac"].as_str().expect("mac string");
    assert!(!mac.is_empty() && mac.bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert_eq!(
        verification["mac"], verification["computed_mac"],
        "{report}"
    );
    assert!(verification.get("sidecar_script").is_none(), "{report}");
    assert!(
        verification
            .get("warnings")
            .and_then(Value::as_array)
            .is_none_or(Vec::is_empty),
        "{report}"
    );
    assert_eq!(verification["script_lint"]["available"], true, "{report}");
    assert_eq!(report["tree_unchanged"], true, "{report}");
    assert_eq!(report["tree_sha256"].as_str().map(str::len), Some(64));
    assert_eq!(report["backup_created"], false, "{report}");
    assert!(
        report["staging_cleanup"]
            .as_str()
            .unwrap_or_default()
            .contains("removed"),
        "{report}"
    );
    assert_eq!(report["runtime_tested"], false, "{report}");
    assert!(matches!(
        vpin::vpx::verify(&expected_output),
        vpin::vpx::VerifyResult::Ok(_)
    ));
    let assembled = vpin::vpx::read(&expected_output)?;
    assert!(assembled.gameitems.len() >= 100);
    let mut assembled_file = vpin::vpx::open(&expected_output)?;
    let assembled_data = assembled_file.read_gamedata()?;
    assert!(assembled_data.code.string.contains("Trig0_Hit"));
    assert_eq!(tree_digest(&tree)?, tree_before, "tree must be unchanged");
    let mut entries: Vec<_> = fs::read_dir(&output_root)?
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    entries.sort();
    assert_eq!(entries, vec!["Built.vpx"]);
    assert!(
        !entries.iter().any(|name| name.starts_with(".vpx-assemble")),
        "{entries:?}"
    );

    // Existing outputs are refused without modifying the published file.
    let error = client.call_error_text(
        "vpx_apply_assemble_tree",
        json!({
            "directory": "Tree",
            "output_name": "Built.vpx",
            "confirm_apply": true
        }),
    );
    assert!(
        error.contains("already exists") || error.contains("Output already exists"),
        "{error}"
    );
    assert_eq!(fs::read(&expected_output)?, output_bytes);

    // Invalid trees fail closed even when warnings are allowed.
    for allow_warnings in [false, true] {
        let error = client.call_error_text(
            "vpx_apply_assemble_tree",
            json!({
                "directory": "InvalidTree",
                "output_name": "InvalidOut.vpx",
                "confirm_apply": true,
                "allow_warnings": allow_warnings
            }),
        );
        assert!(error.contains("validation blocked assembly"), "{error}");
        assert!(!output_root.join("InvalidOut.vpx").exists());
    }

    // Warning-only findings block by default and are permitted explicitly.
    let error = client.call_error_text(
        "vpx_apply_assemble_tree",
        json!({
            "directory": "WarningTree",
            "output_name": "WarningBlocked.vpx",
            "confirm_apply": true
        }),
    );
    assert!(error.contains("validation blocked assembly"), "{error}");
    assert!(error.contains("allow_warnings=true"), "{error}");
    assert!(!output_root.join("WarningBlocked.vpx").exists());

    let warned = client.call_ok(
        "vpx_apply_assemble_tree",
        json!({
            "directory": "WarningTree",
            "output_name": "WarningAllowed.vpx",
            "confirm_apply": true,
            "allow_warnings": true
        }),
    );
    assert_eq!(warned["status"], "assembled", "{warned}");
    assert_eq!(warned["validation"]["status"], "findings", "{warned}");
    assert_eq!(warned["validation_summary"]["blocked"], false, "{warned}");
    assert_eq!(
        warned["validation_summary"]["allow_warnings"], true,
        "{warned}"
    );
    assert!(
        warned["validation_summary"]["warnings"]
            .as_u64()
            .unwrap_or(0)
            >= 1,
        "{warned}"
    );
    assert_eq!(warned["table_verification"]["valid"], true, "{warned}");
    assert!(output_root.join("WarningAllowed.vpx").is_file());

    // Compile/preflight findings are promoted to errors and block even when
    // warnings are allowed.
    for allow_warnings in [false, true] {
        let error = client.call_error_text(
            "vpx_apply_assemble_tree",
            json!({
                "directory": "CompileErrorTree",
                "output_name": "CompileOut.vpx",
                "confirm_apply": true,
                "allow_warnings": allow_warnings
            }),
        );
        assert!(error.contains("validation blocked assembly"), "{error}");
        assert!(error.contains("error(s)"), "{error}");
        assert!(
            !output_root.join("CompileOut.vpx").exists(),
            "allow_warnings={allow_warnings} must not publish a compile-error tree"
        );
    }

    // The assets root works when selected explicitly and leaves the tree intact.
    let asset_report = client.call_ok(
        "vpx_apply_assemble_tree",
        json!({
            "directory": "AssetsTree",
            "output_name": "AssetsBuilt.vpx",
            "confirm_apply": true,
            "root": "assets"
        }),
    );
    assert_eq!(asset_report["root"], "assets", "{asset_report}");
    assert_eq!(asset_report["status"], "assembled", "{asset_report}");
    assert_eq!(
        asset_report["table_verification"]["valid"], true,
        "{asset_report}"
    );
    assert!(output_root.join("AssetsBuilt.vpx").is_file());
    assert_eq!(tree_digest(&asset_tree)?, asset_tree_before);
    Ok(())
}
