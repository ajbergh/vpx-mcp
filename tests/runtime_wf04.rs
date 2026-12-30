//! WF-04/WF-08 coverage: deterministic NVRAM fixtures, bounded observation
//! summaries/stuck-ball detection and background gameplay request/launch
//! validation with a stub player. No real Visual Pinball host is required.
use sha2::{Digest, Sha256};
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

fn sha256_of_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn scripted_stub(dir: &Path, log: &Path, name: &str, body: &str) -> anyhow::Result<PathBuf> {
    let path = dir.join(name);
    let content = body.replace("{{LOG}}", &log.display().to_string());
    std::fs::write(
        &path,
        format!("@echo off\r\n{content}\r\nping -n 15 127.0.0.1 >nul\r\n"),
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

fn run_session(
    request: &serde_json::Value,
    dir: &Path,
    opt_in: bool,
) -> anyhow::Result<(i32, serde_json::Value, String)> {
    let tables = dir.join("tables");
    std::fs::create_dir_all(&tables)?;
    let table = tables.join("Stub.vpx");
    if !table.is_file() {
        vpin::vpx::new_minimal_vpx(&table)?;
        let mut parsed = vpin::vpx::read(&table)?;
        parsed.set_script("Option Explicit\r\n".to_string());
        vpin::vpx::write(&table, &parsed)?;
    }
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
    let report = if code == 0 || code == 3 {
        serde_json::from_slice(&output.stdout)?
    } else {
        serde_json::Value::Null
    };
    Ok((code, report, text(&output.stderr)))
}

fn validate_runtime_request(dir: &Path) -> anyhow::Result<(i32, serde_json::Value, String)> {
    let runtime_request: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("session.runtime.json"))?)?;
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
        .write_all(&serde_json::to_vec(&runtime_request)?)?;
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
fn nvram_fixture_restores_seeds_and_reports_unavailable_state() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("vpinball.log");
    let fixture_dir = dir.path().join("fixtures");
    std::fs::create_dir_all(&fixture_dir)?;
    let snapshot = fixture_dir.join("start-3-credits.nv");
    let snapshot_bytes = b"deterministic-fixture-nvram";
    std::fs::write(&snapshot, snapshot_bytes)?;
    let snapshot_sha = sha256_of_bytes(snapshot_bytes);
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-fixture.cmd",
        "echo GameName acdr_087h>>\"{{LOG}}\"",
    )?;

    // Restore applies the snapshot to the target before launch.
    let target = dir.path().join("stub_rom.nv");
    std::fs::write(&target, b"old-target")?;
    let mut request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "boot", "kind": "wait_log", "pattern": "acdr_087h", "timeout_ms": 15000 }
        ]),
    );
    request["nvram"] = serde_json::json!(target.display().to_string());
    request["nvram_fixture"] = serde_json::json!({
        "name": "start-3-credits",
        "path": "fixtures/start-3-credits.nv",
        "mode": "restore"
    });
    let (code, report, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 0, "{stderr} {report}");
    let fixture = &report["nvram_fixture"];
    assert_eq!(fixture["name"], "start-3-credits", "{fixture}");
    assert_eq!(fixture["mode"], "restore", "{fixture}");
    assert_eq!(fixture["state"], "applied", "{fixture}");
    assert_eq!(fixture["snapshot_sha256"], snapshot_sha, "{fixture}");
    assert_eq!(
        fixture["snapshot_bytes"],
        snapshot_bytes.len() as u64,
        "{fixture}"
    );
    assert_eq!(fixture["target"], target.display().to_string(), "{fixture}");
    assert_eq!(fixture["credit_state"], "unknown", "{fixture}");
    assert_eq!(fixture["start_state"], "unknown", "{fixture}");
    assert_eq!(
        report["nvram"]["before"]["sha256"], snapshot_sha,
        "{report}"
    );
    assert_eq!(report["receipt"]["nvram_fixture"], *fixture);
    let notes = report["notes"].as_array().cloned().unwrap_or_default();
    assert!(
        notes.iter().any(|note| note
            .as_str()
            .unwrap_or_default()
            .contains("nvram_fixture restore applied")),
        "{notes:?}"
    );
    let (code, validated, stderr) = validate_runtime_request(dir.path())?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(validated["verdict"], "replay_verified", "{validated}");
    assert_eq!(validated["nvram_fixture"], *fixture);

    // Seed leaves an existing target untouched and reports skipped.
    let seed_target = dir.path().join("seed_rom.nv");
    std::fs::write(&seed_target, b"existing-nvram")?;
    let mut seed = request.clone();
    seed["nvram"] = serde_json::json!(seed_target.display().to_string());
    seed["nvram_fixture"] = serde_json::json!({
        "name": "start-3-credits",
        "path": snapshot.display().to_string(),
        "mode": "seed"
    });
    let (code, report, stderr) = run_session(&seed, dir.path(), true)?;
    assert_eq!(code, 0, "{stderr} {report}");
    assert_eq!(report["nvram_fixture"]["state"], "skipped", "{report}");
    assert_eq!(
        std::fs::read(&seed_target)?,
        b"existing-nvram",
        "seed must not overwrite an existing target"
    );

    // Without a resolved NVRAM target the fixture explicitly reports credit and
    // start state as unavailable instead of silently ignoring the request.
    let mut unavailable = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "boot", "kind": "wait_log", "pattern": "acdr_087h", "timeout_ms": 15000 }
        ]),
    );
    unavailable["nvram_fixture"] = serde_json::json!({
        "name": "start-3-credits",
        "path": snapshot.display().to_string()
    });
    let (code, report, stderr) = run_session(&unavailable, dir.path(), true)?;
    assert_eq!(code, 0, "{stderr} {report}");
    assert_eq!(report["nvram_fixture"]["state"], "unavailable", "{report}");
    assert_eq!(report["nvram_fixture"]["credit_state"], "unavailable");
    assert_eq!(report["nvram_fixture"]["start_state"], "unavailable");
    let notes = report["notes"].as_array().cloned().unwrap_or_default();
    assert!(
        notes.iter().any(|note| note
            .as_str()
            .unwrap_or_default()
            .contains("nvram_fixture unavailable")),
        "{notes:?}"
    );
    Ok(())
}

