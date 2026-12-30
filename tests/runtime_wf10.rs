//! WF-10 declarative bounded step/assertion DSL tests. Stub players only; no
//! display or real Visual Pinball host is required.
use std::io::Write;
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
        format!("@echo off\r\n{content}\r\nping -n 3 127.0.0.1 >nul\r\n"),
    )?;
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

fn ensure_table(dir: &Path) -> anyhow::Result<PathBuf> {
    let tables = dir.join("tables");
    std::fs::create_dir_all(&tables)?;
    let table = tables.join("Stub.vpx");
    if !table.is_file() {
        vpin::vpx::new_minimal_vpx(&table)?;
        let mut parsed = vpin::vpx::read(&table)?;
        parsed.set_script("Option Explicit\r\n".to_string());
        vpin::vpx::write(&table, &parsed)?;
    }
    Ok(table)
}

fn run_session(
    request: &serde_json::Value,
    dir: &Path,
    opt_in: bool,
) -> anyhow::Result<(i32, serde_json::Value, String)> {
    ensure_table(dir)?;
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
        .stdin(Stdio::null());
    if opt_in {
        command.env("VPX_ENABLE_PLAYER_SESSION", "1");
    } else {
        command.env_remove("VPX_ENABLE_PLAYER_SESSION");
    }
    let output = command.output()?;
    let code = output.status.code().unwrap_or(-1);
    let report = if matches!(code, 0 | 3) {
        serde_json::from_slice(&output.stdout)?
    } else {
        serde_json::Value::Null
    };
    Ok((code, report, text(&output.stderr)))
}

fn validate_runtime_request(dir: &Path) -> anyhow::Result<(i32, serde_json::Value, String)> {
    let runtime_request: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("session.runtime.json"))?)?;
    validate_runtime_json(&runtime_request)
}

fn validate_runtime_json(
    value: &serde_json::Value,
) -> anyhow::Result<(i32, serde_json::Value, String)> {
    let mut child = Command::new(binary())
        .arg("--runtime-receipt")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(&serde_json::to_vec(value)?)?;
    let output = child.wait_with_output()?;
    let code = output.status.code().unwrap_or(-1);
    let report = if code == 0 {
        serde_json::from_slice(&output.stdout)?
    } else {
        serde_json::Value::Null
    };
    Ok((code, report, text(&output.stderr)))
}

