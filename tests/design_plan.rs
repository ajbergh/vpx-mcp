use anyhow::Result;
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn run(args: &[&str]) -> Result<(i32, Value, String)> {
    let output = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"))
        .args(args)
        .output()?;
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let report = if stdout.trim_start().starts_with('{') {
        serde_json::from_str(&stdout)?
    } else {
        Value::Null
    };
    Ok((code, report, stderr))
}

fn plan_input() -> Value {
    json!({
        "schema_version": 1,
        "machine": {
            "schema_version": 1,
            "profile": "blank",
            "format_version": 1080,
            "table": {"name": "Plan Check", "author": "VPX MCP"},
            "bounds": {"left": 0.0, "top": 0.0, "right": 953.0, "bottom": 1976.0},
            "devices": [
                {"kind": "flipper", "id": "flipper.left", "side": "left", "x": 300.0, "y": 1620.0, "length": 100.0, "strength": 2200.0}
            ]
        },
        "hardware": {
            "schema_version": 1,
            "controller": "vpinmame",
            "switches": [{"id": "sw.left", "number": 1, "device": "flipper.left"}]
        },
        "layout": {
            "schema_version": 1,
            "landmarks": [{"id": "landmark.left", "x": 300.0, "y": 1620.0, "uncertainty_vpu": 1.0}],
            "shots": [{"id": "shot.left", "devices": ["flipper.left"], "required": true}]
        },
        "mechanisms": [
            {"schema_version": 1, "id": "mechanism.left", "kind": "flipper", "devices": ["flipper.left"], "states": ["rest", "up"]}
        ],
        "scenarios": [
            {"schema_version": 1, "id": "scenario.left", "steps": [
                {"action": "input", "target": "sw.left"},
                {"action": "wait", "within_ms": 500},
                {"action": "observe", "target": "sw.left"}
            ]}
        ]
    })
}

#[test]
fn design_plan_writes_deterministic_fresh_design_files() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let input_path = dir.path().join("plan.json");
    fs::write(&input_path, serde_json::to_vec_pretty(&plan_input())?)?;
    let out = dir.path().join("design");
    let (code, report, stderr) = run(&[
        "--design-plan",
        "--input",
        input_path.to_str().unwrap(),
        "--out-dir",
        out.to_str().unwrap(),
    ])?;
    assert_eq!(code, 0, "{stderr}\n{report}");
    assert_eq!(report["status"], "planned");
    assert_eq!(report["counts"]["devices"], 1);
    assert_eq!(report["counts"]["switches"], 1);
    assert_eq!(report["counts"]["landmarks"], 1);
    assert_eq!(report["counts"]["mechanisms"], 1);
    assert_eq!(report["counts"]["scenarios"], 1);
    let files: Vec<&str> = report["files"]
        .as_array()
        .expect("files")
        .iter()
        .map(|file| file.as_str().unwrap_or_default())
        .collect();
    assert_eq!(
        files,
        [
            "hardware.json",
            "layout.json",
            "machine.json",
            "mechanisms/mechanism_left.json",
            "scenarios/scenario_left.json"
        ]
    );
    let hardware: Value = serde_json::from_slice(&fs::read(out.join("hardware.json"))?)?;
    assert_eq!(hardware["switches"][0]["id"], "sw.left");
    let scenario: Value =
        serde_json::from_slice(&fs::read(out.join("scenarios/scenario_left.json"))?)?;
    assert_eq!(scenario["steps"][0]["target"], "sw.left");

    // Existing output is never overwritten.
    let (code, _, stderr) = run(&[
        "--design-plan",
        "--input",
        input_path.to_str().unwrap(),
        "--out-dir",
        out.to_str().unwrap(),
    ])?;
    assert_ne!(code, 0);
    assert!(stderr.contains("already exists"), "{stderr}");
    Ok(())
}

#[test]
fn unresolved_conflicts_and_invalid_sidecars_withhold_output() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let input_path = dir.path().join("plan.json");
    let mut input = plan_input();
    input["unresolved"] = json!([{
        "id": "switch.15",
        "kind": "switch",
        "requested_measurement": "Measure the shooter lane switch position"
    }]);
    fs::write(&input_path, serde_json::to_vec_pretty(&input)?)?;
    let out = dir.path().join("blocked");
    let (code, report, stderr) = run(&[
        "--design-plan",
        "--input",
        input_path.to_str().unwrap(),
        "--out-dir",
        out.to_str().unwrap(),
    ])?;
    assert_eq!(code, 3, "{stderr}");
    assert_eq!(report["status"], "needs_evidence");
    assert_eq!(report["issues"][0]["code"], "needs_evidence");
    assert!(!out.exists());

    let mut bad = plan_input();
    bad["hardware"]["switches"][0]["device"] = json!("missing.device");
    fs::write(&input_path, serde_json::to_vec_pretty(&bad)?)?;
    let out2 = dir.path().join("invalid");
    let (code, report, _) = run(&[
        "--design-plan",
        "--input",
        input_path.to_str().unwrap(),
        "--out-dir",
        out2.to_str().unwrap(),
    ])?;
    assert_eq!(code, 3);
    assert_eq!(report["status"], "needs_evidence");
    assert!(!out2.exists());
    Ok(())
}

