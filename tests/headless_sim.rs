//! Phase 1 `--headless-sim` CLI tests with a generated stub engine.
//!
//! No real Visual Pinball process is launched: the stub parses `-HeadlessSim`
//! from its arguments, copies the generated spec when asked and emits a
//! synthetic `vpxsim/1` JSON-lines stream from a test file.
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_vpx-mcp")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn sha256(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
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
if defined STUB_MARKER echo launched>\"%STUB_MARKER%\"\r\n\
if defined STUB_SPEC_COPY copy /Y \"%SPEC%\" \"%STUB_SPEC_COPY%\" >nul\r\n\
if defined STUB_STREAM_FILE type \"%STUB_STREAM_FILE%\"\r\n\
if defined STUB_HOLD_PIPE start \"\" /b ping -n 6 127.0.0.1 >nul\r\n\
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
[ -z \"$STUB_MARKER\" ] || printf launched > \"$STUB_MARKER\"\n\
[ -z \"$STUB_SPEC_COPY\" ] || cp \"$spec\" \"$STUB_SPEC_COPY\"\n\
[ -z \"$STUB_STREAM_FILE\" ] || cat \"$STUB_STREAM_FILE\"\n\
if [ -n \"$STUB_HOLD_PIPE\" ]; then sleep 5 & fi\n\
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

fn write_request(dir: &Path, request: &Value) -> anyhow::Result<PathBuf> {
    let path = dir.join("session.json");
    std::fs::write(&path, serde_json::to_vec_pretty(request)?)?;
    Ok(path)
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
    json!([{ "id": id, "x": x, "y": y, "z": z, "vx": 0.0, "vy": 0.0, "vz": 0.0, "radius": 25.0 }])
}

fn run_headless(
    dir: &Path,
    request_path: &Path,
    stub: Option<&Path>,
    extra_args: &[&str],
    envs: &[(&str, &str)],
    opt_in: bool,
) -> anyhow::Result<Output> {
    let mut command = Command::new(binary());
    command
        .arg("--headless-sim")
        .arg("--request")
        .arg(request_path)
        .args(extra_args)
        .current_dir(dir)
        .env("VPX_TABLES_ROOT", dir)
        .env_remove("VPX_ENABLE_PLAYER_SESSION")
        .env_remove("VPX_PLAYER_EXE")
        .env_remove("VPX_NVRAM_DIR")
        .stdin(Stdio::null());
    if opt_in {
        command.env("VPX_ENABLE_HEADLESS_SIM", "1");
    } else {
        command.env_remove("VPX_ENABLE_HEADLESS_SIM");
    }
    if let Some(stub) = stub {
        command.env("VPX_PLAYER_EXE", stub);
    }
    for (key, value) in envs {
        command.env(key, value);
    }
    for key in [
        "STUB_MARKER",
        "STUB_SPEC_COPY",
        "STUB_STREAM_FILE",
        "STUB_SLEEP_SECONDS",
        "STUB_HOLD_PIPE",
        "STUB_EXIT_CODE",
    ] {
        if !envs.iter().any(|(name, _)| *name == key) {
            command.env_remove(key);
        }
    }
    Ok(command.output()?)
}

fn parse_report(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "report is not JSON ({error}): stdout={} stderr={}",
            text(&output.stdout),
            text(&output.stderr)
        )
    })
}

fn validate_runtime_request_file(path: &Path) -> anyhow::Result<(i32, Value, String)> {
    let bytes = std::fs::read(path)?;
    let mut child = Command::new(binary())
        .arg("--runtime-receipt")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    child.stdin.take().expect("stdin").write_all(&bytes)?;
    let output = child.wait_with_output()?;
    let code = output.status.code().unwrap_or(-1);
    let report = if code == 0 {
        serde_json::from_slice(&output.stdout)?
    } else {
        Value::Null
    };
    Ok((code, report, text(&output.stderr)))
}

fn base_request(steps: Value) -> Value {
    json!({
        "schema_version": 1,
        "table": "tables/Stub.vpx",
        "simulation": { "duration_ms": 1000 },
        "steps": steps,
    })
}

#[test]
fn opt_in_exe_and_table_resolution_refuse_before_launch() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let table = make_table(dir.path())?;
    let stub = stub_engine(dir.path())?;
    let marker = dir.path().join("launched.marker");
    let request_path = write_request(dir.path(), &base_request(json!([])))?;
    let marker_text = marker.display().to_string();
    let stub_text = stub.display().to_string();

    // Missing dedicated opt-in env (VPX_ENABLE_PLAYER_SESSION is not accepted).
    let output = run_headless(
        dir.path(),
        &request_path,
        Some(&stub),
        &[],
        &[("STUB_MARKER", &marker_text)],
        false,
    )?;
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("VPX_HEADLESS_SIM_INVALID_INPUT"),
        "{stderr}"
    );
    assert!(stderr.contains("VPX_ENABLE_HEADLESS_SIM=1"), "{stderr}");
    assert!(!marker.exists(), "stub must not launch without opt-in");

    // Missing engine executable environment variable.
    let output = run_headless(
        dir.path(),
        &request_path,
        None,
        &[],
        &[("STUB_MARKER", &marker_text)],
        true,
    )?;
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("VPX_HEADLESS_SIM_INVALID_INPUT"),
        "{stderr}"
    );
    assert!(stderr.contains("VPX_PLAYER_EXE"), "{stderr}");
    assert!(!marker.exists(), "stub must not launch without engine env");

    // Missing executable file.
    let missing_exe = dir.path().join("missing-engine.exe");
    let output = run_headless(
        dir.path(),
        &request_path,
        Some(&missing_exe),
        &[],
        &[("STUB_MARKER", &marker_text)],
        true,
    )?;
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
    assert!(
        text(&output.stderr).contains("engine executable"),
        "{}",
        text(&output.stderr)
    );
    assert!(!marker.exists());

    // Table resolution refusal through the shared table-path rule.
    let bad_table = json!({
        "schema_version": 1,
        "table": "tables/Missing.vpx",
        "steps": [],
    });
    let bad_request = write_request(dir.path(), &bad_table)?;
    let output = run_headless(
        dir.path(),
        &bad_request,
        Some(&stub),
        &[],
        &[("STUB_MARKER", &marker_text)],
        true,
    )?;
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("VPX_HEADLESS_SIM_INVALID_INPUT"),
        "{stderr}"
    );
    assert!(stderr.contains("Cannot resolve table"), "{stderr}");
    assert!(!marker.exists());

    // Request validation errors (unknown field / bad schema version / request exe).
    let schema_two = json!({
        "schema_version": 2,
        "table": "tables/Stub.vpx",
        "steps": [],
    });
    let schema_path = write_request(dir.path(), &schema_two)?;
    let output = run_headless(dir.path(), &schema_path, Some(&stub), &[], &[], true)?;
    assert_eq!(output.status.code(), Some(2));
    assert!(
        text(&output.stderr).contains("schema_version must be 1"),
        "{}",
        text(&output.stderr)
    );
    let arbitrary_exe = json!({
        "schema_version": 1,
        "table": "tables/Stub.vpx",
        "player": { "exe": stub_text },
        "steps": [],
    });
    let arbitrary_path = write_request(dir.path(), &arbitrary_exe)?;
    let output = run_headless(dir.path(), &arbitrary_path, Some(&stub), &[], &[], true)?;
    assert_eq!(output.status.code(), Some(2));
    assert!(
        text(&output.stderr).contains("unknown field `player`")
            || text(&output.stderr).contains("invalid request JSON"),
        "{}",
        text(&output.stderr)
    );
    let _ = table;
    Ok(())
}