#[test]
fn declarative_steps_execute_without_editing_source_and_build_timeline_and_findings()
-> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("vpinball.log");
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-declarative.cmd",
        concat!(
            "echo VPX_MCP_STATE switch.9=true t_ms=10 >>\"{{LOG}}\"\r\n",
            "echo VPX_MCP_STATE switch.9=false t_ms=20 >>\"{{LOG}}\"\r\n",
            "echo VPX_MCP_STATE switch.9=true t_ms=30 >>\"{{LOG}}\"\r\n",
            "echo VPX_MCP_STATE coil.3=true t_ms=40 >>\"{{LOG}}\"\r\n",
            "echo VPX_MCP_STATE lamp.5=on t_ms=50 >>\"{{LOG}}\"\r\n",
            "echo VPX_MCP_STATE ball_count=1 ball_x=200 ball_y=300 ball_z=0 t_ms=60 >>\"{{LOG}}\"\r\n",
            "echo VPX_MCP_STATE ball_count=0 ball=drained t_ms=70 >>\"{{LOG}}\"\r\n",
            "echo declarative-done >>\"{{LOG}}\""
        ),
    )?;
    let table = ensure_table(dir.path())?;
    let source_before = std::fs::read(&table)?;
    let request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "inject", "kind": "ball_inject", "x": 100.0, "y": 200.0, "vx": 1.0, "vy": 2.0, "vz": 0.0 },
            { "id": "pulse", "kind": "switch_pulse", "n": 9, "ms": 50 },
            { "id": "wait", "kind": "wait", "ms": 10 },
            { "id": "sw", "kind": "expect_switch", "n": 9, "min_hits": 2, "timeout_ms": 2000 },
            { "id": "coil", "kind": "expect_coil", "n": 3, "timeout_ms": 2000 },
            { "id": "stuck", "kind": "stuck_ball", "ms": 100 }
        ]),
    );
    let (code, report, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 0, "{stderr} {report}");
    assert_eq!(report["result"], "completed");
    assert_eq!(
        std::fs::read(&table)?,
        source_before,
        "source table must not change"
    );

    let driver = &report["self_driver"];
    assert_eq!(driver["mode"], "generated", "{driver}");
    let working_copy = PathBuf::from(driver["working_copy"].as_str().unwrap());
    let working_table = vpin::vpx::read(&working_copy)?;
    assert!(
        working_table.gameitems.iter().any(|item| matches!(
            item,
            vpin::vpx::gameitem::GameItemEnum::Timer(timer)
                if timer.name == "VpxMcpDeclarativeTimer" && timer.timer.is_enabled
        )),
        "declarative timer missing from disposable working copy"
    );
    assert!(
        working_table.gameitems.iter().any(|item| matches!(
            item,
            vpin::vpx::gameitem::GameItemEnum::Kicker(kicker)
                if kicker.name == "VpxMcpBallKicker"
                    && !kicker.is_enabled
                    && kicker.kicker_type == vpin::vpx::gameitem::kicker::KickerType::Invisible
        )),
        "declarative kicker missing from disposable working copy"
    );
    let sidecar_path = PathBuf::from(driver["sidecar"].as_str().unwrap());
    let sidecar = std::fs::read_to_string(&sidecar_path)?;
    assert!(
        sidecar.contains("Sub VpxMcpDeclarativeTimer_Timer()"),
        "{sidecar}"
    );
    assert!(
        sidecar.contains("Controller.Switch(releasedSwitch) = False"),
        "{sidecar}"
    );
    assert!(sidecar.contains("VpxMcpProcessedLines"), "{sidecar}");
    assert!(sidecar.contains("VpxMcpBallInject"), "{sidecar}");
    assert!(sidecar.contains("VpxMcpSwitchPulse"), "{sidecar}");
    assert!(sidecar.contains("BALL_INJECT"), "{sidecar}");
    assert!(sidecar.contains("SWITCH_PULSE"), "{sidecar}");
    assert!(
        sidecar.contains("Set ball = VpxMcpBallKicker.CreateBall()"),
        "{sidecar}"
    );
    assert!(sidecar.contains("Controller.Switch"), "{sidecar}");
    assert!(sidecar.contains("Sub VpxMcpEmitState"), "{sidecar}");
    assert!(sidecar.contains("Set balls = GetBalls"), "{sidecar}");
    assert!(sidecar.contains("VPX_MCP_STATE ball_count="), "{sidecar}");
    assert!(sidecar.contains("ball_x="), "{sidecar}");
    assert!(sidecar.contains("ball_y="), "{sidecar}");
    assert!(sidecar.contains("ball=drained"), "{sidecar}");
    assert!(sidecar.contains("t_ms="), "{sidecar}");
    assert!(sidecar.contains("VpxMcpMaxStateWrites"), "{sidecar}");
    assert!(sidecar.contains("VpxMcpStateLog"), "{sidecar}");
    assert!(sidecar.contains("VpxMcpReleasedSwitch"), "{sidecar}");
    assert!(sidecar.contains("& \"=false\""), "{sidecar}");
    assert!(sidecar.contains("Function VpxMcpNum"), "{sidecar}");
    assert!(
        sidecar.contains("Replace(CStr(value), \",\", \".\")"),
        "{sidecar}"
    );
    let capacity_check = sidecar
        .find("If VpxMcpPulseCount < VpxMcpMaxPulses Then")
        .expect("pulse capacity check");
    let assert_switch = sidecar
        .find("Controller.Switch(n) = True")
        .expect("pulse assert");
    assert!(
        capacity_check < assert_switch,
        "pulse capacity must be checked before asserting the switch: {sidecar}"
    );
    assert!(
        sidecar.contains("Else\r\n    Controller.Switch(n) = False")
            || sidecar.contains("Else\n    Controller.Switch(n) = False"),
        "full pulse queue must release the switch: {sidecar}"
    );
    let control_path = sidecar_path.parent().unwrap().join("vpx_mcp_control.txt");
    let control = std::fs::read_to_string(&control_path)?;
    assert!(control.contains("BALL_INJECT|100|200|1|2|0"), "{control}");
    assert!(control.contains("SWITCH_PULSE|9|50"), "{control}");

    let findings = report["findings"].as_array().expect("findings");
    assert_eq!(findings.len(), 3, "{findings:?}");
    assert!(
        findings
            .iter()
            .all(|finding| finding["passed"] == serde_json::json!(true)),
        "{findings:?}"
    );
    let timeline = report["timeline"].as_array().expect("timeline");
    assert!(
        timeline
            .iter()
            .any(|event| event["kind"] == "switch" && event["name"] == "9"),
        "{timeline:?}"
    );
    assert!(
        timeline
            .iter()
            .any(|event| event["kind"] == "coil" && event["name"] == "3"),
        "{timeline:?}"
    );
    assert!(
        timeline
            .iter()
            .any(|event| event["kind"] == "lamp" && event["name"] == "5"),
        "{timeline:?}"
    );
    assert!(
        timeline
            .iter()
            .any(|event| event["kind"] == "ball" && event["x"] == serde_json::json!(200.0)),
        "{timeline:?}"
    );
    let events = report["receipt"]["events"].as_array().expect("events");
    assert!(
        events
            .iter()
            .any(|event| event["name"] == "ball_inject" && event["planned"] == true),
        "{events:?}"
    );
    assert!(
        events
            .iter()
            .any(|event| event["name"] == "switch.9" && event["planned"] == true),
        "{events:?}"
    );
    assert_eq!(report["receipt"]["findings"], report["findings"].clone());
    assert_eq!(report["receipt"]["timeline"], report["timeline"].clone());

    let (code, validated, stderr) = validate_runtime_request(dir.path())?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(validated["verdict"], "diagnostic_replay", "{validated}");
    assert_eq!(validated["findings"], report["findings"].clone());
    assert_eq!(validated["timeline"], report["timeline"].clone());
    Ok(())
}