#[test]
fn validation_failure_preserves_empty_destination_and_writes_nothing() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let input_path = dir.path().join("plan.json");
    let mut input = plan_input();
    input["hardware"]["schema_version"] = json!(2);
    fs::write(&input_path, serde_json::to_vec_pretty(&input)?)?;
    let out = dir.path().join("empty");
    fs::create_dir(&out)?;
    let (code, report, _) = run(&[
        "--design-plan",
        "--input",
        input_path.to_str().unwrap(),
        "--out-dir",
        out.to_str().unwrap(),
    ])?;
    assert_eq!(code, 3);
    assert_eq!(report["status"], "needs_evidence");
    assert!(
        out.is_dir(),
        "pre-existing empty directory must be preserved"
    );
    assert_eq!(fs::read_dir(&out)?.count(), 0);
    Ok(())
}

#[test]
fn reserved_ids_are_rejected_before_writing_and_reordered_input_is_stable() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let input_path = dir.path().join("plan.json");
    let mut reserved = plan_input();
    reserved["mechanisms"][0]["id"] = json!("CON");
    fs::write(&input_path, serde_json::to_vec_pretty(&reserved)?)?;
    let out = dir.path().join("reserved");
    let (code, _, stderr) = run(&[
        "--design-plan",
        "--input",
        input_path.to_str().unwrap(),
        "--out-dir",
        out.to_str().unwrap(),
    ])?;
    assert_eq!(code, 2);
    assert!(stderr.contains("reserved filename"), "{stderr}");
    assert!(!out.exists());

    let mut first = plan_input();
    first["hardware"]["switches"] = json!([
        {"id": "sw.z", "number": 2},
        {"id": "sw.left", "number": 1, "device": "flipper.left"}
    ]);
    let mut second = plan_input();
    second["hardware"]["switches"] = json!([
        {"id": "sw.left", "number": 1, "device": "flipper.left"},
        {"id": "sw.z", "number": 2}
    ]);
    let path1 = dir.path().join("plan1.json");
    let path2 = dir.path().join("plan2.json");
    fs::write(&path1, serde_json::to_vec_pretty(&first)?)?;
    fs::write(&path2, serde_json::to_vec_pretty(&second)?)?;
    let out1 = dir.path().join("out1");
    let out2 = dir.path().join("out2");
    let (code, _, stderr) = run(&[
        "--design-plan",
        "--input",
        path1.to_str().unwrap(),
        "--out-dir",
        out1.to_str().unwrap(),
    ])?;
    assert_eq!(code, 0, "{stderr}");
    let (code, _, stderr) = run(&[
        "--design-plan",
        "--input",
        path2.to_str().unwrap(),
        "--out-dir",
        out2.to_str().unwrap(),
    ])?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(
        fs::read(out1.join("hardware.json"))?,
        fs::read(out2.join("hardware.json"))?
    );
    Ok(())
}

#[test]
fn planner_resolves_device_anchors_from_measured_landmarks() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let input_path = dir.path().join("plan.json");
    let mut input = plan_input();
    input["machine"]["devices"][0]["x"] = json!(10.0);
    input["machine"]["devices"][0]["y"] = json!(20.0);
    input["anchors"] = json!([{"device": "flipper.left", "landmark": "landmark.left"}]);
    fs::write(&input_path, serde_json::to_vec_pretty(&input)?)?;
    let out = dir.path().join("anchored");
    let (code, report, stderr) = run(&[
        "--design-plan",
        "--input",
        input_path.to_str().unwrap(),
        "--out-dir",
        out.to_str().unwrap(),
    ])?;
    assert_eq!(code, 0, "{stderr}\n{report}");
    assert_eq!(report["anchors_resolved"], 1);
    let machine: Value = serde_json::from_slice(&fs::read(out.join("machine.json"))?)?;
    assert_eq!(machine["devices"][0]["x"], 300.0);
    assert_eq!(machine["devices"][0]["y"], 1620.0);

    // Missing landmark withholds output.
    let mut bad = plan_input();
    bad["anchors"] = json!([{"device": "flipper.left", "landmark": "missing.landmark"}]);
    let bad_path = dir.path().join("bad-plan.json");
    fs::write(&bad_path, serde_json::to_vec_pretty(&bad)?)?;
    let blocked = dir.path().join("blocked");
    let (code, report, _) = run(&[
        "--design-plan",
        "--input",
        bad_path.to_str().unwrap(),
        "--out-dir",
        blocked.to_str().unwrap(),
    ])?;
    assert_eq!(code, 3);
    assert_eq!(report["issues"][0]["code"], "anchor_unresolved");
    assert!(!blocked.exists());
    Ok(())
}

