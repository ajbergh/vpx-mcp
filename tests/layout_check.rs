//! Phase 07: layout clearance, elevation awareness, shot graph and SVG overlay.
//! Every lane, wall and device here is original and generated.
use anyhow::Result;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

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

fn machine(devices: Vec<Value>) -> Vec<u8> {
    serde_json::to_vec_pretty(&json!({
        "schema_version": 1,
        "profile": "blank",
        "format_version": 1080,
        "table": {"name": "Layout Control", "author": "VPX MCP"},
        "bounds": {"left": 0.0, "top": 0.0, "right": 953.0, "bottom": 1976.0},
        "balls": 3,
        "devices": devices,
    }))
    .expect("machine")
}

fn write(dir: &Path, bytes: &[u8]) -> Result<PathBuf> {
    let path = dir.join("machine.json");
    fs::write(&path, bytes)?;
    Ok(path)
}

fn run(design: &Path, svg: Option<&Path>) -> Result<(i32, Value, String)> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"));
    command.arg("--layout-check").arg("--design").arg(design);
    if let Some(path) = svg {
        command.arg("--svg").arg(path);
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

fn codes(report: &Value) -> Vec<String> {
    report["issues"]
        .as_array()
        .map(|issues| {
            issues
                .iter()
                .map(|issue| issue["code"].as_str().unwrap_or_default().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn lane(width: f64) -> Vec<Value> {
    vec![
        json!({"kind": "wall", "id": "wall.lane_left", "points": [[300.0, 1000.0], [300.0, 1200.0], [290.0, 1200.0], [290.0, 1000.0]], "height": 50.0}),
        json!({"kind": "wall", "id": "wall.lane_right", "points": [[300.0 + width, 1000.0], [300.0 + width + 10.0, 1000.0], [300.0 + width + 10.0, 1200.0], [300.0 + width, 1200.0]], "height": 50.0}),
    ]
}

#[test]
fn a_passable_lane_is_measured_and_its_pinched_twin_is_reported() -> Result<()> {
    let dir = tempfile::tempdir()?;

    // 70 VPU between the facing surfaces: a 50 VPU ball fits.
    let mut devices = base_devices();
    devices.extend(lane(70.0));
    let design = write(dir.path(), &machine(devices))?;
    let svg = dir.path().join("passable.svg");
    let (code, report, stderr) = run(&design, Some(&svg))?;
    assert_eq!(code, 0, "{stderr}\n{report}");
    assert_eq!(report["status"], "pass", "{report}");
    let found = codes(&report);
    assert!(!found.contains(&"narrow_lane".to_owned()), "{report}");
    assert!(report["min_gap_vpu"].as_f64().is_some());
    assert_eq!(report["shot_graph"]["complete"], true);
    assert_eq!(
        report["shot_graph"]["steps"].as_array().map(Vec::len),
        Some(5)
    );
    let text = fs::read_to_string(&svg)?;
    assert!(text.contains("wall.lane_left") && text.contains("flipper.left"));
    assert!(text.contains("<svg") && text.contains("</svg>"));
    assert_eq!(
        report["svg_bytes"].as_u64().unwrap_or(0) as usize,
        text.len()
    );
    assert_eq!(report["flipper_sweeps"].as_array().map(Vec::len), Some(2));

    // The pinched twin: 30 VPU between the same walls.
    let mut devices = base_devices();
    devices.extend(lane(30.0));
    let pinched = write(dir.path(), &machine(devices))?;
    let (_, report, _) = run(&pinched, None)?;
    let narrow: Vec<_> = report["issues"]
        .as_array()
        .expect("issues")
        .iter()
        .filter(|issue| issue["code"] == "narrow_lane")
        .collect();
    assert_eq!(narrow.len(), 1, "{report}");
    assert_eq!(
        narrow[0]["ids"],
        json!(["wall.lane_left", "wall.lane_right"])
    );
    assert!(report["min_gap_vpu"].as_f64().unwrap() < 50.0);
    assert_eq!(
        report["min_gap_pair"],
        json!(["wall.lane_left", "wall.lane_right"])
    );
    Ok(())
}

#[test]
fn a_crossing_at_separate_elevations_is_not_a_collision() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut devices = base_devices();
    // A low wall and an elevated rail that cross in plan.
    devices.push(json!({"kind": "wall", "id": "wall.low", "points": [[300.0, 900.0], [500.0, 900.0], [500.0, 920.0], [300.0, 920.0]], "height": 50.0}));
    devices.push(json!({"kind": "wall", "id": "wall.elevated", "points": [[390.0, 800.0], [410.0, 800.0], [410.0, 1000.0], [390.0, 1000.0]], "height": 110.0, "bottom": 60.0}));
    let design = write(dir.path(), &machine(devices))?;
    let (_, report, _) = run(&design, None)?;
    let found = codes(&report);
    assert!(
        found.contains(&"crossing_at_separate_elevations".to_owned()),
        "{report}"
    );
    assert!(
        !found.contains(&"overlapping_colliders".to_owned()),
        "{report}"
    );
    assert!(!found.contains(&"narrow_lane".to_owned()), "{report}");
    let crossing = report["clearances"]
        .as_array()
        .expect("clearances")
        .iter()
        .find(|clearance| clearance["a"] == "wall.low" && clearance["b"] == "wall.elevated")
        .cloned()
        .unwrap_or(Value::Null);
    assert_eq!(crossing["relation"], "separate_elevations", "{report}");
    Ok(())
}

#[test]
fn a_reversed_gate_an_overlap_and_a_bad_pivot_are_rejected() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut devices = base_devices();
    // The gate flap now points down while the exit direction is up.
    devices[3]["rotation"] = json!(90.0);
    // Two walls occupying the same space.
    devices.push(json!({"kind": "wall", "id": "wall.a", "points": [[200.0, 300.0], [300.0, 300.0], [300.0, 400.0], [200.0, 400.0]], "height": 50.0}));
    devices.push(json!({"kind": "wall", "id": "wall.b", "points": [[250.0, 320.0], [350.0, 320.0], [350.0, 420.0], [250.0, 420.0]], "height": 50.0}));
    // A pivot outside the playfield.
    devices[1]["x"] = json!(1200.0);
    let design = write(dir.path(), &machine(devices))?;
    let (code, report, _) = run(&design, None)?;
    assert_eq!(code, 3);
    let found = codes(&report);
    assert!(found.contains(&"reversed_gate".to_owned()), "{report}");
    assert!(
        found.contains(&"overlapping_colliders".to_owned()),
        "{report}"
    );
    assert!(found.contains(&"invalid_pivot".to_owned()), "{report}");
    let gate = report["issues"]
        .as_array()
        .expect("issues")
        .iter()
        .find(|issue| issue["code"] == "reversed_gate")
        .cloned()
        .unwrap_or(Value::Null);
    assert_eq!(gate["ids"], json!(["gate.shooter_exit"]));
    Ok(())
}

#[test]
fn an_incomplete_shot_path_and_invalid_designs_are_reported() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let devices: Vec<Value> = base_devices()
        .into_iter()
        .filter(|device| device["id"] != "kicker.drain")
        .collect();
    let design = write(dir.path(), &machine(devices))?;
    let (_, report, _) = run(&design, None)?;
    assert!(
        codes(&report).contains(&"disconnected_shot_path".to_owned()),
        "{report}"
    );
    assert_eq!(report["shot_graph"]["complete"], false);

    let broken = write(dir.path(), b"{not json")?;
    let (code, _, stderr) = run(&broken, None)?;
    assert_eq!(code, 2);
    assert!(stderr.contains("VPX_LAYOUT_INVALID_INPUT"), "{stderr}");

    // An existing SVG destination is never overwritten.
    let design = write(dir.path(), &machine(base_devices()))?;
    let svg = dir.path().join("existing.svg");
    fs::write(&svg, b"keep")?;
    let (code, _, stderr) = run(&design, Some(&svg))?;
    assert_eq!(code, 4);
    assert!(stderr.contains("already exists"), "{stderr}");
    assert_eq!(fs::read(&svg)?, b"keep");
    Ok(())
}

#[test]
fn round_devices_include_their_radius_in_bounds_checks() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut devices = base_devices();
    devices.push(json!({"kind": "lane_insert", "id": "lane_insert.edge", "x": 5.0, "y": 100.0, "radius": 100.0, "intensity": 1.0}));
    let design = write(dir.path(), &machine(devices))?;
    let (_, report, _) = run(&design, None)?;
    let outside: Vec<_> = report["issues"]
        .as_array()
        .expect("issues")
        .iter()
        .filter(|issue| issue["code"] == "outside_bounds")
        .collect();
    assert_eq!(outside.len(), 1, "{report}");
    assert_eq!(outside[0]["ids"], json!(["lane_insert.edge"]));

    let mut devices = base_devices();
    devices.push(json!({"kind": "lane_insert", "id": "lane_insert.center", "x": 50.0, "y": 100.0, "radius": 12.0, "intensity": 1.0}));
    let design = write(dir.path(), &machine(devices))?;
    let (_, report, _) = run(&design, None)?;
    assert!(
        !codes(&report).contains(&"outside_bounds".to_owned()),
        "{report}"
    );
    Ok(())
}

#[test]
fn slingshot_rubber_is_labeled_and_collides_in_layout() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut devices = base_devices();
    devices.push(json!({
        "kind": "rubber",
        "id": "rubber.sling",
        "points": [[360.0, 1000.0], [420.0, 1000.0], [420.0, 1080.0]],
        "height": 22.0,
        "slingshot": true,
        "points_awarded": 50
    }));
    let design = write(dir.path(), &machine(devices))?;
    let svg = dir.path().join("slingshot.svg");
    let (code, report, stderr) = run(&design, Some(&svg))?;
    assert_eq!(code, 0, "{stderr}\n{report}");
    let text = fs::read_to_string(&svg)?;
    assert!(text.contains("rubber.sling slingshot"), "{text}");
    Ok(())
}