#[test]
fn assertion_failures_are_recorded_as_findings_and_rejected_by_runtime_receipt()
-> anyhow::Result<()> {
    // expect_switch failure with too few hits.
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("vpinball.log");
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-hits.cmd",
        "echo VPX_MCP_STATE switch.8=true t_ms=10 >>\"{{LOG}}\"\r\necho ready >>\"{{LOG}}\"",
    )?;
    let request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "ready", "kind": "wait_log", "pattern": "ready", "timeout_ms": 5000 },
            { "id": "sw", "kind": "expect_switch", "n": 8, "min_hits": 2, "timeout_ms": 400 }
        ]),
    );
    let (code, report, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 3, "{stderr} {report}");
    let findings = report["findings"].as_array().expect("findings");
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0]["kind"], "expect_switch");
    assert_eq!(findings[0]["passed"], false, "{findings:?}");
    assert_eq!(findings[0]["observed"]["hits"], 1);
    let (code, validated, stderr) = validate_runtime_request(dir.path())?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(validated["verdict"], "rejected", "{validated}");
    let issues = validated["issues"].as_array().expect("issues");
    assert!(
        issues.iter().any(|issue| issue == "assertion_failed"),
        "{issues:?}"
    );

    // expect_coil failure.
    let log = dir.path().join("coil.log");
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-coil.cmd",
        "echo VPX_MCP_STATE coil.4=false t_ms=10 >>\"{{LOG}}\"\r\necho ready >>\"{{LOG}}\"",
    )?;
    let request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "ready", "kind": "wait_log", "pattern": "ready", "timeout_ms": 5000 },
            { "id": "coil", "kind": "expect_coil", "n": 4, "timeout_ms": 400 }
        ]),
    );
    let (code, report, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 3, "{stderr} {report}");
    assert_eq!(report["findings"][0]["kind"], "expect_coil");
    assert_eq!(report["findings"][0]["passed"], false);

    // expect_ball region and drained failures.
    let log = dir.path().join("ball.log");
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-ball.cmd",
        "echo VPX_MCP_STATE ball_count=1 ball_x=10 ball_y=10 t_ms=10 >>\"{{LOG}}\"\r\necho ready >>\"{{LOG}}\"",
    )?;
    let request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "ready", "kind": "wait_log", "pattern": "ready", "timeout_ms": 5000 },
            { "id": "outside", "kind": "expect_ball", "region": { "min_x": 100, "max_x": 200, "min_y": 100, "max_y": 200 }, "timeout_ms": 400 }
        ]),
    );
    let (code, report, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 3, "{stderr} {report}");
    assert_eq!(report["findings"][0]["kind"], "expect_ball");
    assert_eq!(report["findings"][0]["passed"], false);
    let log = dir.path().join("drained.log");
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-drained.cmd",
        "echo VPX_MCP_STATE ball_count=1 ball_x=150 ball_y=150 t_ms=10 >>\"{{LOG}}\"\r\necho ready >>\"{{LOG}}\"",
    )?;
    let request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "ready", "kind": "wait_log", "pattern": "ready", "timeout_ms": 5000 },
            { "id": "drained", "kind": "expect_ball", "drained": true, "timeout_ms": 400 }
        ]),
    );
    let (code, report, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 3, "{stderr} {report}");
    assert_eq!(report["findings"][0]["passed"], false);

    // stuck_ball failure when a ball is stationary past the threshold.
    let log = dir.path().join("stuck.log");
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-stuck.cmd",
        concat!(
            "echo VPX_MCP_STATE ball_count=1 t_ms=0 ball_x=100 ball_y=200 >>\"{{LOG}}\"\r\n",
            "echo VPX_MCP_STATE ball_count=1 t_ms=500 ball_x=100 ball_y=200 >>\"{{LOG}}\"\r\n",
            "echo ready >>\"{{LOG}}\""
        ),
    )?;
    let request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "ready", "kind": "wait_log", "pattern": "ready", "timeout_ms": 5000 },
            { "id": "stuck", "kind": "stuck_ball", "ms": 200 }
        ]),
    );
    let (code, report, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 3, "{stderr} {report}");
    assert_eq!(report["findings"][0]["kind"], "stuck_ball");
    assert_eq!(report["findings"][0]["passed"], false);
    assert_eq!(report["findings"][0]["observed"]["detected"], true);
    Ok(())
}

#[test]
fn key_down_and_key_up_validate_and_fail_closed_without_a_player_window() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("vpinball.log");
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-key.cmd",
        "echo VPX_MCP_STATE t_ms=1 >>\"{{LOG}}\"",
    )?;
    for kind in ["key_down", "key_up"] {
        let request = session_request(
            &stub,
            &log,
            serde_json::json!([
                { "id": "k", "kind": kind, "name": "start", "delivery": "postmessage" }
            ]),
        );
        let (code, _, stderr) = run_session(&request, dir.path(), true)?;
        assert_eq!(code, 4, "{kind}: {stderr}");
        assert!(
            stderr.contains("VPX_PLAYER_SESSION_EXECUTION_ERROR"),
            "{kind}: {stderr}"
        );
        assert!(stderr.contains("postmessage"), "{kind}: {stderr}");
    }
    Ok(())
}

