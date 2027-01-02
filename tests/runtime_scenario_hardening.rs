//! Runtime scenario hardening tests: structural handler probes and capture
//! state-control diagnostics. Stub players only; no real Visual Pinball host.
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_vpx-mcp")
}

fn digest(byte: &str) -> String {
    byte.repeat(64)
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn scripted_stub(dir: &Path, log: &Path, name: &str, lines: &str) -> anyhow::Result<PathBuf> {
    let path = dir.join(name);
    let content = lines.replace("{{LOG}}", &log.display().to_string());
    std::fs::write(
        &path,
        format!("@echo off\r\n{content}\r\nping -n 5 127.0.0.1 >nul\r\n"),
    )?;
    Ok(path)
}

fn real_table(dir: &Path, script: &str) -> anyhow::Result<PathBuf> {
    let tables = dir.join("tables");
    std::fs::create_dir_all(&tables)?;
    let path = tables.join("Stub.vpx");
    vpin::vpx::new_minimal_vpx(&path)?;
    let mut table = vpin::vpx::read(&path)?;
    table.set_script(script.to_string());
    vpin::vpx::write(&path, &table)?;
    Ok(path)
}

fn session_request(stub: &Path, log: &Path, steps: serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "schema_version": 1,
        "table": "tables/Stub.vpx",
        "candidate_sha256": digest("a"),
        "effective_script_sha256": digest("b"),
        "player": { "exe": stub.display().to_string(), "build": 7328 },
        "keys": { "start": 2, "insert_coin": 6 },
        "log": log.display().to_string(),
        "steps": steps,
        "stop": { "max_seconds": 30, "kill_on_exit": true }
    })
}

fn run_session(
    request: &serde_json::Value,
    dir: &Path,
) -> anyhow::Result<(i32, serde_json::Value, String, String)> {
    let appdata = dir.join("appdata");
    std::fs::create_dir_all(&appdata)?;
    let request_path = dir.join("session.json");
    std::fs::write(&request_path, serde_json::to_vec_pretty(request)?)?;
    let report_path = dir.join("session.report.json");
    let runtime_path = dir.join("session.runtime.json");
    for path in [&report_path, &runtime_path] {
        if path.exists() {
            std::fs::remove_file(path)?;
        }
    }
    let mut command = Command::new(binary());
    command
        .arg("--player-session")
        .arg("--request")
        .arg(&request_path)
        .arg("--json")
        .arg(&report_path)
        .arg("--runtime-request")
        .arg(&runtime_path)
        .arg("--out-root")
        .arg(dir)
        .env("VPX_TABLES_ROOT", dir)
        .env("APPDATA", &appdata)
        .env_remove("VPX_NVRAM_DIR")
        .env_remove("VPX_PLAYER_EXE")
        .env("VPX_ENABLE_PLAYER_SESSION", "1")
        .stdin(Stdio::null());
    let output = command.output()?;
    let code = output.status.code().unwrap_or(-1);
    let report = if matches!(code, 0 | 3) {
        serde_json::from_slice(&output.stdout)?
    } else {
        serde_json::Value::Null
    };
    Ok((code, report, text(&output.stdout), text(&output.stderr)))
}

fn find_sidecar(dir: &Path) -> anyhow::Result<PathBuf> {
    let base = dir.join("self-driver");
    for entry in std::fs::read_dir(&base)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            for child in std::fs::read_dir(entry.path())? {
                let child = child?;
                if child.path().extension().is_some_and(|ext| ext == "vbs") {
                    return Ok(child.path());
                }
            }
        }
    }
    anyhow::bail!(
        "no generated self-driver sidecar found under {}",
        base.display()
    )
}

#[test]
fn handler_probes_inject_logmsg_in_matching_subs_and_combine_with_generated_driver()
-> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("vpinball.log");
    let original = "Option Explicit\r\n  sub Init()\r\n    ' original\r\n  End Sub\r\nSub Launch(ball)\r\nEnd Sub\r\n";
    let table = real_table(dir.path(), original)?;
    let source_before = std::fs::read(&table)?;
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-probes.cmd",
        "echo heartbeat>>\"{{LOG}}\"",
    )?;
    let mut request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "boot", "kind": "wait_log", "pattern": "heartbeat", "timeout_ms": 15000 },
            { "id": "inject", "kind": "ball_inject", "x": 10.0, "y": 20.0 }
        ]),
    );
    request["handler_probes"] = serde_json::json!([
        { "sub": "init", "marker": "PROBE_INIT" },
        { "sub": "Launch", "marker": "PROBE_LAUNCH" }
    ]);
    let (code, report, _stdout, stderr) = run_session(&request, dir.path())?;
    assert_eq!(code, 0, "{stderr} {report}");
    assert_eq!(
        std::fs::read(&table)?,
        source_before,
        "source table must not change"
    );
    let sidecar = PathBuf::from(report["self_driver"]["sidecar"].as_str().expect("sidecar"));
    let sidecar_text = std::fs::read_to_string(&sidecar)?;
    assert!(
        sidecar_text.contains("  sub Init()\r\n  LogMsg \"PROBE_INIT\"\r\n"),
        "{sidecar_text}"
    );
    assert!(
        sidecar_text.contains("Sub Launch(ball)\r\n  LogMsg \"PROBE_LAUNCH\"\r\n"),
        "{sidecar_text}"
    );
    assert!(
        sidecar_text.contains("VpxMcpDeclarativeTimer"),
        "generated declarative driver must combine with probe injection: {sidecar_text}"
    );
    assert_eq!(
        report["handler_probes"]["injected"],
        serde_json::json!(["init", "Launch"])
    );
    assert_eq!(report["receipt"]["injected_diagnostics"], true);
    Ok(())
}