#[test]
fn flasher_bounds_are_checked_and_flashers_do_not_collide() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut devices = base_devices();
    devices.push(json!({"kind": "flasher", "id": "flasher.edge", "x": 5.0, "y": 100.0, "radius": 100.0, "height": 50.0}));
    let design = write(dir.path(), &machine(devices))?;
    let (_, report, _) = run(&design, None)?;
    let outside: Vec<_> = report["issues"]
        .as_array()
        .expect("issues")
        .iter()
        .filter(|issue| issue["code"] == "outside_bounds")
        .collect();
    assert_eq!(outside.len(), 1, "{report}");
    assert_eq!(outside[0]["ids"], json!(["flasher.edge"]));

    let mut devices = base_devices();
    devices.push(json!({"kind": "flasher", "id": "flasher.center", "x": 50.0, "y": 100.0, "radius": 20.0, "height": 50.0}));
    let design = write(dir.path(), &machine(devices))?;
    let (code, report, stderr) = run(&design, None)?;
    assert_eq!(code, 0, "{stderr}\n{report}");
    assert!(
        !codes(&report).contains(&"outside_bounds".to_owned()),
        "{report}"
    );
    Ok(())
}

#[test]
fn gi_group_bounds_cover_both_directions_and_do_not_collide() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut devices = base_devices();
    devices.push(json!({"kind": "gi_group", "id": "gi.neg", "x": 30.0, "y": 100.0, "count": 3, "spacing": -60.0, "radius": 20.0, "intensity": 1.0}));
    let design = write(dir.path(), &machine(devices))?;
    let (_, report, _) = run(&design, None)?;
    let outside: Vec<_> = report["issues"]
        .as_array()
        .expect("issues")
        .iter()
        .filter(|issue| issue["code"] == "outside_bounds")
        .collect();
    assert_eq!(outside.len(), 1, "{report}");
    assert_eq!(outside[0]["ids"], json!(["gi.neg"]));

    let mut devices = base_devices();
    devices.push(json!({"kind": "gi_group", "id": "gi.center", "x": 300.0, "y": 100.0, "count": 3, "spacing": 60.0, "radius": 20.0, "intensity": 1.0}));
    let design = write(dir.path(), &machine(devices))?;
    let (code, report, stderr) = run(&design, None)?;
    assert_eq!(code, 0, "{stderr}\n{report}");
    assert!(
        !codes(&report).contains(&"outside_bounds".to_owned()),
        "{report}"
    );
    Ok(())
}