#[test]
fn declarative_request_validation_rejects_bad_fields_before_launch() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("vpinball.log");
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-invalid.cmd",
        "echo should-not-run >>\"{{LOG}}\"",
    )?;
    let base_step = |kind: &str, extra: serde_json::Value| -> serde_json::Value {
        let mut object = serde_json::Map::new();
        object.insert("id".into(), serde_json::json!("s"));
        object.insert("kind".into(), serde_json::json!(kind));
        if let Some(extra) = extra.as_object() {
            for (key, value) in extra {
                object.insert(key.clone(), value.clone());
            }
        }
        serde_json::Value::Object(object)
    };
    let cases: Vec<(serde_json::Value, &str)> = vec![
        (
            base_step("ball_inject", serde_json::json!({ "y": 1 })),
            "ball_inject step 's' needs x",
        ),
        (
            base_step("ball_inject", serde_json::json!({ "x": 999999, "y": 1 })),
            "ball_inject step 's' x/y must be finite",
        ),
        (
            base_step(
                "ball_inject",
                serde_json::json!({ "x": 1, "y": 1, "vx": 1e9 }),
            ),
            "ball_inject step 's' vx must be finite",
        ),
        (
            base_step("switch_pulse", serde_json::json!({ "n": 1 })),
            "switch_pulse step 's' needs ms",
        ),
        (
            base_step("switch_pulse", serde_json::json!({ "n": 1, "ms": 0 })),
            "switch_pulse step 's' ms must be between",
        ),
        (
            base_step("switch_pulse", serde_json::json!({ "n": 2000, "ms": 10 })),
            "switch_pulse step 's' n must be between",
        ),
        (
            base_step("key_down", serde_json::json!({ "name": "nope" })),
            "names 'nope'",
        ),
        (
            base_step(
                "key_up",
                serde_json::json!({ "name": "start", "delivery": "raw" }),
            ),
            "delivery must be sendinput or postmessage",
        ),
        (
            base_step(
                "expect_switch",
                serde_json::json!({ "n": 1, "min_hits": 0 }),
            ),
            "expect_switch step 's' min_hits must be between",
        ),
        (
            base_step("expect_switch", serde_json::json!({ "min_hits": 1 })),
            "expect_switch step 's' needs n",
        ),
        (
            base_step("expect_coil", serde_json::json!({ "n": 1024 })),
            "expect_coil step 's' n must be between",
        ),
        (
            base_step("expect_ball", serde_json::json!({})),
            "expect_ball step 's' needs region, drained or not_stuck",
        ),
        (
            base_step(
                "expect_ball",
                serde_json::json!({
                    "region": { "min_x": 10, "max_x": 5, "min_y": 0, "max_y": 10 }
                }),
            ),
            "expect_ball step 's' region min bounds must not exceed max bounds",
        ),
        (
            base_step(
                "expect_ball",
                serde_json::json!({ "region": { "min_x": 0, "max_x": 1, "min_y": 0 } }),
            ),
            "missing field `max_y`",
        ),
        (
            base_step("stuck_ball", serde_json::json!({})),
            "stuck_ball step 's' needs ms",
        ),
        (
            base_step("stuck_ball", serde_json::json!({ "ms": 0 })),
            "stuck_ball step 's' ms must be between",
        ),
        (
            base_step(
                "wait",
                serde_json::json!({ "ms": 10, "capture": { "window": "bogus" } }),
            ),
            "capture.window names 'bogus'",
        ),
        (
            base_step(
                "ball_inject",
                serde_json::json!({
                    "x": 1, "y": 1,
                    "capture": { "window": "playfield", "out": "../escape" }
                }),
            ),
            "capture.out must be a plain relative folder name",
        ),
        (
            {
                let mut step = base_step("wait", serde_json::json!({ "ms": 10 }));
                step["id"] = serde_json::json!("../../escape");
                step
            },
            "single plain relative path segment",
        ),
        (
            base_step(
                "ball_inject",
                serde_json::json!({
                    "x": 1, "y": 1,
                    "capture": { "window": "playfield", "out": "/tmp" }
                }),
            ),
            "capture.out must be a plain relative folder name",
        ),
        (
            base_step(
                "ball_inject",
                serde_json::json!({
                    "x": 1, "y": 1,
                    "capture": { "window": "playfield", "out": "\\server\\share" }
                }),
            ),
            "capture.out must be a plain relative folder name",
        ),
        (
            base_step(
                "ball_inject",
                serde_json::json!({
                    "x": 1, "y": 1,
                    "capture": { "window": "playfield", "out": "a//b" }
                }),
            ),
            "capture.out must be a plain relative folder name",
        ),
    ];
    for (step, expected) in cases {
        let mut request = session_request(&stub, &log, serde_json::json!([step]));
        if expected.contains("key_down") {
            request["keys"] = serde_json::json!({});
        }
        let (code, _, stderr) = run_session(&request, dir.path(), true)?;
        assert_eq!(code, 2, "expected invalid input for {expected}: {stderr}");
        assert!(
            stderr.contains("VPX_PLAYER_SESSION_INVALID_INPUT"),
            "{stderr}"
        );
        assert!(stderr.contains(expected), "expected '{expected}': {stderr}");
        assert!(
            !log.exists(),
            "stub must not launch for invalid input: {stderr}"
        );
    }
    // key_down/key_up are rejected in background gameplay.
    for kind in ["key_down", "key_up"] {
        let mut request = session_request(
            &stub,
            &log,
            serde_json::json!([{ "id": "k", "kind": kind, "name": "start" }]),
        );
        request["background"] = serde_json::json!(true);
        let (code, _, stderr) = run_session(&request, dir.path(), true)?;
        assert_eq!(code, 2, "{stderr}");
        assert!(
            stderr.contains("background gameplay cannot run foreground key step"),
            "{stderr}"
        );
    }
    // Optional capture on a declarative step is accepted by validation; the
    // failure is an execution failure only when the capture itself fails.
    let request = session_request(
        &stub,
        &log,
        serde_json::json!([
            {
                "id": "w",
                "kind": "wait",
                "ms": 10,
                "capture": { "window": "playfield", "frames": 1 }
            }
        ]),
    );
    let (code, _, stderr) = run_session(&request, dir.path(), true)?;
    assert_ne!(code, 2, "optional capture must pass validation: {stderr}");
    assert!(
        !stderr.contains("VPX_PLAYER_SESSION_INVALID_INPUT"),
        "{stderr}"
    );
    Ok(())
}