#[test]
fn spec_generation_maps_steps_self_driver_and_keeps_source_untouched() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let table = make_table(dir.path())?;
    let sidecar = table.with_extension("ini");
    std::fs::write(&sidecar, b"[Player]\r\n")?;
    let source_table_before = std::fs::read(&table)?;
    let source_sidecar_before = std::fs::read(&sidecar)?;
    let stub = stub_engine(dir.path())?;
    let stream = write_stream(
        dir.path(),
        "stream.jsonl",
        &[
            sim_line(0, 0, "start", json!({"table": "stub"})),
            sim_line(1, 0, "ready", json!({"parts": 1})),
            sim_line(
                2,
                0,
                "action",
                json!({"index": 0, "type": "input", "action": "LeftFlipper", "state": true}),
            ),
            sim_line(
                3,
                100,
                "action",
                json!({"index": 1, "type": "input", "action": "LeftFlipper", "state": false}),
            ),
            sim_line(4, 100, "action", json!({"index": 2, "type": "ball.create"})),
            sim_line(
                5,
                150,
                "state",
                json!({
                    "frame": 15,
                    "full": true,
                    "balls": state_ball(1, 100.0, 200.0, 25.0),
                }),
            ),
            sim_line(
                6,
                500,
                "done",
                json!({"reason": "duration", "exitCode": 0, "scriptErrors": 0}),
            ),
        ],
    )?;
    let spec_copy = dir.path().join("spec-copy.json");
    let report_path = dir.path().join("report.json");
    let runtime_path = dir.path().join("runtime.json");
    let out_root = dir.path().join("out");
    let marker = dir.path().join("launched.marker");
    let request = json!({
        "schema_version": 1,
        "id": "mapping-test",
        "table": "tables/Stub.vpx",
        "keys": { "flipper": "LeftFlipper" },
        "keys_comment_ignored": null,
        "self_driver": "' driver snippet\r\nVPXSim.Emit \"drv\"\r\n",
        "simulation": {
            "duration_ms": 500,
            "frame_ms": 10.0,
            "physics_step_ms": 1,
            "seed": 7,
            "script_timeout_ms": 500,
            "stop_on_script_error": true,
            "sampling_every_ms": 50,
            "sampling_include": ["balls"],
            "plugins": []
        },
        "steps": [
            { "id": "down", "kind": "key_down", "name": "flipper" },
            { "id": "wait1", "kind": "wait", "ms": 100 },
            { "id": "up", "kind": "key_up", "name": "LeftFlipper" },
            { "id": "inject", "kind": "ball_inject", "x": 100.0, "y": 200.0, "z": 25.0, "vx": 1.0, "vy": -2.0, "vz": 0.0 },
            { "id": "wait2", "kind": "wait", "ms": 50 },
            {
                "id": "where",
                "kind": "expect_ball",
                "region": { "min_x": 90, "max_x": 110, "min_y": 190, "max_y": 210 },
                "timeout_ms": 300
            }
        ]
    });
    // Remove the intentionally invalid comment key before writing the request.
    let mut request = request;
    request
        .as_object_mut()
        .unwrap()
        .remove("keys_comment_ignored");
    let request_path = write_request(dir.path(), &request)?;
    let envs = [
        ("STUB_MARKER", marker.display().to_string()),
        ("STUB_SPEC_COPY", spec_copy.display().to_string()),
        ("STUB_STREAM_FILE", stream.display().to_string()),
    ];
    let env_refs: Vec<(&str, &str)> = envs.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let output = run_headless(
        dir.path(),
        &request_path,
        Some(&stub),
        &[
            "--json",
            report_path.to_str().unwrap(),
            "--runtime-request",
            runtime_path.to_str().unwrap(),
            "--out-root",
            out_root.to_str().unwrap(),
        ],
        &env_refs,
        true,
    )?;
    let code = output.status.code();
    let report = parse_report(&output);
    assert_eq!(
        code,
        Some(0),
        "stderr={} report={report}",
        text(&output.stderr)
    );
    assert!(marker.is_file());

    // Source table and sidecar are untouched.
    assert_eq!(std::fs::read(&table)?, source_table_before);
    assert_eq!(std::fs::read(&sidecar)?, source_sidecar_before);

    // Generated engine spec.
    let spec: Value = serde_json::from_slice(&std::fs::read(&spec_copy)?)?;
    assert_eq!(spec["version"], 1, "{spec}");
    let spec_table = PathBuf::from(spec["table"].as_str().unwrap());
    assert!(spec_table.is_file(), "{spec}");
    let out_root_canonical = dunce::canonicalize(&out_root)?;
    assert!(
        dunce::canonicalize(&spec_table)?.starts_with(&out_root_canonical),
        "working table must be under the output root: {spec}"
    );
    assert_eq!(
        std::fs::read(&spec_table)?,
        source_table_before,
        "working copy bytes match source"
    );
    let spec_table_ini = PathBuf::from(spec["tableIni"].as_str().unwrap());
    assert!(spec_table_ini.is_file());
    assert!(dunce::canonicalize(&spec_table_ini)?.starts_with(&out_root_canonical));
    assert_ne!(spec_table_ini, sidecar);
    assert_eq!(std::fs::read(&spec_table_ini)?, source_sidecar_before);
    let spec_ini = PathBuf::from(spec["ini"].as_str().unwrap());
    assert!(spec_ini.is_file());
    assert!(dunce::canonicalize(&spec_ini)?.starts_with(&out_root_canonical));
    assert_eq!(spec["simulation"]["durationMs"], 500);
    assert_eq!(spec["simulation"]["frameMs"], 10.0);
    assert_eq!(spec["simulation"]["physicsStepMs"], 1.0);
    assert_eq!(spec["simulation"]["seed"], 7);
    assert_eq!(spec["simulation"]["scriptTimeoutMs"], 500);
    assert_eq!(spec["simulation"]["stopOnScriptError"], true);
    assert_eq!(spec["simulation"]["plugins"], json!([]));
    assert_eq!(spec["sampling"]["everyMs"], 50);
    assert_eq!(spec["sampling"]["include"], json!(["balls"]));
    let scripts = spec["scripts"].as_array().expect("scripts");
    assert_eq!(scripts.len(), 1, "{spec}");
    let driver_path = PathBuf::from(scripts[0].as_str().unwrap());
    assert!(driver_path.is_file());
    assert_eq!(
        std::fs::read_to_string(&driver_path)?,
        "' driver snippet\r\nVPXSim.Emit \"drv\"\r\n"
    );
    let actions = spec["actions"].as_array().expect("actions");
    assert_eq!(actions.len(), 3, "{actions:?}");
    assert_eq!(
        actions[0],
        json!({"atMs": 0, "type": "input", "action": "LeftFlipper", "state": true})
    );
    assert_eq!(
        actions[1],
        json!({"atMs": 100, "type": "input", "action": "LeftFlipper", "state": false})
    );
    assert_eq!(actions[2]["atMs"], 100);
    assert_eq!(actions[2]["type"], "ball.create");
    assert_eq!(actions[2]["x"], 100.0);
    assert_eq!(actions[2]["y"], 200.0);
    assert_eq!(actions[2]["z"], 25.0);
    assert_eq!(actions[2]["vx"], 1.0);
    assert_eq!(actions[2]["vy"], -2.0);
    assert_eq!(actions[2]["radius"], 25.0);
    assert_eq!(actions[2]["mass"], 1.0);

    // Report fields and step mapping results.
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["id"], "mapping-test");
    assert_eq!(report["result"], "completed");
    assert_eq!(report["exit_code"], 0);
    assert_eq!(report["runtime_tested"], false);
    assert_eq!(report["protocol"], "vpxsim/1");
    assert_eq!(
        report["engine"]["exe"],
        dunce::canonicalize(&stub)?.display().to_string()
    );
    assert_eq!(
        report["hashes"]["source_table_sha256"],
        sha256(&source_table_before)
    );
    assert_eq!(
        report["hashes"]["working_copy_sha256"],
        sha256(&source_table_before)
    );
    let driver_hash = sha256(b"' driver snippet\r\nVPXSim.Emit \"drv\"\r\n");
    assert_eq!(report["hashes"]["self_driver_sha256"], driver_hash);
    assert_eq!(report["hashes"]["self_driver_bytes"], 37);
    assert_eq!(
        report["resolved_table"],
        dunce::canonicalize(&table)?.display().to_string()
    );
    let work_dir = PathBuf::from(report["work_dir"].as_str().unwrap());
    assert!(dunce::canonicalize(&work_dir)?.starts_with(&out_root_canonical));
    assert!(
        report["command_line"]
            .as_str()
            .unwrap()
            .contains("-HeadlessSim")
    );
    assert!(
        report["command_line"]
            .as_str()
            .unwrap()
            .contains("spec.json")
    );
    assert_eq!(
        report["working_directory"].as_str().unwrap(),
        work_dir.display().to_string()
    );
    let sim_jsonl = PathBuf::from(report["sim_jsonl"].as_str().unwrap());
    assert!(sim_jsonl.is_file());
    assert!(std::fs::read_to_string(&sim_jsonl)?.contains("VPXSIM {\"protocol\":\"vpxsim/1\""));
    let steps = report["steps"].as_array().expect("steps");
    assert_eq!(steps.len(), 6, "{steps:?}");
    for step in steps {
        assert_eq!(step["ok"], true, "{step}");
    }
    assert_eq!(steps[0]["action"], "LeftFlipper");
    assert_eq!(steps[0]["executed"], true);
    assert_eq!(steps[2]["executed"], true);
    assert_eq!(steps[3]["action_index"], 2);
    assert_eq!(steps[4]["wait_ms"], 50);
    let findings = report["findings"].as_array().expect("findings");
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0]["kind"], "expect_ball");
    assert_eq!(findings[0]["passed"], true, "{findings:?}");
    assert_eq!(report["final_state"]["ball_count"], 1);
    assert_eq!(report["final_state"]["balls"][0]["x"], 100.0);
    assert!(report["receipt"]["source"] == "headless_sim");
    assert_eq!(report["receipt"]["simulation"]["actions_generated"], 3);
    let notes = text(serde_json::to_string(&report["notes"])?.as_bytes());
    assert!(notes.contains("runtime_tested=false"), "{notes}");
    assert!(notes.contains("headless_sim"), "{notes}");

    // --json and --runtime-request files are written fresh.
    let written: Value = serde_json::from_slice(&std::fs::read(&report_path)?)?;
    assert_eq!(written["id"], "mapping-test");
    let runtime: Value = serde_json::from_slice(&std::fs::read(&runtime_path)?)?;
    assert_eq!(runtime["schema_version"], 1);
    assert_eq!(runtime["receipt"]["source"], "headless_sim");
    assert_eq!(runtime["scenario"]["id"], "mapping-test");
    assert_eq!(runtime["scenario"]["steps"].as_array().unwrap().len(), 6);
    assert_eq!(runtime["receipt"]["simulation"]["actions_generated"], 3);

    // The written runtime-request document is accepted by --runtime-receipt as
    // headless simulation evidence, not as a player receipt.
    let (validated_code, validated, validated_stderr) =
        validate_runtime_request_file(&runtime_path)?;
    assert_eq!(validated_code, 0, "{validated_stderr}");
    assert_eq!(validated["verdict"], "simulation_diagnostic", "{validated}");
    assert_eq!(validated["source"], "headless_sim", "{validated}");
    assert_eq!(validated["issues"], json!([]), "{validated}");
    assert_eq!(validated["runtime_tested"], false);
    assert_eq!(validated["simulation"]["protocol"], "vpxsim/1");
    assert_eq!(validated["simulation"]["actions_generated"], 3);
    assert_eq!(validated["simulation"]["state_events"], 1, "{validated}");
    assert_eq!(
        validated["not_applicable"],
        json!([
            "rendering",
            "captures",
            "controller_emulation",
            "nvram",
            "full_player_compatibility"
        ])
    );
    assert!(
        validated["note"]
            .as_str()
            .unwrap_or_default()
            .contains("engine/script/physics evidence only"),
        "{validated}"
    );
    Ok(())
}