#[test]
fn nvram_fixture_validation_is_path_safe_and_bounded() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("vpinball.log");
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-fixture-validation.cmd",
        "echo GameName acdr_087h>>\"{{LOG}}\"",
    )?;
    let allowed = dir.path().join("allowed");
    std::fs::create_dir_all(&allowed)?;
    let outside = dir.path().join("outside.nv");
    std::fs::write(&outside, b"outside")?;
    let cases: Vec<(serde_json::Value, &str)> = vec![
        (
            serde_json::json!({ "path": "../escape.nv" }),
            "nvram_fixture.path must be a safe path",
        ),
        (
            serde_json::json!({ "path": "missing.nv" }),
            "nvram_fixture snapshot",
        ),
        (
            serde_json::json!({
                "root": allowed.display().to_string(),
                "path": outside.display().to_string()
            }),
            "escapes the allowed root",
        ),
        (
            serde_json::json!({ "path": "fixtures/x.nv", "mode": "teleport" }),
            "nvram_fixture.mode must be restore or seed",
        ),
        (
            serde_json::json!({ "path": "fixtures/x.nv", "name": "../bad" }),
            "nvram_fixture.name must be",
        ),
        (
            serde_json::json!({}),
            "nvram_fixture needs a snapshot path or name",
        ),
    ];
    for (fixture, expected) in cases {
        let mut request = session_request(
            &stub,
            &log,
            serde_json::json!([{ "id": "boot", "kind": "wait_log", "pattern": "x" }]),
        );
        request["nvram_fixture"] = fixture;
        let (code, _, stderr) = run_session(&request, dir.path(), true)?;
        assert_eq!(code, 2, "expected invalid input for {expected}: {stderr}");
        assert!(
            stderr.contains("VPX_PLAYER_SESSION_INVALID_INPUT"),
            "{stderr}"
        );
        assert!(stderr.contains(expected), "expected '{expected}': {stderr}");
    }

    let mut bad_threshold = session_request(
        &stub,
        &log,
        serde_json::json!([{ "id": "boot", "kind": "wait_log", "pattern": "x" }]),
    );
    bad_threshold["observation"] = serde_json::json!({ "stuck_ball_threshold_ms": 0 });
    let (code, _, stderr) = run_session(&bad_threshold, dir.path(), true)?;
    assert_eq!(code, 2, "{stderr}");
    assert!(
        stderr.contains("observation.stuck_ball_threshold_ms"),
        "{stderr}"
    );
    Ok(())
}