#[test]
fn runtime_receipt_validates_timeline_and_finding_fields() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("vpinball.log");
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-receipt.cmd",
        "echo VPX_MCP_STATE switch.2=true coil.1=true lamp.3=on ball_count=1 ball_x=5 ball_y=6 t_ms=5 >>\"{{LOG}}\"\r\necho ready >>\"{{LOG}}\"",
    )?;
    let request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "sw", "kind": "expect_switch", "n": 2, "min_hits": 1, "timeout_ms": 1000 }
        ]),
    );
    let (code, _, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 0, "{stderr}");
    let runtime: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("session.runtime.json"))?)?;

    let run_bad = |mut value: serde_json::Value, expected: &str| -> anyhow::Result<()> {
        let dumped = serde_json::to_vec(&mut value)?;
        let mut child = Command::new(binary())
            .arg("--runtime-receipt")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        child.stdin.take().expect("stdin").write_all(&dumped)?;
        let output = child.wait_with_output()?;
        assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
        let stderr = text(&output.stderr);
        assert!(
            stderr.contains("VPX_RECEIPT_INVALID_INPUT") && stderr.contains(expected),
            "expected '{expected}': {stderr}"
        );
        Ok(())
    };

    let mut bad_timeline_kind = runtime.clone();
    bad_timeline_kind["receipt"]["timeline"][0]["kind"] = serde_json::json!("teleport");
    run_bad(bad_timeline_kind, "unsupported timeline event kind")?;

    let mut bad_timeline_state = runtime.clone();
    bad_timeline_state["receipt"]["timeline"][0]["state"] = serde_json::json!({"nested": 1});
    run_bad(bad_timeline_state, "timeline event state")?;

    let mut bad_finding_kind = runtime.clone();
    bad_finding_kind["receipt"]["findings"][0]["kind"] = serde_json::json!("guess");
    run_bad(bad_finding_kind, "unsupported assertion finding kind")?;

    let mut bad_finding_detail = runtime.clone();
    bad_finding_detail["receipt"]["findings"][0]["detail"] = serde_json::json!("");
    run_bad(bad_finding_detail, "assertion finding needs a detail")?;

    let mut bad_finding_step = runtime.clone();
    bad_finding_step["receipt"]["findings"][0]["step_id"] = serde_json::json!("x".repeat(200));
    run_bad(bad_finding_step, "assertion finding needs a step_id")?;

    let mut bad_finding_payload = runtime.clone();
    bad_finding_payload["receipt"]["findings"][0]["observed"] =
        serde_json::json!({ "pad": "x".repeat(2000) });
    run_bad(bad_finding_payload, "exceeds the 1024-byte limit")?;
    Ok(())
}

#[test]
fn assertions_continue_after_failure_and_record_failed_events() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("vpinball.log");
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-two-assertions.cmd",
        "echo VPX_MCP_STATE switch.1=true t_ms=10 >>\"{{LOG}}\"\r\necho ready >>\"{{LOG}}\"",
    )?;
    let request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "ready", "kind": "wait_log", "pattern": "ready", "timeout_ms": 5000 },
            { "id": "first", "kind": "expect_switch", "n": 1, "min_hits": 2, "timeout_ms": 200 },
            { "id": "second", "kind": "expect_switch", "n": 1, "min_hits": 1, "timeout_ms": 200 }
        ]),
    );
    let (code, report, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 3, "{stderr} {report}");
    let findings = report["findings"].as_array().expect("findings");
    assert_eq!(findings.len(), 2, "{findings:?}");
    assert_eq!(findings[0]["step_id"], "first");
    assert_eq!(findings[0]["passed"], false);
    assert_eq!(findings[1]["step_id"], "second");
    assert_eq!(findings[1]["passed"], true);
    let events = report["receipt"]["events"].as_array().expect("events");
    assert!(
        events
            .iter()
            .any(|event| event["kind"] == "observation" && event["name"] == "first"),
        "{events:?}"
    );
    assert!(
        events
            .iter()
            .any(|event| event["kind"] == "observation" && event["name"] == "second"),
        "{events:?}"
    );
    Ok(())
}

#[test]
fn drained_ball_cannot_pass_region_or_not_stuck() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("vpinball.log");
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-drained-ball.cmd",
        concat!(
            "echo VPX_MCP_STATE ball_count=1 t_ms=10 ball_x=150 ball_y=150 >>\"{{LOG}}\"\r\n",
            "echo VPX_MCP_STATE ball_count=0 ball=drained t_ms=20 >>\"{{LOG}}\"\r\n",
            "echo ready >>\"{{LOG}}\""
        ),
    )?;
    let request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "ready", "kind": "wait_log", "pattern": "ready", "timeout_ms": 5000 },
            { "id": "region", "kind": "expect_ball", "region": { "min_x": 100, "max_x": 200, "min_y": 100, "max_y": 200 }, "timeout_ms": 200 },
            { "id": "not_stuck", "kind": "expect_ball", "not_stuck": true, "timeout_ms": 200 }
        ]),
    );
    let (code, report, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 3, "{stderr} {report}");
    let findings = report["findings"].as_array().expect("findings");
    assert_eq!(findings.len(), 2, "{findings:?}");
    for finding in findings {
        assert_eq!(finding["passed"], false, "{finding:?}");
    }
    assert_eq!(
        report["findings"][0]["observed"]["position"],
        serde_json::Value::Null
    );
    Ok(())
}

