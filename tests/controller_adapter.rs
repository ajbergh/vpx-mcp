//! Phase 08 (static slice): hardware manifest checks and the synthetic mock
//! trace. Also guards that a synthetic receipt can never pass as evidence.
use anyhow::Result;
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_vpx-mcp")
}

fn run(manifest: &Path) -> Result<(i32, Option<Value>, String)> {
    let output = Command::new(binary())
        .arg("--controller-adapter")
        .arg("--request")
        .arg(manifest)
        .output()?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    Ok((
        output.status.code().unwrap_or(-1),
        serde_json::from_str(&stdout).ok(),
        stderr,
    ))
}

fn write(dir: &Path, manifest: &Value) -> Result<std::path::PathBuf> {
    let path = dir.join("hardware.json");
    fs::write(&path, serde_json::to_vec_pretty(manifest)?)?;
    Ok(path)
}

/// A consistent ROM-driven manifest: three trough positions, a drain, a start
/// button, a flipper coil and a lamp, with one binding per switch event.
fn manifest() -> Value {
    json!({
        "schema_version": 1,
        "rom": "hbmcp_110",
        "platform": "vpinmame",
        "includes": ["controller.vbs", "vpwPhysics.vbs"],
        "present": ["controller.vbs", "vpwPhysics.vbs"],
        "trough_positions": 3,
        "balls_in_play": 3,
        "switches": [
            {"id": "sw.trough1", "number": 1, "function": "trough 1", "kind": "opto", "rest_state": "open", "event": "trough1"},
            {"id": "sw.trough2", "number": 2, "function": "trough 2", "kind": "opto", "rest_state": "open", "event": "trough2"},
            {"id": "sw.trough3", "number": 3, "function": "trough 3", "kind": "opto", "rest_state": "open", "event": "trough3"},
            {"id": "sw.drain", "number": 4, "function": "drain", "kind": "rollover", "rest_state": "open", "event": "drain"},
            {"id": "sw.start", "number": 5, "function": "start button", "kind": "button", "rest_state": "open", "event": "start"}
        ],
        "coils": [
            {"id": "coil.flipper_left", "number": 21, "function": "left flipper"},
            {"id": "coil.knocker", "number": 22, "function": "knocker", "enabled": false}
        ],
        "lamps": [{"id": "lamp.start", "number": 10, "function": "start lamp"}],
        "bindings": [
            {"event": "trough1", "target": "sw.trough1", "handler": "UpdateTrough"},
            {"event": "trough2", "target": "sw.trough2", "handler": "UpdateTrough"},
            {"event": "trough3", "target": "sw.trough3", "handler": "UpdateTrough"},
            {"event": "drain", "target": "sw.drain", "handler": "DrainHit"},
            {"event": "start", "target": "coil.flipper_left", "handler": "StartGame", "delay_ms": 40},
            {"event": "start", "target": "lamp.start", "handler": "LightStart"}
        ],
        "mock_inputs": [
            {"t_ms": 100, "event": "start"},
            {"t_ms": 900, "event": "drain"}
        ]
    })
}

#[test]
fn a_consistent_manifest_passes_and_replays_a_synthetic_trace() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = write(dir.path(), &manifest())?;
    let (code, report, stderr) = run(&path)?;
    assert_eq!(code, 0, "{stderr}");
    let report = report.expect("report");
    assert_eq!(report["status"], "pass");
    assert_eq!(report["source"], "mock");
    assert_eq!(report["rom"], "hbmcp_110");
    assert_eq!(report["counts"]["switches"], 5);
    assert_eq!(report["counts"]["bindings"], 6);
    assert_eq!(report["counts"]["missing_includes"], 0);
    assert_eq!(report["issues"], json!([]));
    let trace = report["trace"].as_array().expect("trace");
    // The delayed start binding lands after the immediate one and every event
    // is flagged synthetic.
    assert_eq!(trace[0]["t_ms"], 100);
    assert_eq!(trace[0]["handler"], "LightStart");
    assert_eq!(trace[0]["synthetic"], true);
    assert_eq!(trace[1]["t_ms"], 140);
    assert_eq!(trace[1]["handler"], "StartGame");
    assert_eq!(trace[2]["t_ms"], 900);
    assert_eq!(trace[2]["handler"], "DrainHit");
    assert_eq!(report["unbound_inputs"], json!([]));
    Ok(())
}

#[test]
fn a_startup_include_fault_and_a_missing_rom_are_reported() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut request = manifest();
    request["rom"] = json!("");
    request["present"] = json!(["controller.vbs"]);
    let path = write(dir.path(), &request)?;
    let (code, report, _) = run(&path)?;
    assert_eq!(code, 3);
    let report = report.expect("report");
    let codes: Vec<&str> = report["issues"]
        .as_array()
        .expect("issues")
        .iter()
        .map(|issue| issue["code"].as_str().unwrap_or(""))
        .collect();
    assert!(codes.contains(&"missing_rom"), "{codes:?}");
    assert!(codes.contains(&"missing_include"), "{codes:?}");
    assert_eq!(report["counts"]["missing_includes"], 1);
    Ok(())
}