#[test]
fn observation_summary_covers_switch_coil_lamp_ball_trough_errors_and_stuck_ball()
-> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("vpinball.log");
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-observations.cmd",
        "echo VPX_MCP_STATE switch=9 switch.12=true coil=3 coil.flipper=7 lamp=L1 lamp.5=on ball=in_play trough=3 ball_count=1 t_ms=0 ball_x=100 ball_y=200 credits=4 start=ready>>\"{{LOG}}\"\r\necho VPMU: This table has no timer named PulseTimer>>\"{{LOG}}\"\r\necho VPX_MCP_STATE ball_count=1 t_ms=1200 ball_x=100 ball_y=200>>\"{{LOG}}\"\r\necho VPX_MCP_STATE ball_count=1 t_ms=1500 ball_x=100 ball_y=200>>\"{{LOG}}\"\r\necho observation-done>>\"{{LOG}}\"",
    )?;
    let mut request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "obs", "kind": "wait_log", "pattern": "observation-done", "timeout_ms": 15000 }
        ]),
    );
    request["observation"] = serde_json::json!({
        "stuck_ball_threshold_ms": 1000,
        "movement_epsilon": 0.5
    });
    let (code, report, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 0, "{stderr} {report}");
    let summary = &report["observation_summary"];
    assert_eq!(summary["observation_count"], 3, "{summary}");
    assert_eq!(summary["runtime_error_count"], 1, "{summary}");
    assert_eq!(summary["switches"]["switch"], 9, "{summary}");
    assert_eq!(summary["switches"]["12"], true, "{summary}");
    assert_eq!(summary["coils"]["coil"], 3, "{summary}");
    assert_eq!(summary["coils"]["flipper"], 7, "{summary}");
    assert_eq!(summary["lamps"]["lamp"], "L1", "{summary}");
    assert_eq!(summary["lamps"]["5"], "on", "{summary}");
    assert_eq!(summary["ball"], "in_play", "{summary}");
    assert_eq!(summary["trough"], 3, "{summary}");
    assert_eq!(summary["ball_count"], 1, "{summary}");
    assert_eq!(summary["credits"], 4, "{summary}");
    assert_eq!(summary["start"], "ready", "{summary}");
    assert_eq!(summary["stuck_ball"]["detected"], true, "{summary}");
    assert_eq!(summary["stuck_ball"]["threshold_ms"], 1000, "{summary}");
    assert_eq!(summary["stuck_ball"]["samples"], 3, "{summary}");
    assert!(
        summary["stuck_ball"]["stationary_ms"].as_u64().unwrap_or(0) >= 1000,
        "{summary}"
    );
    assert_eq!(report["receipt"]["observation_summary"], *summary);
    let notes = report["notes"].as_array().cloned().unwrap_or_default();
    assert!(
        notes.iter().any(|note| note
            .as_str()
            .unwrap_or_default()
            .contains("stuck ball detected")),
        "{notes:?}"
    );
    let (code, validated, stderr) = validate_runtime_request(dir.path())?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(validated["observation_summary"], *summary);

    // Moving ball positions do not trigger stuck-ball detection.
    let log_moving = dir.path().join("vpinball-moving.log");
    let moving_stub = scripted_stub(
        dir.path(),
        &log_moving,
        "stub-moving.cmd",
        "echo VPX_MCP_STATE ball_count=1 t_ms=0 ball_x=100 ball_y=200>>\"{{LOG}}\"\r\necho VPX_MCP_STATE ball_count=1 t_ms=1500 ball_x=140 ball_y=260>>\"{{LOG}}\"\r\necho moving-done>>\"{{LOG}}\"",
    )?;
    let mut moving = session_request(
        &moving_stub,
        &log_moving,
        serde_json::json!([
            { "id": "obs", "kind": "wait_log", "pattern": "moving-done", "timeout_ms": 15000 }
        ]),
    );
    moving["observation"] = serde_json::json!({ "stuck_ball_threshold_ms": 1000 });
    let (code, report, stderr) = run_session(&moving, dir.path(), true)?;
    assert_eq!(code, 0, "{stderr} {report}");
    assert_eq!(
        report["observation_summary"]["stuck_ball"]["detected"], false,
        "{report}"
    );
    assert_eq!(
        report["observation_summary"]["stuck_ball"]["ball_count"], 1,
        "{report}"
    );
    Ok(())
}