#[test]
fn self_driver_file_is_copied_into_disposable_harness_and_traversal_is_rejected()
-> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    make_table(dir.path())?;
    let stub = stub_engine(dir.path())?;
    let stream = write_stream(
        dir.path(),
        "stream.jsonl",
        &[
            sim_line(0, 0, "start", json!({})),
            sim_line(1, 0, "ready", json!({})),
            sim_line(2, 10, "state", json!({"full": true, "balls": []})),
            sim_line(3, 10, "done", json!({"reason": "duration", "exitCode": 0})),
        ],
    )?;
    let out_root = dir.path().join("out");
    let assets = out_root.join("assets");
    std::fs::create_dir_all(&assets)?;
    std::fs::write(assets.join("driver.vbs"), b"' external driver\r\n")?;
    let spec_copy = dir.path().join("spec-copy.json");
    let request = json!({
        "schema_version": 1,
        "table": "tables/Stub.vpx",
        "self_driver_file": "assets/driver.vbs",
        "simulation": { "duration_ms": 100 },
        "steps": []
    });
    let request_path = write_request(dir.path(), &request)?;
    let spec_text = spec_copy.display().to_string();
    let stream_text = stream.display().to_string();
    let out_text = out_root.display().to_string();
    let output = run_headless(
        dir.path(),
        &request_path,
        Some(&stub),
        &["--out-root", &out_text],
        &[
            ("STUB_SPEC_COPY", &spec_text),
            ("STUB_STREAM_FILE", &stream_text),
        ],
        true,
    )?;
    let report = parse_report(&output);
    assert_eq!(
        output.status.code(),
        Some(0),
        "{} {report}",
        text(&output.stderr)
    );
    let spec: Value = serde_json::from_slice(&std::fs::read(&spec_copy)?)?;
    let scripts = spec["scripts"].as_array().expect("scripts");
    assert_eq!(scripts.len(), 1);
    let driver_path = PathBuf::from(scripts[0].as_str().unwrap());
    assert!(driver_path.is_file());
    assert!(dunce::canonicalize(&driver_path)?.starts_with(dunce::canonicalize(&out_root)?));
    assert_eq!(
        std::fs::read_to_string(&driver_path)?,
        "' external driver\r\n"
    );
    assert_eq!(
        report["hashes"]["self_driver_sha256"],
        sha256(b"' external driver\r\n")
    );

    // Parent traversal in self_driver_file is refused before launch.
    let escaped = json!({
        "schema_version": 1,
        "table": "tables/Stub.vpx",
        "self_driver_file": "../outside.vbs",
        "steps": []
    });
    let escaped_path = write_request(dir.path(), &escaped)?;
    let output = run_headless(
        dir.path(),
        &escaped_path,
        Some(&stub),
        &["--out-root", &out_text],
        &[],
        true,
    )?;
    assert_eq!(output.status.code(), Some(2));
    let stderr = text(&output.stderr);
    assert!(stderr.contains("self_driver_file"), "{stderr}");

    // A missing self_driver_file is also invalid input, not a launch.
    let missing = json!({
        "schema_version": 1,
        "table": "tables/Stub.vpx",
        "self_driver_file": "assets/missing.vbs",
        "steps": []
    });
    let missing_path = write_request(dir.path(), &missing)?;
    let output = run_headless(
        dir.path(),
        &missing_path,
        Some(&stub),
        &["--out-root", &out_text],
        &[],
        true,
    )?;
    assert_eq!(output.status.code(), Some(2));
    assert!(
        text(&output.stderr).contains("self_driver_file"),
        "{}",
        text(&output.stderr)
    );
    Ok(())
}

