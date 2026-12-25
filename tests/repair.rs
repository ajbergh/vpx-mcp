//! Phase 10: bounded automated repair over allowlisted design fields.
use anyhow::Result;
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_vpx-mcp")
}

fn base_devices() -> Vec<Value> {
    vec![
        json!({"kind": "flipper", "id": "flipper.left", "side": "left", "x": 260.0, "y": 1600.0, "length": 100.0, "strength": 2200.0}),
        json!({"kind": "flipper", "id": "flipper.right", "side": "right", "x": 700.0, "y": 1600.0, "length": 100.0, "strength": 2200.0}),
        json!({"kind": "plunger", "id": "plunger.main", "x": 890.0, "y": 1780.0, "stroke": 45.0}),
        json!({"kind": "gate", "id": "gate.shooter_exit", "x": 860.0, "y": 520.0, "length": 50.0, "height": 40.0, "rotation": -90.0}),
        json!({"kind": "trigger", "id": "trigger.shooter_lane", "x": 890.0, "y": 1620.0, "radius": 25.0}),
        json!({"kind": "kicker", "id": "kicker.release", "role": "release", "x": 890.0, "y": 1950.0, "radius": 20.0}),
        json!({"kind": "kicker", "id": "kicker.drain", "role": "drain", "x": 480.0, "y": 1900.0, "radius": 25.0}),
        json!({"kind": "target", "id": "target.score", "x": 150.0, "y": 600.0, "width": 25.0, "height": 60.0, "points": 100}),
    ]
}

fn lane(width: f64) -> Vec<Value> {
    vec![
        json!({"kind": "wall", "id": "wall.lane_left", "points": [[300.0, 1000.0], [300.0, 1200.0], [290.0, 1200.0], [290.0, 1000.0]], "height": 50.0}),
        json!({"kind": "wall", "id": "wall.lane_right", "points": [[300.0 + width, 1000.0], [300.0 + width + 10.0, 1000.0], [300.0 + width + 10.0, 1200.0], [300.0 + width, 1200.0]], "height": 50.0}),
    ]
}

fn machine(devices: Vec<Value>) -> Vec<u8> {
    serde_json::to_vec_pretty(&json!({
        "schema_version": 1,
        "profile": "blank",
        "format_version": 1080,
        "table": {"name": "Repair Control", "author": "VPX MCP"},
        "bounds": {"left": 0.0, "top": 0.0, "right": 953.0, "bottom": 1976.0},
        "balls": 3,
        "devices": devices,
    }))
    .expect("machine")
}

fn write(dir: &Path, bytes: &[u8]) -> Result<std::path::PathBuf> {
    let path = dir.join("machine.json");
    fs::write(&path, bytes)?;
    Ok(path)
}

fn run(design: &Path, out: &Path, budget: Option<&str>) -> Result<(i32, Value, String)> {
    let mut command = Command::new(binary());
    command
        .arg("--repair-plan")
        .arg("--design")
        .arg(design)
        .arg("--out")
        .arg(out);
    if let Some(budget) = budget {
        command.arg("--budget").arg(budget);
    }
    let output = command.output()?;
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let report = if code == 0 || code == 3 {
        serde_json::from_str(&stdout)?
    } else {
        Value::Null
    };
    Ok((code, report, stderr))
}