#[test]
fn missing_handler_probe_fails_validation_before_launching_the_stub_player() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("vpinball.log");
    let table = real_table(dir.path(), "Sub Init()\r\nEnd Sub\r\n")?;
    let _ = table;
    let launched = dir.path().join("launched.txt");
    let stub = dir.path().join("stub-should-not-run.cmd");
    std::fs::write(
        &stub,
        format!(
            "@echo off\r\necho launched>\"{}\"\r\necho heartbeat>\"{}\"\r\n",
            launched.display(),
            log.display()
        ),
    )?;
    let mut request = session_request(
        &stub,
        &log,
        serde_json::json!([{ "id": "boot", "kind": "wait_log", "pattern": "heartbeat", "timeout_ms": 1000 }]),
    );
    request["handler_probes"] = serde_json::json!([
        { "sub": "Init", "marker": "PROBE_INIT" },
        { "sub": "MissingHandler", "marker": "PROBE_MISSING" }
    ]);
    let (code, _report, _stdout, stderr) = run_session(&request, dir.path())?;
    assert_eq!(code, 2, "{stderr}");
    assert!(
        stderr.contains("VPX_PLAYER_SESSION_INVALID_INPUT"),
        "{stderr}"
    );
    assert!(stderr.contains("MissingHandler"), "{stderr}");
    assert!(stderr.contains("missing"), "{stderr}");
    assert!(!launched.exists(), "stub player must not launch: {stderr}");
    assert!(
        !log.exists(),
        "stub player must not write the log: {stderr}"
    );
    Ok(())
}

#[test]
fn capture_state_controls_emit_planned_forced_state_driver_markers() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("vpinball.log");
    let original = "Option Explicit\r\nSub Init()\r\nEnd Sub\r\n";
    let table = real_table(dir.path(), original)?;
    let source_before = std::fs::read(&table)?;
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-state-controls.cmd",
        "echo heartbeat>>\"{{LOG}}\"",
    )?;
    let request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "boot", "kind": "wait_log", "pattern": "heartbeat", "timeout_ms": 15000 },
            {
                "id": "shot",
                "kind": "capture",
                "window": "desktop",
                "out": "shots",
                "forced_lamps": { "1": true, "2": 0.5 },
                "forced_gi": [{ "index": 3, "value": "on" }],
                "forced_solenoids": [4, 5],
                "pov": { "x": 1.5, "lock": true }
            }
        ]),
    );
    let (code, report, _stdout, stderr) = run_session(&request, dir.path())?;
    assert_eq!(
        std::fs::read(&table)?,
        source_before,
        "source table must not change"
    );
    let sidecar_text = std::fs::read_to_string(find_sidecar(dir.path())?)?;
    assert!(
        sidecar_text.contains("injected_diagnostics"),
        "{sidecar_text}"
    );
    assert!(
        sidecar_text.contains(
            "LogMsg \"VPX_MCP_FORCED_STATE step=shot planned=true forced_lamps=1:true,2:0.5 forced_gi=3:on forced_solenoids=4,5 pov=lock=true,x=1.5\""
        ),
        "{sidecar_text}"
    );
    if code == 0 {
        let controls = report["state_controls"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        assert_eq!(controls.len(), 1, "{report}");
        assert_eq!(controls[0]["step_id"], "shot", "{controls:?}");
        assert_eq!(controls[0]["planned"], true, "{controls:?}");
        assert_eq!(report["receipt"]["injected_diagnostics"], true, "{report}");
        let step = report["steps"]
            .as_array()
            .and_then(|steps| steps.iter().find(|step| step["id"] == "shot"))
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        assert_eq!(step["capture_state"]["planned"], true, "{step}");
    } else {
        // A headless or locked host can refuse the screen copy; the generated
        // driver diagnostics must still be present before the capture fails.
        assert_eq!(code, 4, "{stderr}");
    }
    Ok(())
}
