//! Phase B: sidecar specification validation against one machine design.
use anyhow::Result;
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn write(path: &Path, value: &Value) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, serde_json::to_vec_pretty(value)?)?;
    Ok(())
}

fn run(design: &Path, dir: &Path) -> Result<(i32, Value, String)> {
    let output = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"))
        .args([
            "--design-check",
            "--design",
            design.to_str().unwrap(),
            "--dir",
            dir.to_str().unwrap(),
        ])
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

fn machine() -> Value {
    json!({
        "schema_version": 1,
        "profile": "blank",
        "format_version": 1080,
        "table": {"name": "Spec Check", "author": "VPX MCP"},
        "bounds": {"left": 0.0, "top": 0.0, "right": 953.0, "bottom": 1976.0},
        "devices": [
            {"kind": "flipper", "id": "flipper.left", "side": "left", "x": 300.0, "y": 1620.0, "length": 100.0, "strength": 2200.0},
            {"kind": "flipper", "id": "flipper.right", "side": "right", "x": 650.0, "y": 1620.0, "length": 100.0, "strength": 2200.0},
            {"kind": "kicker", "id": "kicker.drain", "role": "drain", "x": 475.0, "y": 1900.0, "radius": 25.0}
        ]
    })
}

#[test]
fn sidecar_specs_validate_and_report_cross_reference_errors() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let design = dir.path().join("design/machine.json");
    write(&design, &machine())?;
    let spec = dir.path().join("design");
    write(
        &spec.join("hardware.json"),
        &json!({
            "schema_version": 1,
            "controller": "vpinmame",
            "switches": [
                {"id": "sw.lane", "number": 15, "device": "kicker.drain"},
                {"id": "sw.plunger", "number": 16}
            ],
            "coils": [{"id": "coil.flipper_left", "number": 1, "device": "flipper.left"}],
            "lamps": []
        }),
    )?;
    write(
        &spec.join("layout.json"),
        &json!({
            "schema_version": 1,
            "landmarks": [
                {"id": "landmark.left_flipper", "x": 300.0, "y": 1620.0, "uncertainty_vpu": 1.5},
                {"id": "landmark.drain", "x": 475.0, "y": 1900.0}
            ],
            "shots": [{"id": "shot.drain", "devices": ["kicker.drain"], "required": true}]
        }),
    )?;
    write(
        &spec.join("mechanisms/drain.json"),
        &json!({
            "schema_version": 1,
            "id": "mechanism.drain",
            "kind": "trough",
            "devices": ["kicker.drain"],
            "states": ["empty", "holding"]
        }),
    )?;
    write(
        &spec.join("scenarios/drain.json"),
        &json!({
            "schema_version": 1,
            "id": "scenario.drain",
            "steps": [
                {"action": "observe", "target": "switch.15", "value": "closed", "within_ms": 5000}
            ]
        }),
    )?;

    let (code, report, stderr) = run(&design, &spec)?;
    assert_eq!(code, 0, "{stderr}\n{report}");
    assert_eq!(report["status"], "ready");
    assert_eq!(report["counts"]["devices"], 3);
    assert_eq!(report["counts"]["switches"], 2);
    assert_eq!(report["counts"]["coils"], 1);
    assert_eq!(report["counts"]["landmarks"], 2);
    assert_eq!(report["counts"]["shots"], 1);
    assert_eq!(report["counts"]["mechanisms"], 1);
    assert_eq!(report["counts"]["scenarios"], 1);
    assert_eq!(report["files"].as_array().map(Vec::len), Some(4));

    // Unknown device reference and duplicate hardware numbers are actionable.
    write(
        &spec.join("hardware.json"),
        &json!({
            "schema_version": 1,
            "switches": [
                {"id": "sw.a", "number": 15, "device": "device.does_not_exist"},
                {"id": "sw.b", "number": 15, "device": "kicker.drain"}
            ]
        }),
    )?;
    write(
        &spec.join("layout.json"),
        &json!({
            "schema_version": 1,
            "shots": [{"id": "shot.missing", "devices": [], "required": true}]
        }),
    )?;
    let (code, report, _) = run(&design, &spec)?;
    assert_eq!(code, 3);
    assert_eq!(report["status"], "needs_evidence");
    let codes: Vec<&str> = report["issues"]
        .as_array()
        .expect("issues")
        .iter()
        .map(|issue| issue["code"].as_str().unwrap_or_default())
        .collect();
    assert!(codes.contains(&"unknown_device"), "{report}");
    assert!(codes.contains(&"duplicate_number"), "{report}");
    assert!(codes.contains(&"needs_evidence"), "{report}");

    // Malformed sidecar JSON is invalid input, not a soft finding.
    fs::write(spec.join("hardware.json"), b"{broken")?;
    let (code, _, stderr) = run(&design, &spec)?;
    assert_eq!(code, 2);
    assert!(
        stderr.contains("VPX_DESIGN_CHECK_INVALID_INPUT"),
        "{stderr}"
    );
    Ok(())
}

#[test]
fn an_unsupported_sidecar_schema_version_is_rejected() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let design = dir.path().join("machine.json");
    write(&design, &machine())?;
    write(
        &dir.path().join("hardware.json"),
        &json!({"schema_version": 2, "switches": []}),
    )?;
    let (code, _, stderr) = run(&design, dir.path())?;
    assert_eq!(code, 2);
    assert!(stderr.contains("unsupported schema_version"), "{stderr}");
    Ok(())
}