#[test]
fn background_request_validation_fails_closed_with_actionable_diagnostics() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("vpinball.log");
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-background-invalid.cmd",
        "echo should-not-run>>\"{{LOG}}\"",
    )?;
    let base_steps = || serde_json::json!([{ "id": "boot", "kind": "wait_log", "pattern": "x" }]);
    let cases: Vec<(serde_json::Value, serde_json::Value, &str)> = vec![
        (
            serde_json::json!({
                "background": true,
                "steps": [{ "id": "k", "kind": "key", "name": "start" }]
            }),
            serde_json::json!({}),
            "background gameplay cannot run foreground key step",
        ),
        (
            serde_json::json!({ "background": true, "key_delivery": "postmessage" }),
            serde_json::json!({}),
            "key_delivery conflicts with background gameplay",
        ),
        (
            serde_json::json!({
                "background": { "require_self_driver": true }
            }),
            serde_json::json!({}),
            "background.require_self_driver requires self_driver",
        ),
        (
            serde_json::json!({ "background": { "mode": "visible" } }),
            serde_json::json!({}),
            "background.mode must be hidden or offscreen",
        ),
        (
            serde_json::json!({ "background": { "mode": "hidden", "window_hidden": false } }),
            serde_json::json!({}),
            "background mode 'hidden' conflicts",
        ),
        (
            serde_json::json!({ "background": { "frames": 0 } }),
            serde_json::json!({}),
            "background.frames must be between 1",
        ),
        (
            serde_json::json!({ "background": { "window": "cabinet" } }),
            serde_json::json!({}),
            "background.window must be",
        ),
    ];
    for (extra, _, expected) in cases {
        let mut request = session_request(&stub, &log, base_steps());
        if let (Some(target), Some(extra)) = (request.as_object_mut(), extra.as_object()) {
            for (key, value) in extra {
                target.insert(key.clone(), value.clone());
            }
        }
        let (code, _, stderr) = run_session(&request, dir.path(), true)?;
        assert_eq!(code, 2, "expected invalid input for {expected}: {stderr}");
        assert!(
            stderr.contains("VPX_PLAYER_SESSION_INVALID_INPUT"),
            "{stderr}"
        );
        assert!(stderr.contains(expected), "expected '{expected}': {stderr}");
        assert!(!log.exists(), "the stub player must not have run: {stderr}");
    }
    Ok(())
}

#[test]
fn background_launch_constructs_isolated_command_and_stub_lifecycle() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("vpinball.log");
    let probe = dir.path().join("probe.txt");
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-background.cmd",
        &format!(
            "echo ARGS %*>>\"{}\"\r\nif defined SDL_VIDEODRIVER echo SDL_VIDEODRIVER=%SDL_VIDEODRIVER%>>\"{}\"\r\nif defined SDL_RENDER_DRIVER echo SDL_RENDER_DRIVER=%SDL_RENDER_DRIVER%>>\"{}\"\r\necho VPX_MCP_STATE ball_count=1 trough=2 switch=4 t_ms=0 ball_x=10 ball_y=20>>\"{{{{LOG}}}}\"\r\necho VPMU: This table has no timer named PulseTimer>>\"{{{{LOG}}}}\"\r\necho background-done>>\"{{{{LOG}}}}\"",
            probe.display(),
            probe.display(),
            probe.display()
        ),
    )?;
    let mut request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "boot", "kind": "wait_log", "pattern": "background-done", "timeout_ms": 15000 }
        ]),
    );
    request["background"] = serde_json::json!({
        "mode": "offscreen",
        "isolate_preferences": true,
        "window": "playfield"
    });
    let (code, report, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 0, "{stderr} {report}");
    let background = &report["background"];
    assert_eq!(background["mode"], "offscreen", "{background}");
    assert_eq!(background["isolated_preferences"], true, "{background}");
    assert_eq!(background["sdl_offscreen"], true, "{background}");
    assert_eq!(
        background["foreground_key_injection"], false,
        "{background}"
    );
    assert_eq!(background["compatibility"], "unverified", "{background}");
    assert_eq!(background["env"]["SDL_VIDEODRIVER"], "offscreen");
    assert_eq!(background["env"]["SDL_RENDER_DRIVER"], "software");
    let pref_dir = PathBuf::from(
        background["preference_dir"]
            .as_str()
            .expect("preference dir"),
    );
    let ini = PathBuf::from(background["ini"].as_str().expect("ini"));
    assert!(pref_dir.is_dir(), "{}", pref_dir.display());
    assert!(ini.is_file(), "{}", ini.display());
    assert!(
        pref_dir
            .canonicalize()?
            .starts_with(dir.path().canonicalize()?),
        "{}",
        pref_dir.display()
    );
    assert!(
        ini.canonicalize()?.starts_with(dir.path().canonicalize()?),
        "{}",
        ini.display()
    );
    let command_line = report["command_line"].as_str().unwrap_or_default();
    assert!(command_line.contains("-Play"), "{command_line}");
    assert!(command_line.contains("-PrefPath"), "{command_line}");
    assert!(command_line.contains("-Ini"), "{command_line}");
    let probe_text = std::fs::read_to_string(&probe)?;
    assert!(probe_text.contains("-Play"), "{probe_text}");
    assert!(probe_text.contains("-PrefPath"), "{probe_text}");
    assert!(probe_text.contains("-Ini"), "{probe_text}");
    assert!(
        probe_text.contains("SDL_VIDEODRIVER=offscreen"),
        "{probe_text}"
    );
    assert_eq!(report["self_driver"]["mode"], "generated", "{report}");
    assert_eq!(report["receipt"]["background"], *background);
    assert_eq!(report["receipt"]["self_driver"], report["self_driver"]);
    assert!(
        report["runtime_errors"]
            .as_array()
            .is_some_and(|errors| !errors.is_empty()),
        "{report}"
    );
    assert!(
        report["observation_summary"]["switches"]["switch"]
            .as_i64()
            .is_some(),
        "{report}"
    );
    let notes = report["notes"].as_array().cloned().unwrap_or_default();
    assert!(
        notes.iter().any(|note| note
            .as_str()
            .unwrap_or_default()
            .contains("background gameplay mode=offscreen")),
        "{notes:?}"
    );
    let (code, validated, stderr) = validate_runtime_request(dir.path())?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(validated["verdict"], "diagnostic_replay", "{validated}");
    assert_eq!(validated["background"], *background);
    assert_eq!(validated["self_driver"]["mode"], "generated");

    // Help text documents background play and the separate-desktop fallback.
    let help = Command::new(binary())
        .args(["--player-session", "--help"])
        .output()?;
    assert_eq!(help.status.code(), Some(0), "{}", text(&help.stderr));
    let help_text = text(&help.stdout);
    assert!(help_text.contains("Background gameplay"), "{help_text}");
    assert!(
        help_text.contains("separate desktop/session"),
        "{help_text}"
    );
    Ok(())
}