#[test]
fn a_narrow_lane_next_to_a_wall_is_repaired_by_moving_the_movable_device() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut devices = base_devices();
    devices.extend(lane(70.0));
    // A trigger 15 VPU from the left wall: too close for a 50 VPU ball.
    devices.push(
        json!({"kind": "trigger", "id": "trigger.side", "x": 250.0, "y": 1100.0, "radius": 25.0}),
    );
    let design = write(dir.path(), &machine(devices))?;
    let out = dir.path().join("repaired.json");
    let (code, report, stderr) = run(&design, &out, None)?;
    assert_eq!(code, 0, "{stderr}\n{report}");
    assert_eq!(report["status"], "repaired", "{report}");
    assert_eq!(report["protected_unchanged"], true);
    assert_eq!(report["budget"], 3);
    assert_eq!(report["final_signature"], json!([]));
    let attempts = report["attempts"].as_array().expect("attempts");
    assert_eq!(attempts.len(), 1, "{attempts:?}");
    assert_eq!(attempts[0]["improved"], true);
    assert_eq!(attempts[0]["kept"], true);
    let edits = attempts[0]["edits"].as_array().expect("edits");
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert_eq!(edits[0]["path"], "devices[10].x");
    assert_eq!(edits[0]["from"], 250.0);
    assert!(edits[0]["to"].as_f64().unwrap() < 250.0, "{edits:?}");
    assert!(
        edits[0]["reason"]
            .as_str()
            .unwrap_or("")
            .contains("narrow_lane")
    );
    // The written design carries the repair and keeps the protected fields.
    let written: Value = serde_json::from_slice(&fs::read(&out)?)?;
    let moved = written["devices"][10]["x"].as_f64().expect("x");
    assert!(moved < 250.0, "{written}");
    assert_eq!(
        written["bounds"],
        json!({"left": 0.0, "top": 0.0, "right": 953.0, "bottom": 1976.0})
    );
    assert_eq!(written["table"]["name"], "Repair Control");
    assert_eq!(
        written["devices"][9]["points"],
        json!([
            [300.0 + 70.0, 1000.0],
            [300.0 + 80.0, 1000.0],
            [300.0 + 80.0, 1200.0],
            [300.0 + 70.0, 1200.0]
        ])
    );
    Ok(())
}

#[test]
fn a_reversed_gate_is_rotated_half_a_turn() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut devices = base_devices();
    devices.extend(lane(70.0));
    // The shooter exit gate now points the wrong way.
    devices[3]["rotation"] = json!(90.0);
    let design = write(dir.path(), &machine(devices))?;
    let out = dir.path().join("repaired.json");
    let (code, report, stderr) = run(&design, &out, None)?;
    assert_eq!(code, 0, "{stderr}\n{report}");
    assert_eq!(report["status"], "repaired", "{report}");
    let attempts = report["attempts"].as_array().expect("attempts");
    assert_eq!(attempts.len(), 1, "{attempts:?}");
    let edits = attempts[0]["edits"].as_array().expect("edits");
    assert_eq!(edits[0]["path"], "devices[3].rotation");
    assert_eq!(edits[0]["from"], 90.0);
    assert_eq!(edits[0]["to"], 270.0);
    assert_eq!(report["final_signature"], json!([]));
    let written: Value = serde_json::from_slice(&fs::read(&out)?)?;
    assert_eq!(written["devices"][3]["rotation"], 270.0);
    Ok(())
}

#[test]
fn a_repair_that_does_not_improve_is_rolled_back() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut devices = base_devices();
    devices.extend(lane(70.0));
    // A trigger centred in a 70 VPU lane pinches both walls; nudging it away
    // from one wall pushes it into the other, so the edit must be rolled back.
    devices.push(
        json!({"kind": "trigger", "id": "trigger.side", "x": 335.0, "y": 1100.0, "radius": 25.0}),
    );
    let design = write(dir.path(), &machine(devices))?;
    let out = dir.path().join("repaired.json");
    let (code, report, stderr) = run(&design, &out, None)?;
    assert_eq!(code, 3, "{stderr}\n{report}");
    assert_eq!(report["status"], "no_improvement", "{report}");
    let attempts = report["attempts"].as_array().expect("attempts");
    assert_eq!(attempts.len(), 1, "{attempts:?}");
    assert_eq!(attempts[0]["improved"], false, "{attempts:?}");
    assert_eq!(attempts[0]["kept"], false, "{attempts:?}");
    assert_eq!(report["protected_unchanged"], true);
    assert_eq!(
        report["initial_signature"], report["final_signature"],
        "{report}"
    );
    // Nothing is written when the coordinator cannot settle the design.
    assert!(!out.exists());
    Ok(())
}

#[test]
fn a_clean_design_is_reported_clean_with_no_attempts() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut devices = base_devices();
    devices.extend(lane(70.0));
    let bytes = machine(devices);
    let design = write(dir.path(), &bytes)?;
    let out = dir.path().join("repaired.json");
    let (code, report, stderr) = run(&design, &out, None)?;
    assert_eq!(code, 0, "{stderr}\n{report}");
    assert_eq!(report["status"], "clean", "{report}");
    assert_eq!(report["attempts"], json!([]));
    assert_eq!(report["initial_signature"], json!([]));
    assert_eq!(report["final_signature"], json!([]));
    assert!(out.is_file());
    // The written design is semantically the same design.
    let written: Value = serde_json::from_slice(&fs::read(&out)?)?;
    let original: Value = serde_json::from_slice(&bytes)?;
    assert_eq!(written, original);
    Ok(())
}

