use std::{fs, path::Path, process::Command};

use anyhow::Result;
use serde_json::{Value, json};

const DESIGN: &str = "fixtures/studio/practice/machine.json";

fn compile(design: &Path, run: &Path, report: &Path) -> Result<Value> {
    let output = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"))
        .args(["--design-compile", "--design"])
        .arg(design)
        .arg("--run-root")
        .arg(run)
        .arg("--json")
        .arg(report)
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(serde_json::from_slice(&fs::read(report)?)?)
}

#[test]
fn original_practice_fixture_has_repeatable_static_evidence() -> Result<()> {
    let mut machine: Value = serde_json::from_slice(&fs::read(DESIGN)?)?;
    let devices = machine["devices"].as_array().expect("practice devices");
    for id in [
        "FlipperLeft",
        "FlipperRight",
        "PracticeRamp",
        "RampReturn",
        "InsertLeft",
        "InsertCenter",
        "InsertRight",
        "GIUpper",
        "GILower",
    ] {
        assert_eq!(
            devices.iter().filter(|device| device["id"] == id).count(),
            1,
            "{id}"
        );
    }
    let temp = tempfile::tempdir()?;
    let design = Path::new(DESIGN);
    let first = compile(design, &temp.path().join("a"), &temp.path().join("a.json"))?;
    let second = compile(design, &temp.path().join("b"), &temp.path().join("b.json"))?;
    assert_eq!(first["status"], "compiled");
    assert_eq!(second["status"], "compiled");
    assert_eq!(first["issues"], json!([]));
    assert_eq!(first["candidate"]["mac_verified"], true);
    assert_eq!(first["candidate"]["reopened_game_items"], 26);
    assert_eq!(first["strip"]["devices"].as_array().map(Vec::len), Some(17));
    for field in [
        "duplicate_handlers",
        "duplicate_declarations",
        "unknown_object_handlers",
        "missing_handlers",
        "stale_demo_references",
    ] {
        assert_eq!(first["strip"]["audit"][field], json!([]), "{field}");
    }
    assert_eq!(
        first["semantic_snapshot_sha256"],
        second["semantic_snapshot_sha256"]
    );
    assert_eq!(
        first["semantic_snapshot_sha256"].as_str().map(str::len),
        Some(64)
    );

    let output = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"))
        .args(["--layout-check", "--design", DESIGN])
        .output()?;
    assert_eq!(
        output.status.code(),
        Some(3),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let layout: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(layout["status"], "needs_evidence");
    let codes: Vec<_> = layout["issues"]
        .as_array()
        .expect("layout issues")
        .iter()
        .map(|issue| issue["code"].clone())
        .collect();
    assert_eq!(codes, vec![json!("crossing_at_separate_elevations")]);

    let ramp = machine["devices"]
        .as_array_mut()
        .expect("practice devices")
        .iter_mut()
        .find(|device| device["id"] == "PracticeRamp")
        .expect("practice ramp");
    assert_eq!(ramp["points"][0], json!([290.0, 1430.0]));
    ramp["points"][0] = json!([310.0, 1430.0]);
    let edited = temp.path().join("edited.json");
    fs::write(&edited, serde_json::to_vec(&machine)?)?;
    let changed = compile(&edited, &temp.path().join("c"), &temp.path().join("c.json"))?;
    assert_eq!(changed["candidate"]["reopened_game_items"], 26);
    assert_ne!(
        first["semantic_snapshot_sha256"],
        changed["semantic_snapshot_sha256"]
    );
    assert!(fs::read_to_string("fixtures/studio/practice/playfield-texture.svg")?.contains("<svg"));
    Ok(())
}