#[test]
fn stream_parsing_supports_markers_actions_unknown_events_and_engine_metadata() -> anyhow::Result<()>
{
    let dir = tempfile::tempdir()?;
    make_table(dir.path())?;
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
            sim_line(1, 0, "ready", json!({"physicsProfile": 2, "parts": 4})),
            sim_line(
                2,
                20,
                "action",
                json!({"index": 0, "type": "input", "action": "LaunchBall", "state": true}),
            ),
            sim_line(3, 50, "marker", json!({"name": "score", "value": 42})),
            sim_line(4, 60, "future_telemetry", json!({"optional": true})),
            sim_line(
                5,
                100,
                "state",
                json!({"frame": 6, "full": true, "balls": state_ball(1, 10.0, 20.0, 0.0)}),
            ),
            sim_line(
                6,
                100,
                "done",
                json!({"reason": "duration", "exitCode": 0, "ballCount": 1, "scriptErrors": 0}),
            ),
        ],
    )?;
    let request = json!({
        "schema_version": 1,
        "table": "tables/Stub.vpx",
        "simulation": { "duration_ms": 100 },
        "steps": [
            { "id": "launch", "kind": "key_down", "name": "LaunchBall" },
            { "id": "score", "kind": "wait_log", "pattern": "score", "timeout_ms": 100 },
            { "id": "where", "kind": "expect_ball", "region": { "min_x": 0, "max_x": 20, "min_y": 10, "max_y": 30 } }
        ]
    });
    let request_path = write_request(dir.path(), &request)?;
    let stream_text = stream.display().to_string();
    let spec_copy = dir.path().join("spec-no-ini.json");
    let spec_copy_text = spec_copy.display().to_string();
    let output = run_headless(
        dir.path(),
        &request_path,
        Some(&stub),
        &[],
        &[
            ("STUB_STREAM_FILE", &stream_text),
            ("STUB_SPEC_COPY", &spec_copy_text),
        ],
        true,
    )?;
    let report = parse_report(&output);

    let spec: Value = serde_json::from_slice(&std::fs::read(&spec_copy)?)?;
    assert!(
        spec.get("tableIni").is_none(),
        "absent tableIni must be omitted, not null: {spec}"
    );
    assert_eq!(
        output.status.code(),
        Some(0),
        "{} {report}",
        text(&output.stderr)
    );
    assert_eq!(report["result"], "completed");
    assert_eq!(report["engine"]["version"], "10.9-test");
    assert_eq!(report["engine"]["build"], 9001);
    assert_eq!(report["done"]["reason"], "duration");
    assert_eq!(report["observations"][0]["name"], "score");
    assert_eq!(report["observations"][0]["value"], 42);
    assert_eq!(report["action_events"][0]["action"], "LaunchBall");
    assert_eq!(report["unknown_event_types"], json!(["future_telemetry"]));
    let notes = text(serde_json::to_string(&report["notes"])?.as_bytes());
    assert!(notes.contains("unknown VPXSIM event"), "{notes}");
    let steps = report["steps"].as_array().expect("steps");
    assert_eq!(steps[0]["ok"], true);
    assert_eq!(steps[0]["executed"], true);
    assert_eq!(steps[1]["ok"], true, "{steps:?}");
    assert!(
        steps[1]["detail"]
            .as_str()
            .unwrap()
            .contains("matched marker")
    );
    assert_eq!(steps[2]["ok"], true);
    assert_eq!(report["events_seen"], 7);
    let timeline = report["timeline"].as_array().expect("timeline");
    assert!(timeline.iter().any(|event| event["kind"] == "ball"));
    assert!(timeline.iter().any(|event| event["kind"] == "note"));
    assert!(timeline.iter().any(|event| event["kind"] == "input"));
    Ok(())
}