#[test]
fn stuck_ball_requires_timestamped_evidence_and_clears_when_moving() -> anyhow::Result<()> {
    // No ball evidence fails instead of silently passing.
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("vpinball.log");
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-no-ball.cmd",
        "echo VPX_MCP_STATE switch.1=true t_ms=1 >>\"{{LOG}}\"\r\necho ready >>\"{{LOG}}\"",
    )?;
    let request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "ready", "kind": "wait_log", "pattern": "ready", "timeout_ms": 5000 },
            { "id": "stuck", "kind": "stuck_ball", "ms": 100 }
        ]),
    );
    let (code, report, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 3, "{stderr} {report}");
    assert_eq!(report["findings"][0]["passed"], false);
    assert_eq!(report["findings"][0]["observed"]["ball_evidence"], false);
    assert!(
        report["findings"][0]["detail"]
            .as_str()
            .unwrap_or_default()
            .contains("no timestamped ball position evidence"),
        "{}",
        report["findings"][0]
    );

    // Timestamp-less markers do not infer a stuck duration.
    let log = dir.path().join("timestamp-less.log");
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-timestamp-less.cmd",
        concat!(
            "echo VPX_MCP_STATE ball_count=1 ball_x=100 ball_y=200 >>\"{{LOG}}\"\r\n",
            "echo VPX_MCP_STATE ball_count=1 ball_x=100 ball_y=200 >>\"{{LOG}}\"\r\n",
            "echo ready >>\"{{LOG}}\""
        ),
    )?;
    let request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "ready", "kind": "wait_log", "pattern": "ready", "timeout_ms": 5000 },
            { "id": "stuck", "kind": "stuck_ball", "ms": 100 }
        ]),
    );
    let (code, report, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 3, "{stderr} {report}");
    assert_eq!(report["findings"][0]["observed"]["ball_evidence"], false);
    assert_eq!(
        report["observation_summary"]["stuck_ball"]["detected"],
        false
    );

    // Stuck then moving/draining is not sticky: the assertion passes.
    let log = dir.path().join("stuck-then-moving.log");
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-stuck-moving.cmd",
        concat!(
            "echo VPX_MCP_STATE ball_count=1 t_ms=0 ball_x=100 ball_y=200 >>\"{{LOG}}\"\r\n",
            "echo VPX_MCP_STATE ball_count=1 t_ms=500 ball_x=100 ball_y=200 >>\"{{LOG}}\"\r\n",
            "echo VPX_MCP_STATE ball_count=1 t_ms=600 ball_x=180 ball_y=260 >>\"{{LOG}}\"\r\n",
            "echo ready >>\"{{LOG}}\""
        ),
    )?;
    let request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "ready", "kind": "wait_log", "pattern": "ready", "timeout_ms": 5000 },
            { "id": "stuck", "kind": "stuck_ball", "ms": 200 }
        ]),
    );
    let (code, report, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 0, "{stderr} {report}");
    assert_eq!(report["findings"][0]["passed"], true);
    assert_eq!(
        report["observation_summary"]["stuck_ball"]["detected"],
        false
    );
    Ok(())
}

#[test]
fn generated_marker_contract_parses_into_summary_and_timeline() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("vpinball.log");
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-marker-contract.cmd",
        concat!(
            "echo VPX_MCP_STATE ball_count=1 t_ms=100 ball=in_play ball_x=12 ball_y=34 ball_z=0 switch.9=true >>\"{{LOG}}\"\r\n",
            "echo ready >>\"{{LOG}}\""
        ),
    )?;
    let request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "inject", "kind": "ball_inject", "x": 1.0, "y": 2.0 },
            { "id": "wait", "kind": "wait", "ms": 10 },
            { "id": "ready", "kind": "wait_log", "pattern": "ready", "timeout_ms": 5000 },
            { "id": "region", "kind": "expect_ball", "region": { "min_x": 0, "max_x": 20, "min_y": 20, "max_y": 40 }, "timeout_ms": 1000 },
        ]),
    );
    let (code, report, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 0, "{stderr} {report}");
    assert_eq!(report["observation_summary"]["ball_count"], 1);
    assert_eq!(report["observation_summary"]["ball"], "in_play");
    assert_eq!(report["observation_summary"]["switches"]["9"], true);
    assert_eq!(report["observation_summary"]["stuck_ball"]["samples"], 1);
    let timeline = report["timeline"].as_array().expect("timeline");
    assert!(timeline.iter().any(
        |event| event["x"] == serde_json::json!(12.0) && event["y"] == serde_json::json!(34.0)
    ));
    Ok(())
}

#[test]
fn background_short_step_deadline_excludes_launch_and_hide_setup() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("vpinball.log");
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-background-short.cmd",
        "echo ready >>\"{{LOG}}\"",
    )?;
    let mut request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "short", "kind": "wait_log", "pattern": "ready", "timeout_ms": 500 }
        ]),
    );
    request["background"] = serde_json::json!({ "mode": "offscreen" });
    let (code, report, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 0, "{stderr} {report}");
    let runtime: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("session.runtime.json"))?)?;
    let (code, validated, stderr) = validate_runtime_json(&runtime)?;
    assert_eq!(code, 0, "{stderr}");
    let issues = validated["issues"].as_array().expect("issues");
    assert!(
        !issues
            .iter()
            .any(|issue| issue == "observation_after_deadline"),
        "{validated}"
    );
    assert_eq!(validated["verdict"], "diagnostic_replay", "{validated}");
    Ok(())
}

#[test]
fn generated_driver_contract_handles_two_pulses_and_release_markers() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("vpinball.log");
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-two-pulses.cmd",
        concat!(
            "echo VPX_MCP_STATE switch.9=true t_ms=10 >>\"{{LOG}}\"\r\n",
            "echo VPX_MCP_STATE switch.9=false t_ms=60 >>\"{{LOG}}\"\r\n",
            "echo VPX_MCP_STATE switch.9=true t_ms=110 >>\"{{LOG}}\"\r\n",
            "echo VPX_MCP_STATE switch.9=false t_ms=160 >>\"{{LOG}}\"\r\n",
            "echo ready >>\"{{LOG}}\""
        ),
    )?;
    let request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "pulse1", "kind": "switch_pulse", "n": 9, "ms": 50 },
            { "id": "pulse2", "kind": "switch_pulse", "n": 9, "ms": 50 },
            { "id": "ready", "kind": "wait_log", "pattern": "ready", "timeout_ms": 5000 },
            { "id": "hits", "kind": "expect_switch", "n": 9, "min_hits": 2, "timeout_ms": 1000 }
        ]),
    );
    let (code, report, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 0, "{stderr} {report}");
    assert_eq!(report["findings"][0]["passed"], true);
    assert_eq!(report["findings"][0]["observed"]["hits"], 2);
    assert_eq!(report["observation_summary"]["switches"]["9"], false);
    let timeline = report["timeline"].as_array().expect("timeline");
    assert!(
        timeline
            .iter()
            .any(|event| event["name"] == "9" && event["state"] == serde_json::json!(true))
    );
    assert!(
        timeline
            .iter()
            .any(|event| event["name"] == "9" && event["state"] == serde_json::json!(false))
    );
    Ok(())
}