#[test]
fn an_unrepairable_issue_stops_without_writing_and_a_changed_design_is_never_overwritten()
-> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut devices = base_devices();
    // A 30 VPU lane between two walls: both are structural, so it is reported
    // and left alone.
    devices.extend(lane(30.0));
    let design = write(dir.path(), &machine(devices))?;
    let out = dir.path().join("repaired.json");
    let (code, report, stderr) = run(&design, &out, None)?;
    assert_eq!(code, 3, "{stderr}\n{report}");
    assert_eq!(report["status"], "unrepairable_issue", "{report}");
    assert_eq!(report["attempts"], json!([]));
    assert!(
        report["final_signature"]
            .as_array()
            .expect("signature")
            .iter()
            .any(|entry| entry.as_str().unwrap_or("").starts_with("narrow_lane:")),
        "{report}"
    );
    assert!(!out.exists());

    // A repaired design refuses to overwrite an existing destination.
    let mut devices = base_devices();
    devices.extend(lane(70.0));
    devices.push(
        json!({"kind": "trigger", "id": "trigger.side", "x": 250.0, "y": 1100.0, "radius": 25.0}),
    );
    let design = write(dir.path(), &machine(devices))?;
    let existing = dir.path().join("existing.json");
    fs::write(&existing, b"keep me")?;
    let (code, _, stderr) = run(&design, &existing, None)?;
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("already exists"), "{stderr}");
    assert_eq!(fs::read_to_string(&existing)?, "keep me");
    Ok(())
}

#[test]
fn the_budget_is_honoured_and_capped_at_three_repairs() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut devices = base_devices();
    devices.extend(lane(70.0));
    // Two separate pinched triggers, so two repairs are needed.
    devices.push(
        json!({"kind": "trigger", "id": "trigger.side_a", "x": 250.0, "y": 1100.0, "radius": 25.0}),
    );
    devices.push(
        json!({"kind": "trigger", "id": "trigger.side_b", "x": 420.0, "y": 1100.0, "radius": 25.0}),
    );
    let design = write(dir.path(), &machine(devices))?;

    // A budget of one stops after the first repair.
    let out = dir.path().join("one.json");
    let (code, report, stderr) = run(&design, &out, Some("1"))?;
    assert_eq!(code, 3, "{stderr}\n{report}");
    assert_eq!(report["status"], "budget_exhausted", "{report}");
    assert_eq!(report["budget"], 1);
    assert_eq!(report["attempts"].as_array().map(Vec::len), Some(1));
    assert!(
        report["final_signature"]
            .as_array()
            .expect("signature")
            .iter()
            .any(|entry| entry.as_str().unwrap_or("").starts_with("narrow_lane:")),
        "{report}"
    );
    assert!(!out.exists());

    // With the default budget both are repaired.
    let out = dir.path().join("both.json");
    let (code, report, stderr) = run(&design, &out, None)?;
    assert_eq!(code, 0, "{stderr}\n{report}");
    assert_eq!(report["status"], "repaired", "{report}");
    assert_eq!(report["attempts"].as_array().map(Vec::len), Some(2));
    assert!(out.is_file());

    // Four repairs are never allowed.
    let out = dir.path().join("four.json");
    let (code, _, stderr) = run(&design, &out, Some("4"))?;
    assert_eq!(code, 2, "{stderr}");
    assert!(
        stderr.contains("budget must be between 1 and 3"),
        "{stderr}"
    );
    Ok(())
}

#[test]
fn an_invalid_design_is_refused() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let design = write(dir.path(), br#"{"schema_version": 1}"#)?;
    let out = dir.path().join("repaired.json");
    let (code, _, stderr) = run(&design, &out, None)?;
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("VPX_REPAIR_INVALID_INPUT"), "{stderr}");
    assert!(!out.exists());
    Ok(())
}