#[test]
fn done_event_script_errors_mark_completed_run_failed_and_reject_receipt() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    make_table(dir.path())?;
    let stub = stub_engine(dir.path())?;
    let stream = write_stream(
        dir.path(),
        "done-script-errors.jsonl",
        &[
            sim_line(0, 0, "start", json!({})),
            sim_line(1, 0, "ready", json!({})),
            sim_line(
                2,
                30,
                "done",
                json!({"reason": "duration", "exitCode": 0, "scriptErrors": 2}),
            ),
        ],
    )?;
    let request_path = write_request(dir.path(), &base_request(json!([])))?;
    let runtime_path = dir.path().join("done-script-errors.runtime.json");
    let runtime_text = runtime_path.display().to_string();
    let stream_text = stream.display().to_string();
    let output = run_headless(
        dir.path(),
        &request_path,
        Some(&stub),
        &["--runtime-request", &runtime_text],
        &[("STUB_STREAM_FILE", &stream_text), ("STUB_EXIT_CODE", "0")],
        true,
    )?;
    let report = parse_report(&output);
    assert_eq!(output.status.code(), Some(3), "{report}");
    assert_eq!(report["result"], "failed", "{report}");
    assert_eq!(report["done"]["script_errors"], 2, "{report}");
    assert_eq!(
        report["receipt"]["simulation"]["script_error_count"], 2,
        "{report}"
    );
    assert!(
        report["notes"].as_array().unwrap().iter().any(|note| note
            .as_str()
            .unwrap_or_default()
            .contains("done event reported 2 script error")),
        "{report}"
    );
    let (code, validated, stderr) = validate_runtime_request_file(&runtime_path)?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(validated["verdict"], "rejected", "{validated}");
    assert!(
        validated["issues"]
            .as_array()
            .unwrap()
            .contains(&json!("script_errors_observed")),
        "{validated}"
    );
    Ok(())
}

#[test]
fn script_and_engine_error_events_are_bounded_and_fail_the_run() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    make_table(dir.path())?;
    let stub = stub_engine(dir.path())?;
    let stream = write_stream(
        dir.path(),
        "script-error.jsonl",
        &[
            sim_line(0, 0, "start", json!({})),
            sim_line(1, 0, "ready", json!({})),
            sim_line(
                2,
                25,
                "script_error",
                json!({"type": "Runtime", "line": 12, "column": 4, "description": "boom"}),
            ),
            sim_line(
                3,
                30,
                "done",
                json!({"reason": "script_error", "exitCode": 1}),
            ),
        ],
    )?;
    let request_path = write_request(dir.path(), &base_request(json!([])))?;
    let stream_text = stream.display().to_string();
    let output = run_headless(
        dir.path(),
        &request_path,
        Some(&stub),
        &[],
        &[("STUB_STREAM_FILE", &stream_text), ("STUB_EXIT_CODE", "1")],
        true,
    )?;
    let report = parse_report(&output);
    assert_eq!(
        output.status.code(),
        Some(3),
        "{} {report}",
        text(&output.stderr)
    );
    assert_eq!(report["result"], "failed");
    assert_eq!(report["exit_code"], 1);
    assert_eq!(report["script_errors"][0]["type"], "Runtime");
    assert_eq!(report["script_errors"][0]["line"], 12);
    assert_eq!(report["script_errors"][0]["column"], 4);
    assert_eq!(report["script_errors"][0]["description"], "boom");
    let notes = text(serde_json::to_string(&report["notes"])?.as_bytes());
    assert!(notes.contains("script_error"), "{notes}");

    // Engine protocol error event.
    let error_stream = write_stream(
        dir.path(),
        "error-event.jsonl",
        &[
            sim_line(0, 0, "start", json!({})),
            sim_line(
                1,
                5,
                "error",
                json!({"message": "invalid spec", "exitCode": 2}),
            ),
        ],
    )?;
    let error_text = error_stream.display().to_string();
    let output = run_headless(
        dir.path(),
        &request_path,
        Some(&stub),
        &[],
        &[("STUB_STREAM_FILE", &error_text), ("STUB_EXIT_CODE", "2")],
        true,
    )?;
    let report = parse_report(&output);
    assert_eq!(
        output.status.code(),
        Some(3),
        "{} {report}",
        text(&output.stderr)
    );
    assert_eq!(report["result"], "failed");
    assert_eq!(report["engine_errors"][0]["message"], "invalid spec");
    assert_eq!(report["engine_errors"][0]["exit_code"], 2);
    Ok(())
}