#[test]
fn runtime_receipt_validates_new_fixture_observation_and_background_fields() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("vpinball.log");
    let snapshot = dir.path().join("fixture.nv");
    std::fs::write(&snapshot, b"fixture-bytes")?;
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-receipt-fields.cmd",
        "echo VPX_MCP_STATE ball_count=1 trough=2 t_ms=0 ball_x=1 ball_y=2 >>\"{{LOG}}\"\r\necho ready>>\"{{LOG}}\"",
    )?;
    let target = dir.path().join("receipt.nv");
    let mut request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "boot", "kind": "wait_log", "pattern": "ready", "timeout_ms": 15000 }
        ]),
    );
    request["nvram"] = serde_json::json!(target.display().to_string());
    request["nvram_fixture"] = serde_json::json!({ "path": snapshot.display().to_string() });
    request["background"] = serde_json::json!({ "mode": "offscreen" });
    let (code, report, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 0, "{stderr} {report}");
    let runtime: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("session.runtime.json"))?)?;

    let run_bad = |mut value: serde_json::Value, expected: &str| -> anyhow::Result<()> {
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
            .write_all(&serde_json::to_vec(&mut value)?)?;
        let output = child.wait_with_output()?;
        assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
        let stderr = text(&output.stderr);
        assert!(
            stderr.contains("VPX_RECEIPT_INVALID_INPUT") && stderr.contains(expected),
            "expected '{expected}': {stderr}"
        );
        Ok(())
    };

    let mut bad_fixture = runtime.clone();
    bad_fixture["receipt"]["nvram_fixture"]["snapshot_sha256"] = serde_json::json!("bad");
    run_bad(bad_fixture, "nvram_fixture.snapshot_sha256")?;

    let mut bad_credit = runtime.clone();
    bad_credit["receipt"]["nvram_fixture"]["credit_state"] = serde_json::json!("guessed");
    run_bad(bad_credit, "nvram_fixture.credit_state")?;

    let mut bad_summary = runtime.clone();
    assert!(
        bad_summary["receipt"]["observation_summary"]["stuck_ball"]["detected"].is_boolean(),
        "{bad_summary}"
    );
    bad_summary["receipt"]["observation_summary"]["stuck_ball"]["threshold_ms"] =
        serde_json::json!(0);
    run_bad(bad_summary, "observation_summary")?;

    let mut bad_background = runtime.clone();
    bad_background["receipt"]["background"]["foreground_key_injection"] = serde_json::json!(true);
    run_bad(bad_background, "foreground_key_injection")?;

    let mut bad_env = runtime.clone();
    bad_env["receipt"]["background"]["env"] = serde_json::json!({ "A=B": "x" });
    run_bad(bad_env, "background.env")?;

    // OI-18: mode/flags must agree.
    let mut hidden_without_flag = runtime.clone();
    hidden_without_flag["receipt"]["background"] = serde_json::json!({
        "mode": "hidden",
        "isolated_preferences": true,
        "window_hidden": false,
        "sdl_offscreen": false,
        "self_driver_required": false,
        "foreground_key_injection": false,
        "compatibility": "unverified",
        "env": {}
    });
    run_bad(
        hidden_without_flag,
        "background.mode 'hidden' requires window_hidden=true",
    )?;

    let mut offscreen_without_flags = runtime.clone();
    offscreen_without_flags["receipt"]["background"] = serde_json::json!({
        "mode": "offscreen",
        "isolated_preferences": true,
        "window_hidden": false,
        "sdl_offscreen": false,
        "self_driver_required": false,
        "foreground_key_injection": false,
        "compatibility": "unverified",
        "env": {}
    });
    run_bad(
        offscreen_without_flags,
        "background.mode 'offscreen' requires window_hidden=true or sdl_offscreen=true",
    )?;

    // OI-02: capture file paths must stay plain and relative.
    for bad_file in [
        "/tmp/a.png",
        "\\server\\share\\a.png",
        "a//b.png",
        "../a.png",
    ] {
        let mut bad_capture = runtime.clone();
        bad_capture["receipt"]["captures"] = serde_json::json!([{
            "file": bad_file,
            "window": "playfield",
            "step": "shot",
            "sha256": digest("c")
        }]);
        run_bad(bad_capture, "capture file")?;
    }

    // OI-19: observed states require matching observation_summary fields and
    // unavailable fixtures cannot claim observed state.
    let mut observed_credit = runtime.clone();
    observed_credit["receipt"]["nvram_fixture"]["credit_state"] = serde_json::json!("observed");
    run_bad(
        observed_credit,
        "nvram_fixture.credit_state 'observed' requires observation_summary.credits",
    )?;
    let mut observed_start = runtime.clone();
    observed_start["receipt"]["nvram_fixture"]["start_state"] = serde_json::json!("observed");
    run_bad(
        observed_start,
        "nvram_fixture.start_state 'observed' requires observation_summary.start",
    )?;
    let mut unavailable_observed = runtime.clone();
    unavailable_observed["receipt"]["nvram_fixture"]["state"] = serde_json::json!("unavailable");
    unavailable_observed["receipt"]["nvram_fixture"]["credit_state"] =
        serde_json::json!("observed");
    run_bad(
        unavailable_observed,
        "nvram_fixture.state 'unavailable' requires credit_state and start_state to be 'unavailable'",
    )?;
    let mut applied_unavailable = runtime.clone();
    applied_unavailable["receipt"]["nvram_fixture"]["credit_state"] =
        serde_json::json!("unavailable");
    run_bad(
        applied_unavailable,
        "nvram_fixture.state 'applied' cannot report credit_state or start_state as 'unavailable'",
    )?;

    // OI-18: offscreen env and self-driver-required evidence must agree.
    let mut missing_videodriver = runtime.clone();
    missing_videodriver["receipt"]["background"]["env"] =
        serde_json::json!({ "SDL_RENDER_DRIVER": "software" });
    run_bad(
        missing_videodriver,
        "background.sdl_offscreen=true requires background.env.SDL_VIDEODRIVER=offscreen",
    )?;
    let mut missing_render = runtime.clone();
    missing_render["receipt"]["background"]["env"] =
        serde_json::json!({ "SDL_VIDEODRIVER": "offscreen" });
    run_bad(
        missing_render,
        "background.sdl_offscreen=true requires background.env.SDL_RENDER_DRIVER",
    )?;
    let mut missing_driver = runtime.clone();
    missing_driver["receipt"]["background"]["self_driver_required"] = serde_json::json!(true);
    missing_driver["receipt"]["self_driver"] = serde_json::Value::Null;
    run_bad(
        missing_driver,
        "background.self_driver_required=true requires receipt.self_driver evidence",
    )?;
    Ok(())
}