#[test]
fn connected_walls_and_lane_mechanisms_are_not_narrow_lanes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut devices = base_devices();
    devices.extend([
        json!({"kind": "wall", "id": "wall.a", "points": [[100.0, 100.0], [200.0, 100.0], [200.0, 110.0], [100.0, 110.0]], "height": 50.0}),
        json!({"kind": "wall", "id": "wall.b", "points": [[200.0, 100.0], [210.0, 100.0], [210.0, 200.0], [200.0, 200.0]], "height": 50.0}),
    ]);
    // Shooter lane around the plunger at x = 890 with 70 VPU clear width.
    devices.extend([
        json!({"kind": "wall", "id": "wall.lane_left", "points": [[840.0, 1500.0], [850.0, 1500.0], [850.0, 1900.0], [840.0, 1900.0]], "height": 50.0}),
        json!({"kind": "wall", "id": "wall.lane_right", "points": [[920.0, 1500.0], [930.0, 1500.0], [930.0, 1900.0], [920.0, 1900.0]], "height": 50.0}),
    ]);
    let design = write(dir.path(), &machine(devices))?;
    let (_, report, _) = run(&design, None)?;
    let narrow: Vec<_> = report["issues"]
        .as_array()
        .expect("issues")
        .iter()
        .filter(|issue| issue["code"] == "narrow_lane")
        .collect();
    for issue in &narrow {
        let ids = issue["ids"].as_array().expect("ids");
        assert!(
            !(ids.iter().any(|id| id == "wall.a") && ids.iter().any(|id| id == "wall.b")),
            "{issue}"
        );
        assert!(
            !(ids.iter().any(|id| id == "plunger.main")
                && ids
                    .iter()
                    .any(|id| id.as_str().is_some_and(|id| id.starts_with("wall.lane")))),
            "{issue}"
        );
    }
    Ok(())
}

#[test]
fn shot_graph_prefers_drain_kicker_when_trough_is_also_present() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut devices = base_devices();
    devices.push(
        json!({"kind": "trough", "id": "trough.main", "x": 600.0, "y": 1900.0, "radius": 20.0}),
    );
    let design = write(dir.path(), &machine(devices))?;
    let (_, report, _) = run(&design, None)?;
    assert_eq!(report["shot_graph"]["complete"], true);
    assert_eq!(
        report["shot_graph"]["steps"]
            .as_array()
            .expect("steps")
            .last(),
        Some(&json!("kicker.drain"))
    );
    Ok(())
}