#[test]
fn marker_sequences_normalize_drained_in_play_and_bare_counts() -> anyhow::Result<()> {
    // Drained without ball_count must clear the count and block region/not_stuck.
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("drained-without-count.log");
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-drained-no-count.cmd",
        concat!(
            "echo VPX_MCP_STATE ball_count=1 t_ms=10 ball_x=150 ball_y=150 >>\"{{LOG}}\"\r\n",
            "echo VPX_MCP_STATE ball=drained t_ms=20 >>\"{{LOG}}\"\r\n",
            "echo ready >>\"{{LOG}}\""
        ),
    )?;
    let request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "ready", "kind": "wait_log", "pattern": "ready", "timeout_ms": 5000 },
            { "id": "drained", "kind": "expect_ball", "drained": true, "timeout_ms": 1000 },
            { "id": "present", "kind": "expect_ball", "drained": false, "timeout_ms": 200 },
            { "id": "region", "kind": "expect_ball", "region": { "min_x": 100, "max_x": 200, "min_y": 100, "max_y": 200 }, "timeout_ms": 200 },
            { "id": "not_stuck", "kind": "expect_ball", "not_stuck": true, "timeout_ms": 200 }
        ]),
    );
    let (code, report, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 3, "{stderr} {report}");
    let findings = report["findings"].as_array().expect("findings");
    assert_eq!(findings.len(), 4, "{findings:?}");
    assert_eq!(findings[0]["passed"], true, "{findings:?}");
    for finding in &findings[1..] {
        assert_eq!(finding["passed"], false, "{finding:?}");
    }

    // ball_count=0 followed by in_play + position captures the new position.
    let log = dir.path().join("reinplay.log");
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-reinplay.cmd",
        concat!(
            "echo VPX_MCP_STATE ball_count=0 t_ms=10 >>\"{{LOG}}\"\r\n",
            "echo VPX_MCP_STATE ball=in_play t_ms=20 ball_x=150 ball_y=150 >>\"{{LOG}}\"\r\n",
            "echo ready >>\"{{LOG}}\""
        ),
    )?;
    let request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "ready", "kind": "wait_log", "pattern": "ready", "timeout_ms": 5000 },
            { "id": "region", "kind": "expect_ball", "region": { "min_x": 100, "max_x": 200, "min_y": 100, "max_y": 200 }, "timeout_ms": 1000 },
            { "id": "present", "kind": "expect_ball", "drained": false, "timeout_ms": 1000 },
            { "id": "not_stuck", "kind": "expect_ball", "not_stuck": true, "timeout_ms": 1000 }
        ]),
    );
    let (code, report, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 0, "{stderr} {report}");
    assert_eq!(report["findings"].as_array().expect("findings").len(), 3);

    // Bare ball_count=1 has no timestamped position and cannot pass not_stuck.
    let log = dir.path().join("bare-count.log");
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-bare-count.cmd",
        "echo VPX_MCP_STATE ball_count=1 t_ms=10 >>\"{{LOG}}\"\r\necho ready >>\"{{LOG}}\"",
    )?;
    let request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "ready", "kind": "wait_log", "pattern": "ready", "timeout_ms": 5000 },
            { "id": "not_stuck", "kind": "expect_ball", "not_stuck": true, "timeout_ms": 200 }
        ]),
    );
    let (code, report, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 3, "{stderr} {report}");
    assert_eq!(report["findings"][0]["passed"], false);
    Ok(())
}

#[test]
fn capture_folder_symlink_or_junction_escape_is_rejected() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let outside = tempfile::tempdir()?;
    let log = dir.path().join("vpinball.log");
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-capture-escape.cmd",
        "echo ready >>\"{{LOG}}\"",
    )?;
    let escape = dir.path().join("escape");
    #[cfg(windows)]
    {
        let status = Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                &escape.display().to_string(),
                &outside.path().display().to_string(),
            ])
            .status()?;
        assert!(status.success(), "could not create test junction");
    }
    #[cfg(not(windows))]
    {
        std::os::unix::fs::symlink(outside.path(), &escape)?;
    }
    let request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "ready", "kind": "wait_log", "pattern": "ready", "timeout_ms": 5000 },
            {
                "id": "shot",
                "kind": "wait",
                "ms": 10,
                "capture": { "window": "desktop", "out": "escape", "frames": 1 }
            }
        ]),
    );
    let (code, _, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 4, "{stderr}");
    assert!(
        stderr.contains("real directory under the output root")
            || stderr.contains("escapes the session output root"),
        "{stderr}"
    );
    assert_eq!(
        std::fs::read_dir(outside.path())?.count(),
        0,
        "capture must not write outside out_root"
    );
    Ok(())
}