/// Reviewer regression: hidden background mode fails closed when the player
/// process has no locatable window instead of continuing visibly.
#[test]
#[cfg(windows)]
fn background_hidden_mode_fails_closed_when_no_window_is_found() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("vpinball.log");
    let stub = dir.path().join("hidden-no-window.cmd");
    std::fs::write(
        &stub,
        "@echo off\r\necho started>>\"".to_string()
            + &log.display().to_string()
            + "\"\r\nping -n 6 127.0.0.1 >nul\r\n",
    )?;
    let mut request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "boot", "kind": "wait_log", "pattern": "started", "timeout_ms": 15000 }
        ]),
    );
    request["background"] = serde_json::json!({ "mode": "hidden" });
    let (code, _report, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 4, "{stderr}");
    assert!(
        stderr.contains("VPX_PLAYER_SESSION_EXECUTION_ERROR"),
        "stderr={stderr}"
    );
    assert!(
        stderr.contains("could not locate the player window"),
        "stderr={stderr}"
    );
    Ok(())
}

#[test]
fn more_than_64_markers_keep_rolling_tail_and_report_truncation() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("vpinball.log");
    let mut body = String::new();
    for index in 0..100 {
        body.push_str(&format!(
            "echo VPX_MCP_STATE switch.9={} ball_count=1 t_ms={} ball_x={} ball_y=20 marker={} >>\"{{{{LOG}}}}\"\r\n",
            index % 2 == 0,
            index * 50,
            index,
            index
        ));
    }
    body.push_str("echo rolling-done >>\"{{LOG}}\"");
    let stub = scripted_stub(dir.path(), &log, "stub-rolling.cmd", &body)?;
    let request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "done", "kind": "wait_log", "pattern": "rolling-done", "timeout_ms": 30000 }
        ]),
    );
    let (code, report, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 0, "{stderr} {report}");
    assert_eq!(report["observation_summary"]["observation_count"], 64);
    assert_eq!(report["observation_summary"]["truncated"], true);
    assert_eq!(report["observation_summary"]["switches"]["9"], false);
    assert_eq!(report["observation_summary"]["ball_count"], 1);
    let observations = report["receipt"]["state_observations"]
        .as_array()
        .expect("observations");
    assert_eq!(observations.len(), 64);
    let last = observations.last().unwrap();
    assert_eq!(last["fields"]["marker"], 99);
    assert_eq!(last["fields"]["ball_x"], 99);
    let timeline = report["timeline"].as_array().expect("timeline");
    assert!(
        timeline
            .iter()
            .any(|event| event["x"] == serde_json::json!(99.0))
    );
    Ok(())
}