#[test]
fn assertions_evaluate_regions_and_stuck_ball_from_synthetic_state() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    make_table(dir.path())?;
    let stub = stub_engine(dir.path())?;
    let stationary_stream = write_stream(
        dir.path(),
        "stationary.jsonl",
        &[
            sim_line(0, 0, "start", json!({})),
            sim_line(1, 0, "ready", json!({})),
            sim_line(
                2,
                0,
                "state",
                json!({"full": true, "balls": state_ball(1, 100.0, 200.0, 0.0)}),
            ),
            sim_line(
                3,
                1000,
                "state",
                json!({"full": true, "balls": state_ball(1, 100.0, 200.0, 0.0)}),
            ),
            sim_line(
                4,
                1000,
                "done",
                json!({"reason": "duration", "exitCode": 0}),
            ),
        ],
    )?;
    let request = json!({
        "schema_version": 1,
        "table": "tables/Stub.vpx",
        "simulation": { "duration_ms": 1000 },
        "steps": [
            { "id": "region", "kind": "expect_ball", "region": { "min_x": 90, "max_x": 110, "min_y": 190, "max_y": 210 } },
            { "id": "stuck", "kind": "stuck_ball", "ms": 500 }
        ]
    });
    let request_path = write_request(dir.path(), &request)?;
    let stream_text = stationary_stream.display().to_string();
    let output = run_headless(
        dir.path(),
        &request_path,
        Some(&stub),
        &[],
        &[("STUB_STREAM_FILE", &stream_text)],
        true,
    )?;
    let report = parse_report(&output);
    assert_eq!(
        output.status.code(),
        Some(3),
        "{} {report}",
        text(&output.stderr)
    );
    let findings = report["findings"].as_array().expect("findings");
    assert_eq!(findings.len(), 2, "{findings:?}");
    assert_eq!(findings[0]["kind"], "expect_ball");
    assert_eq!(findings[0]["passed"], true, "{findings:?}");
    assert_eq!(findings[0]["observed"]["position"]["x"], 100.0);
    assert_eq!(findings[1]["kind"], "stuck_ball");
    assert_eq!(findings[1]["passed"], false, "{findings:?}");
    assert_eq!(findings[1]["observed"]["detected"], true);
    assert!(
        findings[1]["observed"]["stationary_ms"]
            .as_u64()
            .unwrap_or(0)
            >= 500
    );
    let notes = text(serde_json::to_string(&report["notes"])?.as_bytes());
    assert!(notes.contains("failed"), "{notes}");

    // Moving ball: stuck_ball passes and region matching still works.
    let moving_stream = write_stream(
        dir.path(),
        "moving.jsonl",
        &[
            sim_line(0, 0, "start", json!({})),
            sim_line(1, 0, "ready", json!({})),
            sim_line(
                2,
                0,
                "state",
                json!({"full": true, "balls": state_ball(1, 100.0, 200.0, 0.0)}),
            ),
            sim_line(
                3,
                1000,
                "state",
                json!({"full": true, "balls": state_ball(1, 600.0, 200.0, 0.0)}),
            ),
            sim_line(
                4,
                1000,
                "done",
                json!({"reason": "duration", "exitCode": 0}),
            ),
        ],
    )?;
    let moving_text = moving_stream.display().to_string();
    let verified_runtime = dir.path().join("moving.runtime.json");
    let verified_runtime_text = verified_runtime.display().to_string();
    let output = run_headless(
        dir.path(),
        &request_path,
        Some(&stub),
        &["--runtime-request", &verified_runtime_text],
        &[("STUB_STREAM_FILE", &moving_text)],
        true,
    )?;
    let report = parse_report(&output);
    assert_eq!(
        output.status.code(),
        Some(0),
        "{} {report}",
        text(&output.stderr)
    );
    let findings = report["findings"].as_array().expect("findings");
    assert_eq!(findings[0]["passed"], true);
    assert_eq!(findings[1]["passed"], true, "{findings:?}");
    assert_eq!(findings[1]["observed"]["detected"], false);

    let (validated_code, validated, validated_stderr) =
        validate_runtime_request_file(&verified_runtime)?;
    assert_eq!(validated_code, 0, "{validated_stderr}");
    assert_eq!(validated["verdict"], "simulation_verified", "{validated}");
    assert_eq!(validated["source"], "headless_sim", "{validated}");
    assert_eq!(validated["issues"], json!([]), "{validated}");
    assert_eq!(validated["runtime_tested"], false);
    assert_eq!(validated["injected_diagnostics"], false);
    assert_eq!(validated["simulation"]["engine_version"], Value::Null);
    assert_eq!(validated["simulation"]["engine_build"], Value::Null);
    // Drained and not_stuck checks use state ball counts / samples.
    let drained_stream = write_stream(
        dir.path(),
        "drained.jsonl",
        &[
            sim_line(0, 0, "start", json!({})),
            sim_line(1, 0, "ready", json!({})),
            sim_line(2, 10, "state", json!({"full": true, "balls": []})),
            sim_line(3, 10, "done", json!({"reason": "duration", "exitCode": 0})),
        ],
    )?;
    let drained_request = json!({
        "schema_version": 1,
        "table": "tables/Stub.vpx",
        "simulation": { "duration_ms": 100 },
        "steps": [
            { "id": "drained", "kind": "expect_ball", "drained": true },
            { "id": "outside", "kind": "expect_ball", "region": { "min_x": 1, "max_x": 2, "min_y": 1, "max_y": 2 } }
        ]
    });
    let drained_path = write_request(dir.path(), &drained_request)?;
    let drained_text = drained_stream.display().to_string();
    let output = run_headless(
        dir.path(),
        &drained_path,
        Some(&stub),
        &[],
        &[("STUB_STREAM_FILE", &drained_text)],
        true,
    )?;
    let report = parse_report(&output);
    assert_eq!(
        output.status.code(),
        Some(3),
        "{} {report}",
        text(&output.stderr)
    );
    assert_eq!(report["findings"][0]["passed"], true, "{report}");
    assert_eq!(report["findings"][1]["passed"], false, "{report}");
    Ok(())
}