#[test]
fn anchor_edge_cases_are_classified_and_preserve_report_counts() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let input_path = dir.path().join("plan.json");
    // Case-insensitive device reference resolves.
    let mut input = plan_input();
    input["anchors"] = json!([{"device": "Flipper.Left", "landmark": "landmark.left"}]);
    fs::write(&input_path, serde_json::to_vec_pretty(&input)?)?;
    let out = dir.path().join("case");
    let (code, report, stderr) = run(&[
        "--design-plan",
        "--input",
        input_path.to_str().unwrap(),
        "--out-dir",
        out.to_str().unwrap(),
    ])?;
    assert_eq!(code, 0, "{stderr}\n{report}");
    assert_eq!(report["anchors_resolved"], 1);

    // Duplicate anchors conflict and withhold output.
    let mut duplicate = plan_input();
    duplicate["anchors"] = json!([
        {"device": "flipper.left", "landmark": "landmark.left"},
        {"device": "FLIPPER.LEFT", "landmark": "landmark.left"}
    ]);
    fs::write(&input_path, serde_json::to_vec_pretty(&duplicate)?)?;
    let blocked = dir.path().join("dup");
    let (code, report, _) = run(&[
        "--design-plan",
        "--input",
        input_path.to_str().unwrap(),
        "--out-dir",
        blocked.to_str().unwrap(),
    ])?;
    assert_eq!(code, 3);
    assert_eq!(report["issues"][0]["code"], "anchor_conflict");
    assert!(!blocked.exists());

    // Missing device and missing landmark are both reported; counts remain populated.
    let mut missing = plan_input();
    missing["anchors"] = json!([
        {"device": "missing.device", "landmark": "landmark.left"},
        {"device": "missing.device2", "landmark": "missing.landmark"}
    ]);
    missing["unresolved"] =
        json!([{"id": "x", "kind": "switch", "requested_measurement": "measure"}]);
    fs::write(&input_path, serde_json::to_vec_pretty(&missing)?)?;
    let blocked2 = dir.path().join("missing2");
    let (code, report, _) = run(&[
        "--design-plan",
        "--input",
        input_path.to_str().unwrap(),
        "--out-dir",
        blocked2.to_str().unwrap(),
    ])?;
    assert_eq!(code, 3);
    assert_eq!(report["counts"]["devices"], 1);
    let codes: Vec<&str> = report["issues"]
        .as_array()
        .expect("issues")
        .iter()
        .map(|issue| issue["code"].as_str().unwrap_or_default())
        .collect();
    assert!(codes.contains(&"anchor_target_invalid"));
    assert!(codes.contains(&"anchor_unresolved"));
    assert!(codes.contains(&"needs_evidence"));

    // Non-point device cannot be anchored.
    let mut wall = plan_input();
    wall["machine"]["devices"]
        .as_array_mut()
        .expect("devices")
        .push(json!({"kind": "wall", "id": "wall.x", "points": [[10.0, 10.0], [20.0, 10.0], [20.0, 20.0]], "height": 40.0}));
    wall["anchors"] = json!([{"device": "wall.x", "landmark": "landmark.left"}]);
    fs::write(&input_path, serde_json::to_vec_pretty(&wall)?)?;
    let (code, report, _) = run(&[
        "--design-plan",
        "--input",
        input_path.to_str().unwrap(),
        "--out-dir",
        dir.path().join("wall").to_str().unwrap(),
    ])?;
    assert_eq!(code, 3);
    assert_eq!(report["issues"][0]["code"], "anchor_target_invalid");

    // Invalid machine schema is rejected before anchor resolution (exit 2).
    let mut invalid_machine = plan_input();
    invalid_machine["machine"]["schema_version"] = json!(2);
    invalid_machine["anchors"] =
        json!([{"device": "flipper.left", "landmark": "missing.landmark"}]);
    fs::write(&input_path, serde_json::to_vec_pretty(&invalid_machine)?)?;
    let (code, _, _) = run(&[
        "--design-plan",
        "--input",
        input_path.to_str().unwrap(),
        "--out-dir",
        dir.path().join("invalid").to_str().unwrap(),
    ])?;
    assert_eq!(code, 2);
    Ok(())
}