#[test]
fn nvram_fixture_is_not_written_when_preparation_fails() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("vpinball.log");
    let fixture_dir = dir.path().join("fixtures");
    std::fs::create_dir_all(&fixture_dir)?;
    let snapshot = fixture_dir.join("fixture.nv");
    std::fs::write(&snapshot, b"new-fixture-bytes")?;
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-nvram-prep.cmd",
        "echo should-not-run>>\"{{LOG}}\"",
    )?;
    let target = dir.path().join("stub_rom.nv");
    std::fs::write(&target, b"original-target-bytes")?;
    let mut request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "boot", "kind": "wait_log", "pattern": "should-not-run", "timeout_ms": 500 }
        ]),
    );
    request["nvram"] = serde_json::json!(target.display().to_string());
    request["nvram_fixture"] = serde_json::json!({
        "name": "fixture",
        "path": snapshot.display().to_string(),
        "mode": "restore"
    });
    request["self_driver_file"] = serde_json::json!("missing-driver.vbs");
    let (code, _, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("self_driver_file"), "stderr={stderr}");
    assert_eq!(
        std::fs::read(&target)?,
        b"original-target-bytes",
        "failed preparation must not overwrite the NVRAM target"
    );
    assert!(!log.exists(), "player must not launch: {}", log.display());
    Ok(())
}