#[test]
fn inherited_pipe_cannot_extend_engine_deadline() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    make_table(dir.path())?;
    let stub = stub_engine(dir.path())?;
    let path = write_request(
        dir.path(),
        &json!({
            "schema_version": 1, "table": "tables/Stub.vpx",
            "simulation": {"duration_ms": 1000}, "timeout_ms": 500, "steps": []
        }),
    )?;
    // Wait for CLI exit directly. On Windows the helper can inherit the
    // test harness's capture pipes in addition to the engine's stderr.
    let report_path = dir.path().join("report.json");
    let start = std::time::Instant::now();
    let status = Command::new(binary())
        .args(["--headless-sim", "--request"])
        .arg(path)
        .arg("--json")
        .arg(&report_path)
        .current_dir(dir.path())
        .env("VPX_TABLES_ROOT", dir.path())
        .env("VPX_PLAYER_EXE", stub)
        .env("VPX_ENABLE_HEADLESS_SIM", "1")
        .env("STUB_HOLD_PIPE", "1")
        .env_remove("STUB_SLEEP_SECONDS")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    assert!(start.elapsed().as_secs() < 4);
    assert_eq!(status.code(), Some(3));
    let report: serde_json::Value = serde_json::from_slice(&std::fs::read(report_path)?)?;
    assert_eq!(report["result"], "timeout", "{report}");
    assert_eq!(report["exit_code"], 0);
    Ok(())
}

#[test]
fn timeout_crash_invalid_protocol_and_no_clobber_are_bounded() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    make_table(dir.path())?;
    let stub = stub_engine(dir.path())?;

    // Wall-clock timeout kills the stub and writes a bounded timeout report.
    let timeout_request = json!({
        "schema_version": 1,
        "table": "tables/Stub.vpx",
        "simulation": { "duration_ms": 1000 },
        "timeout_ms": 300,
        "steps": []
    });
    let timeout_path = write_request(dir.path(), &timeout_request)?;
    let output = run_headless(
        dir.path(),
        &timeout_path,
        Some(&stub),
        &[],
        &[("STUB_SLEEP_SECONDS", "5")],
        true,
    )?;
    let report = parse_report(&output);
    assert_eq!(
        output.status.code(),
        Some(3),
        "{} {report}",
        text(&output.stderr)
    );
    assert_eq!(report["result"], "timeout");
    assert!(report["duration_ms"].as_u64().unwrap_or(u64::MAX) < 5000);
    let notes = text(serde_json::to_string(&report["notes"])?.as_bytes());
    assert!(notes.contains("timeout"), "{notes}");
    assert!(PathBuf::from(report["sim_jsonl"].as_str().unwrap()).is_file());

    // Crash: nonzero unexpected exit with no protocol stream.
    let crash_request = base_request(json!([]));
    let crash_path = write_request(dir.path(), &crash_request)?;
    let output = run_headless(
        dir.path(),
        &crash_path,
        Some(&stub),
        &[],
        &[("STUB_EXIT_CODE", "7")],
        true,
    )?;
    let report = parse_report(&output);
    assert_eq!(
        output.status.code(),
        Some(3),
        "{} {report}",
        text(&output.stderr)
    );
    assert_eq!(report["result"], "crash");
    assert_eq!(report["exit_code"], 7);

    // Invalid protocol version.
    let bad_stream = write_stream(
        dir.path(),
        "bad-protocol.jsonl",
        &[
            "VPXSIM {\"protocol\":\"vpxsim/2\",\"seq\":0,\"tMs\":0,\"event\":\"start\"}"
                .to_string(),
        ],
    )?;
    let bad_text = bad_stream.display().to_string();
    let output = run_headless(
        dir.path(),
        &crash_path,
        Some(&stub),
        &[],
        &[("STUB_STREAM_FILE", &bad_text)],
        true,
    )?;
    let report = parse_report(&output);
    assert_eq!(
        output.status.code(),
        Some(3),
        "{} {report}",
        text(&output.stderr)
    );
    assert_eq!(report["result"], "protocol_error");
    assert!(
        report["protocol_error"]
            .as_str()
            .unwrap_or_default()
            .contains("unsupported VPXSIM protocol"),
        "{report}"
    );
    let raw = std::fs::read_to_string(report["sim_jsonl"].as_str().unwrap())?;
    assert!(raw.contains("vpxsim/2"), "{raw}");

    // Malformed JSON line.
    let malformed_stream = write_stream(
        dir.path(),
        "malformed.jsonl",
        &["VPXSIM not-json".to_string()],
    )?;
    let malformed_text = malformed_stream.display().to_string();
    let output = run_headless(
        dir.path(),
        &crash_path,
        Some(&stub),
        &[],
        &[("STUB_STREAM_FILE", &malformed_text)],
        true,
    )?;
    let report = parse_report(&output);
    assert_eq!(output.status.code(), Some(3));
    assert_eq!(report["result"], "protocol_error");
    assert!(
        report["protocol_error"]
            .as_str()
            .unwrap_or_default()
            .contains("invalid VPXSIM JSON"),
        "{report}"
    );

    // Existing --json output is refused before launch and never clobbered.
    let report_path = dir.path().join("existing-report.json");
    std::fs::write(&report_path, b"keep existing report")?;
    let marker = dir.path().join("no-clobber.marker");
    let marker_text = marker.display().to_string();
    let report_text = report_path.display().to_string();
    let output = run_headless(
        dir.path(),
        &crash_path,
        Some(&stub),
        &["--json", &report_text],
        &[("STUB_MARKER", &marker_text)],
        true,
    )?;
    assert_eq!(output.status.code(), Some(4), "{}", text(&output.stderr));
    assert!(
        text(&output.stderr).contains("VPX_HEADLESS_SIM_OUTPUT_ERROR"),
        "{}",
        text(&output.stderr)
    );
    assert!(
        text(&output.stderr).contains("already exists"),
        "{}",
        text(&output.stderr)
    );
    assert_eq!(std::fs::read(&report_path)?, b"keep existing report");
    assert!(!marker.exists(), "stub must not launch for existing output");

    // Existing --runtime-request output is refused before launch as well.
    let runtime_path = dir.path().join("existing-runtime.json");
    std::fs::write(&runtime_path, b"keep runtime")?;
    let runtime_text = runtime_path.display().to_string();
    let output = run_headless(
        dir.path(),
        &crash_path,
        Some(&stub),
        &["--runtime-request", &runtime_text],
        &[("STUB_MARKER", &marker_text)],
        true,
    )?;
    assert_eq!(output.status.code(), Some(4), "{}", text(&output.stderr));
    assert_eq!(std::fs::read(&runtime_path)?, b"keep runtime");
    assert!(!marker.exists());

    // Missing --json parent / output write failure is an execution error.
    let out_root = dir.path().join("output-write-out");
    let out_root_text = out_root.display().to_string();
    let missing_parent = dir.path().join("no-such-dir").join("report.json");
    let missing_text = missing_parent.display().to_string();
    let output = run_headless(
        dir.path(),
        &crash_path,
        Some(&stub),
        &["--out-root", &out_root_text, "--json", &missing_text],
        &[("STUB_MARKER", &marker_text)],
        true,
    )?;
    assert_eq!(output.status.code(), Some(4), "{}", text(&output.stderr));
    assert!(
        text(&output.stderr).contains("VPX_HEADLESS_SIM_OUTPUT_ERROR"),
        "{}",
        text(&output.stderr)
    );
    Ok(())
}

