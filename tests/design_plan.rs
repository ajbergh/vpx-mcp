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