#[test]
fn nvram_fixture_reports_observed_credit_and_start_state() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("vpinball.log");
    let snapshot = dir.path().join("fixture.nv");
    std::fs::write(&snapshot, b"fixture-bytes")?;
    let stub = scripted_stub(
        dir.path(),
        &log,
        "stub-credit.cmd",
        "echo VPX_MCP_STATE credits=4 start=ready ball_count=1 t_ms=0 ball_x=1 ball_y=2 >>\"{{LOG}}\"\r\necho ready >>\"{{LOG}}\"",
    )?;
    let target = dir.path().join("credit.nv");
    let mut request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "boot", "kind": "wait_log", "pattern": "ready", "timeout_ms": 15000 }
        ]),
    );
    request["nvram"] = serde_json::json!(target.display().to_string());
    request["nvram_fixture"] = serde_json::json!({
        "path": snapshot.display().to_string(),
        "mode": "restore"
    });
    let (code, report, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 0, "{stderr} {report}");
    let fixture = &report["nvram_fixture"];
    assert_eq!(fixture["state"], "applied", "{fixture}");
    assert_eq!(fixture["credit_state"], "observed", "{fixture}");
    assert_eq!(fixture["start_state"], "observed", "{fixture}");
    let (code, validated, stderr) = validate_runtime_request(dir.path())?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(validated["nvram_fixture"], *fixture);
    Ok(())
}

#[test]
fn nvram_fixture_restores_existing_and_removes_new_target_on_spawn_failure() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("vpinball.log");
    let fixture_dir = dir.path().join("fixtures");
    std::fs::create_dir_all(&fixture_dir)?;
    let snapshot = fixture_dir.join("fixture.nv");
    std::fs::write(&snapshot, b"new-fixture-bytes")?;
    let invalid_player = dir.path().join("invalid-player.bin");
    std::fs::write(&invalid_player, b"this is not an executable player")?;

    let target = dir.path().join("existing.nv");
    std::fs::write(&target, b"original-target-bytes")?;
    let mut request = session_request(
        &invalid_player,
        &log,
        serde_json::json!([
            { "id": "boot", "kind": "wait", "ms": 10 }
        ]),
    );
    request["nvram"] = serde_json::json!(target.display().to_string());
    request["nvram_fixture"] = serde_json::json!({
        "name": "fixture",
        "path": snapshot.display().to_string(),
        "mode": "restore"
    });
    let (code, _, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 4, "{stderr}");
    assert!(
        stderr.contains("Cannot launch") || stderr.contains("EXECUTION_ERROR"),
        "{stderr}"
    );
    assert_eq!(
        std::fs::read(&target)?,
        b"original-target-bytes",
        "spawn failure must restore the existing NVRAM target"
    );

    let new_target = dir.path().join("created-then-restored.nv");
    let mut request = session_request(
        &invalid_player,
        &log,
        serde_json::json!([
            { "id": "boot", "kind": "wait", "ms": 10 }
        ]),
    );
    request["nvram"] = serde_json::json!(new_target.display().to_string());
    request["nvram_fixture"] = serde_json::json!({
        "name": "fixture",
        "path": snapshot.display().to_string(),
        "mode": "restore"
    });
    let (code, _, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 4, "{stderr}");
    assert!(
        !new_target.exists(),
        "spawn failure must remove a target created by the fixture"
    );
    Ok(())
}

#[test]
#[cfg(windows)]
fn nvram_fixture_restores_target_on_background_hide_failure() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("vpinball.log");
    let snapshot = dir.path().join("fixture.nv");
    std::fs::write(&snapshot, b"new-fixture-bytes")?;
    let target = dir.path().join("hidden.nv");
    std::fs::write(&target, b"original-hidden-bytes")?;
    let stub = dir.path().join("hidden-no-window-fixture.cmd");
    std::fs::write(
        &stub,
        "@echo off\r\necho started>>\"".to_string()
            + &log.display().to_string()
            + "\"\r\nping -n 6 127.0.0.1 >nul\r\n",
    )?;
    let mut request = session_request(
        &stub,
        &log,
        serde_json::json!([
            { "id": "boot", "kind": "wait_log", "pattern": "started", "timeout_ms": 15000 }
        ]),
    );
    request["nvram"] = serde_json::json!(target.display().to_string());
    request["nvram_fixture"] = serde_json::json!({
        "path": snapshot.display().to_string(),
        "mode": "restore"
    });
    request["background"] = serde_json::json!({ "mode": "hidden" });
    let (code, _, stderr) = run_session(&request, dir.path(), true)?;
    assert_eq!(code, 4, "{stderr}");
    assert!(
        stderr.contains("could not locate the player window"),
        "{stderr}"
    );
    assert_eq!(
        std::fs::read(&target)?,
        b"original-hidden-bytes",
        "hide failure must restore the existing NVRAM target"
    );
    Ok(())
}