#[test]
fn capture_controller_and_plugin_requests_fail_closed_before_launch() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    make_table(dir.path())?;
    let stub = stub_engine(dir.path())?;
    let marker = dir.path().join("fail-closed.marker");
    let marker_text = marker.display().to_string();

    let cases = vec![
        (
            json!([{ "id": "shot", "kind": "capture", "window": "playfield", "out": "shots" }]),
            json!({}),
            "capture step",
        ),
        (
            json!([{ "id": "sw", "kind": "switch_pulse", "n": 3, "ms": 50 }]),
            json!({}),
            "controller-dependent step kind",
        ),
        (
            json!([{ "id": "sw", "kind": "expect_switch", "n": 3 }]),
            json!({}),
            "controller-dependent step kind",
        ),
        (
            json!([{ "id": "coil", "kind": "expect_coil", "n": 2 }]),
            json!({}),
            "controller-dependent step kind",
        ),
        (
            json!([{ "id": "k", "kind": "key", "name": "LeftFlipper" }]),
            json!({}),
            "key_down/key_up",
        ),
        (
            json!([{ "id": "inject", "kind": "ball_inject", "x": 1, "y": 2, "capture": { "window": "playfield" } }]),
            json!({}),
            "attaches a capture",
        ),
        (
            json!([]),
            json!({ "simulation": { "plugins": ["PinMAME"] } }),
            "simulation.plugins must be empty",
        ),
        (
            json!([]),
            json!({ "simulation": { "physics_step_ms": 2 } }),
            "physics_step_ms must be 1",
        ),
    ];
    for (steps, extra, expected) in cases {
        let mut request = base_request(steps);
        if let (Some(target), Some(extra)) = (request.as_object_mut(), extra.as_object()) {
            for (key, value) in extra {
                target.insert(key.clone(), value.clone());
            }
        }
        let request_path = write_request(dir.path(), &request)?;
        let output = run_headless(
            dir.path(),
            &request_path,
            Some(&stub),
            &[],
            &[("STUB_MARKER", &marker_text)],
            true,
        )?;
        assert_eq!(
            output.status.code(),
            Some(2),
            "expected invalid input for {expected}: {}",
            text(&output.stderr)
        );
        let stderr = text(&output.stderr);
        assert!(
            stderr.contains("VPX_HEADLESS_SIM_INVALID_INPUT"),
            "{stderr}"
        );
        assert!(stderr.contains(expected), "expected '{expected}': {stderr}");
        assert!(!marker.exists(), "stub must not launch for {expected}");
    }
    Ok(())
}

#[test]
fn help_lists_options_without_opt_in_or_launch() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut command = Command::new(binary());
    command
        .args(["--headless-sim", "--help"])
        .env_remove("VPX_ENABLE_HEADLESS_SIM")
        .env_remove("VPX_PLAYER_EXE")
        .current_dir(dir.path());
    let output = command.output()?;
    assert_eq!(output.status.code(), Some(0));
    let stdout = text(&output.stdout);
    assert!(stdout.contains("--request <session.json>"), "{stdout}");
    assert!(stdout.contains("--runtime-request"), "{stdout}");
    assert!(stdout.contains("VPX_ENABLE_HEADLESS_SIM=1"), "{stdout}");
    assert!(stdout.contains("VPX_PLAYER_EXE"), "{stdout}");
    assert!(stdout.contains("capture"), "{stdout}");
    Ok(())
}

#[test]
fn cli_rejects_bad_options_and_request_json() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut command = Command::new(binary());
    command
        .args(["--headless-sim", "--unknown-option"])
        .env("VPX_ENABLE_HEADLESS_SIM", "1")
        .current_dir(dir.path());
    let output = command.output()?;
    assert_eq!(output.status.code(), Some(2));
    assert!(text(&output.stderr).contains("unknown option"));

    let bad_json = dir.path().join("bad.json");
    std::fs::write(&bad_json, b"{not json")?;
    let mut command = Command::new(binary());
    command
        .arg("--headless-sim")
        .arg("--request")
        .arg(&bad_json)
        .env("VPX_ENABLE_HEADLESS_SIM", "1")
        .env("VPX_PLAYER_EXE", stub_engine(dir.path())?)
        .current_dir(dir.path());
    let output = command.output()?;
    assert_eq!(output.status.code(), Some(2));
    assert!(text(&output.stderr).contains("invalid request JSON"));

    // --json and --runtime-request cannot be the same file.
    make_table(dir.path())?;
    let request_path = write_request(dir.path(), &base_request(json!([])))?;
    let same_path = dir.path().join("same.json");
    let same_text = same_path.display().to_string();
    let output = run_headless(
        dir.path(),
        &request_path,
        Some(&stub_engine(dir.path())?),
        &["--json", &same_text, "--runtime-request", &same_text],
        &[],
        true,
    )?;
    assert_eq!(output.status.code(), Some(2));
    assert!(text(&output.stderr).contains("must name different files"));
    Ok(())
}