#[test]
fn self_driver_output_root_io_failure_is_an_execution_error() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("vpinball.log");
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-self-driver-io.cmd",
        "echo should-not-run >>\"{{LOG}}\"",
    )?;
    std::fs::write(dir.path().join("self-driver"), b"blocking file")?;
    let request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "inject", "kind": "ball_inject", "x": 1.0, "y": 2.0 }
        ]),
    );
    let (code, _, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 4, "{stderr}");
    assert!(
        stderr.contains("VPX_PLAYER_SESSION_EXECUTION_ERROR"),
        "{stderr}"
    );
    assert!(!log.exists(), "player must not launch: {stderr}");
    Ok(())
}

#[test]
fn capture_rejects_dangling_file_symlink_or_reparse_at_output_path() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let outside = tempfile::tempdir()?;
    let log = dir.path().join("vpinball.log");
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-capture-dangling.cmd",
        "echo ready >>\"{{LOG}}\"",
    )?;
    let folder = dir.path().join("shots");
    std::fs::create_dir_all(&folder)?;
    let output = folder.join("shot-00.png");
    #[cfg(windows)]
    {
        let status = Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                &output.display().to_string(),
                &outside.path().display().to_string(),
            ])
            .status()?;
        assert!(status.success(), "could not create test junction");
    }
    #[cfg(not(windows))]
    {
        std::os::unix::fs::symlink(outside.path().join("escaped.png"), &output)?;
    }
    let request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "ready", "kind": "wait_log", "pattern": "ready", "timeout_ms": 5000 },
            {
                "id": "shot",
                "kind": "capture",
                "window": "desktop",
                "out": "shots",
                "frames": 1
            }
        ]),
    );
    let (code, _, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 4, "{stderr}");
    assert!(
        stderr.contains("already exists or is a symlink/reparse point"),
        "{stderr}"
    );
    assert_eq!(
        std::fs::read_dir(outside.path())?.count(),
        0,
        "capture must not write through a symlink/reparse output path"
    );
    Ok(())
}

#[test]
fn stop_max_seconds_enforces_overall_session_cap() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("vpinball.log");
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-stop-cap.cmd",
        "ping -n 8 127.0.0.1 >nul",
    )?;
    let mut request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "long", "kind": "wait", "ms": 5000 }
        ]),
    );
    request["stop"]["max_seconds"] = serde_json::json!(1);
    let (code, report, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 3, "{stderr} {report}");
    assert_eq!(report["result"], "timeout", "{report}");
    let steps = report["steps"].as_array().expect("steps");
    assert_eq!(steps.len(), 1, "{steps:?}");
    assert_eq!(steps[0]["ok"], false, "{steps:?}");
    assert!(
        steps[0]["detail"]
            .as_str()
            .unwrap_or_default()
            .contains("stop.max_seconds reached"),
        "{steps:?}"
    );
    let duration = report["duration_ms"].as_u64().unwrap_or(u64::MAX);
    assert!(
        duration < 4000,
        "session exceeded bounded cap: {duration} ms"
    );
    Ok(())
}

#[test]
#[cfg(windows)]
fn hidden_background_startup_respects_overall_stop_max_seconds() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("vpinball.log");
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-hidden-delay.cmd",
        "ping -n 8 127.0.0.1 >nul",
    )?;
    let mut request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "never", "kind": "wait_log", "pattern": "never-observed", "timeout_ms": 5000 }
        ]),
    );
    request["stop"]["max_seconds"] = serde_json::json!(1);
    request["background"] = serde_json::json!({ "mode": "hidden" });
    let (code, report, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 3, "{stderr} {report}");
    assert_eq!(report["result"], "timeout", "{report}");
    let steps = report["steps"].as_array().expect("steps");
    assert_eq!(steps.len(), 1, "{steps:?}");
    assert!(
        steps[0]["detail"]
            .as_str()
            .unwrap_or_default()
            .contains("stop.max_seconds reached"),
        "{steps:?}"
    );
    let duration = report["duration_ms"].as_u64().unwrap_or(u64::MAX);
    assert!(
        (700..=2500).contains(&duration),
        "hidden startup exceeded bounded max_seconds cap: {duration} ms"
    );
    Ok(())
}

#[test]
#[cfg(windows)]
fn hidden_background_startup_timeout_with_empty_steps_leave_is_terminated() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("vpinball.log");
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-hidden-expire-leave.cmd",
        "ping -n 12 127.0.0.1 >nul",
    )?;
    let mut request = session_request(&stub, &log, serde_json::json!([]));
    request["stop"] = serde_json::json!({
        "max_seconds": 1,
        "mode": "leave"
    });
    request["background"] = serde_json::json!({ "mode": "hidden" });
    let (code, report, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 3, "{stderr} {report}");
    assert_eq!(report["result"], "timeout", "{report}");
    assert_eq!(report["stop"]["killed"], true, "{report}");
    assert_eq!(report["stop"]["path"], "killed", "{report}");
    assert_eq!(report["stop"]["exited_by_itself"], false, "{report}");
    let notes = report["notes"].as_array().cloned().unwrap_or_default();
    assert!(
        notes.iter().any(|note| note
            .as_str()
            .unwrap_or_default()
            .contains("background startup reached stop.max_seconds")),
        "{notes:?}"
    );
    let pid = report["player"]["pid"].as_u64().expect("player pid");
    let output = Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .output()?;
    let listing = text(&output.stdout);
    assert!(
        !listing.contains(&format!("\"{pid}\"")),
        "timed-out hidden startup child {pid} is still running: {listing}"
    );
    let duration = report["duration_ms"].as_u64().unwrap_or(u64::MAX);
    assert!(
        (700..=2500).contains(&duration),
        "hidden startup timeout exceeded cap: {duration} ms"
    );
    Ok(())
}