#[test]
fn an_inverted_opto_a_jammed_trough_and_duplicate_callbacks_are_reported() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut request = manifest();
    request["switches"][0]["rest_state"] = json!("closed");
    request["balls_in_play"] = json!(5);
    request["bindings"]
        .as_array_mut()
        .expect("bindings")
        .push(json!({"event": "drain", "target": "sw.drain", "handler": "DrainHit"}));
    let path = write(dir.path(), &request)?;
    let (code, report, _) = run(&path)?;
    assert_eq!(code, 3);
    let report = report.expect("report");
    let issues = report["issues"].as_array().expect("issues");
    let has = |code: &str| issues.iter().any(|issue| issue["code"] == code);
    assert!(has("inverted_opto"), "{issues:?}");
    assert!(has("jammed_trough"), "{issues:?}");
    assert!(has("duplicate_callback"), "{issues:?}");
    Ok(())
}

#[test]
fn duplicate_numbers_a_disabled_coil_an_unknown_target_and_a_missing_drain_are_reported()
-> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut request = manifest();
    request["switches"][1]["number"] = json!(1);
    request["bindings"].as_array_mut().expect("bindings")[0] = json!({
        "event": "trough1", "target": "sw.absent", "handler": "UpdateTrough"
    });
    let path = write(dir.path(), &request)?;
    let (code, report, _) = run(&path)?;
    assert_eq!(code, 3);
    let report = report.expect("report");
    let issues = report["issues"].as_array().expect("issues");
    let has = |code: &str| issues.iter().any(|issue| issue["code"] == code);
    assert!(has("duplicate_switch_number"), "{issues:?}");
    assert!(has("unknown_binding_target"), "{issues:?}");
    assert!(!has("disabled_coil_referenced"), "{issues:?}");

    // A binding that drives a disabled coil is reported.
    let mut request = manifest();
    request["bindings"].as_array_mut().expect("bindings")[5] = json!({
        "event": "start", "target": "coil.knocker", "handler": "Knock"
    });
    let path = write(dir.path(), &request)?;
    let (code, report, _) = run(&path)?;
    assert_eq!(code, 3);
    let report = report.expect("report");
    let issues = report["issues"].as_array().expect("issues");
    assert!(
        issues
            .iter()
            .any(|issue| issue["code"] == "disabled_coil_referenced"),
        "{issues:?}"
    );

    // A drain switch nobody handles is a missing drain binding.
    let mut request = manifest();
    request["bindings"].as_array_mut().expect("bindings")[3]["event"] = json!("drain_other");
    let path = write(dir.path(), &request)?;
    let (code, report, _) = run(&path)?;
    assert_eq!(code, 3);
    let report = report.expect("report");
    let issues = report["issues"].as_array().expect("issues");
    assert!(
        issues
            .iter()
            .any(|issue| issue["code"] == "missing_drain_binding"),
        "{issues:?}"
    );
    Ok(())
}

#[test]
fn a_mock_receipt_can_never_verify_a_runtime_scenario() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let scenario = json!({
        "id": "mock-check",
        "candidate_sha256": "a".repeat(64),
        "effective_script_sha256": "b".repeat(64),
        "player_build": 7328,
        "platform": "windows",
        "steps": [
            {"id": "start", "kind": "input", "name": "start_button", "deadline_ms": 500},
            {"id": "score", "kind": "observation", "name": "score_at_least", "value": 0, "deadline_ms": 1000}
        ]
    });
    let receipt = json!({
        "source": "mock",
        "candidate_sha256": "a".repeat(64),
        "effective_script_sha256": "b".repeat(64),
        "player_build": 7328,
        "platform": "windows",
        "result": "completed",
        "events": [
            {"t_ms": 100, "kind": "input", "name": "start_button"},
            {"t_ms": 200, "kind": "observation", "name": "score_at_least", "value": 0}
        ]
    });
    let path = dir.path().join("receipt.json");
    fs::write(
        &path,
        serde_json::to_vec_pretty(
            &json!({"schema_version": 1, "scenario": scenario, "receipt": receipt}),
        )?,
    )?;
    // `--runtime-receipt` reads the request from stdin.
    let mut child = Command::new(binary())
        .arg("--runtime-receipt")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()?;
    {
        use std::io::Write;
        let stdin = child.stdin.as_mut().expect("stdin");
        stdin.write_all(&fs::read(&path)?)?;
    }
    let output = child.wait_with_output()?;
    let report: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(report["verdict"], "rejected", "{report}");
    assert_eq!(report["runtime_tested"], false);
    assert_eq!(report["issues"], json!(["synthetic_source"]), "{report}");
    Ok(())
}
