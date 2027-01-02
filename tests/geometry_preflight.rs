//! Deterministic generated fixtures for the bounded static geometry preflight
//! (`src/geometry_preflight.rs`). No VPX host is launched and no fixture calls
//! the module through the binary, so the test compiles the self-contained
//! module directly until the lead wires it into `main.rs`.
#[path = "../src/geometry_preflight.rs"]
mod geometry_preflight;

use geometry_preflight::{
    DEFAULT_BALL_SIZE, MAX_FINDINGS, Options, Report, codes, validate_directory,
    validate_directory_with_options,
};
use serde_json::{Value, json};
use std::{fs, path::Path};

fn write_json(path: &Path, value: &Value) -> anyhow::Result<()> {
    fs::write(path, serde_json::to_vec_pretty(value)?)?;
    Ok(())
}

fn init_tree(dir: &Path, script: Option<&str>) -> anyhow::Result<()> {
    fs::create_dir_all(dir.join("gameitems"))?;
    if let Some(script) = script {
        fs::write(dir.join("script.vbs"), script)?;
    }
    Ok(())
}

fn write_item(dir: &Path, file: &str, kind: &str, payload: Value) -> anyhow::Result<()> {
    let mut map = serde_json::Map::new();
    map.insert(kind.to_string(), payload);
    write_json(&dir.join("gameitems").join(file), &Value::Object(map))
}

fn write_index(dir: &Path, file_names: &[&str]) -> anyhow::Result<()> {
    let entries: Vec<Value> = file_names
        .iter()
        .map(|file_name| json!({"file_name": file_name}))
        .collect();
    write_json(&dir.join("gameitems.json"), &Value::Array(entries))
}

fn points(coords: &[(f64, f64)]) -> Value {
    Value::Array(
        coords
            .iter()
            .map(|(x, y)| json!({"x": x, "y": y, "z": 0.0, "smooth": false}))
            .collect(),
    )
}

fn points_smooth(coords: &[(f64, f64, bool)]) -> Value {
    Value::Array(
        coords
            .iter()
            .map(|(x, y, smooth)| json!({"x": x, "y": y, "z": 0.0, "smooth": smooth}))
            .collect(),
    )
}

fn wall_payload(name: &str, coords: &[(f64, f64)]) -> Value {
    json!({
        "name": name,
        "is_collidable": true,
        "height_bottom": 0.0,
        "height_top": 50.0,
        "drag_points": points(coords),
    })
}

fn ramp_payload(
    name: &str,
    coords: &[(f64, f64)],
    width: f64,
    height_bottom: f64,
    height_top: f64,
) -> Value {
    json!({
        "name": name,
        "is_collidable": true,
        "width_bottom": width,
        "width_top": width,
        "height_bottom": height_bottom,
        "height_top": height_top,
        "drag_points": points(coords),
    })
}

fn rectangular_wall(name: &str, left: f64, right: f64, top: f64, bottom: f64) -> Value {
    wall_payload(
        name,
        &[(left, top), (right, top), (right, bottom), (left, bottom)],
    )
}

fn codes_of(report: &Report) -> Vec<&str> {
    report
        .findings
        .iter()
        .map(|finding| finding.code.as_str())
        .collect()
}

fn has_pair(report: &Report, code: &str, first: &str, second: &str) -> bool {
    report.findings.iter().any(|finding| {
        finding.code == code
            && ((finding.object.as_deref() == Some(first)
                && finding.related_objects.iter().any(|name| name == second))
                || (finding.object.as_deref() == Some(second)
                    && finding.related_objects.iter().any(|name| name == first)))
    })
}

#[test]
fn clean_control_tree_has_no_findings() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    init_tree(dir, Some("Const BallSize = 50\r\n"))?;
    write_item(
        dir,
        "wall.CleanWall.json",
        "Wall",
        wall_payload(
            "CleanWall",
            &[
                (100.0, 100.0),
                (200.0, 100.0),
                (200.0, 300.0),
                (100.0, 300.0),
            ],
        ),
    )?;
    write_item(
        dir,
        "ramp.CleanRamp.json",
        "Ramp",
        ramp_payload(
            "CleanRamp",
            &[(500.0, 500.0), (500.0, 700.0)],
            50.0,
            0.0,
            0.0,
        ),
    )?;
    write_item(
        dir,
        "bumper.CleanBumper.json",
        "Bumper",
        json!({
            "name": "CleanBumper",
            "is_collidable": true,
            "center": {"x": 800.0, "y": 300.0},
            "radius": 40.0,
            "height_scale": 80.0,
        }),
    )?;
    write_item(
        dir,
        "flipper.CleanFlipper.json",
        "Flipper",
        json!({
            "name": "CleanFlipper",
            "center": {"x": 800.0, "y": 1200.0},
            "base_radius": 21.5,
            "end_radius": 13.0,
            "flipper_radius_max": 100.0,
            "start_angle": 121.0,
            "height": 50.0,
        }),
    )?;
    write_item(
        dir,
        "target.CleanTarget.json",
        "HitTarget",
        json!({
            "name": "CleanTarget",
            "is_collidable": true,
            "position": {"x": 1000.0, "y": 800.0, "z": 0.0},
            "size": {"x": 32.0, "y": 32.0, "z": 32.0},
            "rot_z": 0.0,
        }),
    )?;
    write_item(
        dir,
        "trigger.CleanTrigger.json",
        "Trigger",
        json!({
            "name": "CleanTrigger",
            "is_enabled": true,
            "shape": "star",
            "center": {"x": 1000.0, "y": 300.0},
            "radius": 25.0,
            "hit_height": 50.0,
            "surface": "",
        }),
    )?;
    write_index(
        dir,
        &[
            "wall.CleanWall.json",
            "ramp.CleanRamp.json",
            "bumper.CleanBumper.json",
            "flipper.CleanFlipper.json",
            "target.CleanTarget.json",
            "trigger.CleanTrigger.json",
        ],
    )?;

    let report = validate_directory(dir)?;
    assert_eq!(report.schema_version, 1);
    assert_eq!(report.status, "clean", "{report:#?}");
    assert!(report.findings.is_empty(), "{report:#?}");
    assert_eq!(report.ball_size, DEFAULT_BALL_SIZE);
    assert_eq!(report.ball_radius, 25.0);
    assert_eq!(report.runtime_tested, false);
    assert_eq!(report.counts.items, 6);
    assert_eq!(report.counts.walls, 1);
    assert_eq!(report.counts.ramps, 1);
    assert_eq!(report.counts.bumpers, 1);
    assert_eq!(report.counts.flippers, 1);
    assert_eq!(report.counts.targets, 1);
    assert_eq!(report.counts.triggers, 1);
    assert_eq!(report.counts.findings, 0);
    assert_eq!(report.counts.findings_truncated, 0);
    assert!(report.notes.iter().any(
        |note| note.contains("static geometry analysis only") && note.contains("not a physics")
    ));
    let json = serde_json::to_value(&report)?;
    assert_eq!(json["status"], "clean");
    assert_eq!(json["runtime_tested"], false);
    Ok(())
}

#[test]
fn elevated_ramp_over_low_wall_is_not_interference() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    init_tree(dir, Some("Const BallSize = 50\r\n"))?;
    write_item(
        dir,
        "wall.LowWall.json",
        "Wall",
        rectangular_wall("LowWall", 180.0, 220.0, 400.0, 600.0),
    )?;
    write_item(
        dir,
        "ramp.HighRamp.json",
        "Ramp",
        ramp_payload(
            "HighRamp",
            &[(50.0, 500.0), (350.0, 500.0)],
            40.0,
            150.0,
            150.0,
        ),
    )?;
    write_index(dir, &["wall.LowWall.json", "ramp.HighRamp.json"])?;

    let report = validate_directory(dir)?;
    assert!(report.findings.is_empty(), "{report:#?}");
    Ok(())
}

#[test]
fn ramp_interference_is_reported_for_each_collider_kind() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    init_tree(dir, Some("Const BallSize = 50\r\n"))?;
    write_item(
        dir,
        "wall.CrossWall.json",
        "Wall",
        rectangular_wall("CrossWall", 180.0, 220.0, 400.0, 600.0),
    )?;
    write_item(
        dir,
        "ramp.RampCrossWall.json",
        "Ramp",
        ramp_payload(
            "RampCrossWall",
            &[(50.0, 500.0), (350.0, 500.0)],
            40.0,
            0.0,
            0.0,
        ),
    )?;
    write_item(
        dir,
        "bumper.CrossBumper.json",
        "Bumper",
        json!({
            "name": "CrossBumper",
            "is_collidable": true,
            "center": {"x": 950.0, "y": 500.0},
            "radius": 45.0,
            "height_scale": 80.0,
        }),
    )?;
    write_item(
        dir,
        "ramp.RampCrossBumper.json",
        "Ramp",
        ramp_payload(
            "RampCrossBumper",
            &[(850.0, 500.0), (1050.0, 500.0)],
            40.0,
            0.0,
            0.0,
        ),
    )?;
    write_item(
        dir,
        "flipper.CrossFlipper.json",
        "Flipper",
        json!({
            "name": "CrossFlipper",
            "center": {"x": 1250.0, "y": 500.0},
            "base_radius": 21.5,
            "end_radius": 13.0,
            "flipper_radius_max": 100.0,
            "start_angle": 121.0,
            "height": 50.0,
        }),
    )?;
    write_item(
        dir,
        "ramp.RampCrossFlipper.json",
        "Ramp",
        ramp_payload(
            "RampCrossFlipper",
            &[(1150.0, 500.0), (1350.0, 500.0)],
            40.0,
            0.0,
            0.0,
        ),
    )?;
    write_item(
        dir,
        "target.CrossTarget.json",
        "HitTarget",
        json!({
            "name": "CrossTarget",
            "is_collidable": true,
            "position": {"x": 1550.0, "y": 500.0, "z": 0.0},
            "size": {"x": 32.0, "y": 32.0, "z": 32.0},
            "rot_z": 0.0,
        }),
    )?;
    write_item(
        dir,
        "ramp.RampCrossTarget.json",
        "Ramp",
        ramp_payload(
            "RampCrossTarget",
            &[(1450.0, 500.0), (1650.0, 500.0)],
            40.0,
            0.0,
            0.0,
        ),
    )?;
    write_item(
        dir,
        "ramp.RampCrossRampA.json",
        "Ramp",
        ramp_payload(
            "RampCrossRampA",
            &[(500.0, 800.0), (700.0, 800.0)],
            40.0,
            0.0,
            0.0,
        ),
    )?;
    write_item(
        dir,
        "ramp.RampCrossRampB.json",
        "Ramp",
        ramp_payload(
            "RampCrossRampB",
            &[(600.0, 700.0), (600.0, 900.0)],
            40.0,
            0.0,
            0.0,
        ),
    )?;
    write_index(
        dir,
        &[
            "wall.CrossWall.json",
            "ramp.RampCrossWall.json",
            "bumper.CrossBumper.json",
            "ramp.RampCrossBumper.json",
            "flipper.CrossFlipper.json",
            "ramp.RampCrossFlipper.json",
            "target.CrossTarget.json",
            "ramp.RampCrossTarget.json",
            "ramp.RampCrossRampA.json",
            "ramp.RampCrossRampB.json",
        ],
    )?;

    let report = validate_directory(dir)?;
    let code = codes::RAMP_COLLIDER_INTERFERENCE;
    assert!(
        has_pair(&report, code, "RampCrossWall", "CrossWall"),
        "{report:#?}"
    );
    assert!(
        has_pair(&report, code, "RampCrossBumper", "CrossBumper"),
        "{report:#?}"
    );
    assert!(
        has_pair(&report, code, "RampCrossFlipper", "CrossFlipper"),
        "{report:#?}"
    );
    assert!(
        has_pair(&report, code, "RampCrossTarget", "CrossTarget"),
        "{report:#?}"
    );
    assert!(
        has_pair(&report, code, "RampCrossRampA", "RampCrossRampB"),
        "{report:#?}"
    );
    let interference: Vec<_> = report
        .findings
        .iter()
        .filter(|finding| finding.code == code)
        .collect();
    assert_eq!(interference.len(), 5, "{report:#?}");

    for finding in &interference {
        assert!(
            finding.message.contains("Z ramp") && finding.message.contains("VPU vs"),
            "interference messages must include the compared Z ranges: {}",
            finding.message
        );
    }
    Ok(())
}

#[test]
fn smooth_endpoints_self_intersections_and_spline_deviation_are_reported() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    init_tree(dir, Some("Const BallSize = 50\r\n"))?;
    write_item(
        dir,
        "ramp.RampSmoothEnd.json",
        "Ramp",
        json!({
            "name": "RampSmoothEnd",
            "width_bottom": 30.0,
            "width_top": 30.0,
            "height_bottom": 0.0,
            "height_top": 0.0,
            "drag_points": points_smooth(&[(100.0, 100.0, true), (300.0, 100.0, false)]),
        }),
    )?;
    write_item(
        dir,
        "wall.WallSmoothEnd.json",
        "Wall",
        json!({
            "name": "WallSmoothEnd",
            "drag_points": points_smooth(&[
                (500.0, 100.0, false),
                (600.0, 100.0, false),
                (600.0, 300.0, false),
                (500.0, 300.0, true),
            ]),
        }),
    )?;
    write_item(
        dir,
        "ramp.RampBow.json",
        "Ramp",
        ramp_payload(
            "RampBow",
            &[
                (900.0, 100.0),
                (1100.0, 200.0),
                (1100.0, 100.0),
                (900.0, 200.0),
            ],
            30.0,
            0.0,
            0.0,
        ),
    )?;
    write_item(
        dir,
        "wall.WallBow.json",
        "Wall",
        wall_payload(
            "WallBow",
            &[
                (1300.0, 100.0),
                (1500.0, 200.0),
                (1500.0, 100.0),
                (1300.0, 200.0),
            ],
        ),
    )?;
    write_item(
        dir,
        "ramp.RampSplineOvershoot.json",
        "Ramp",
        json!({
            "name": "RampSplineOvershoot",
            "width_bottom": 30.0,
            "width_top": 30.0,
            "height_bottom": 0.0,
            "height_top": 0.0,
            "drag_points": points_smooth(&[
                (100.0, 500.0, false),
                (300.0, 500.0, true),
                (300.0, 520.0, true),
                (100.0, 520.0, false),
            ]),
        }),
    )?;
    write_item(
        dir,
        "ramp.CleanSmoothRamp.json",
        "Ramp",
        json!({
            "name": "CleanSmoothRamp",
            "width_bottom": 30.0,
            "width_top": 30.0,
            "height_bottom": 0.0,
            "height_top": 0.0,
            "drag_points": points_smooth(&[
                (100.0, 900.0, false),
                (300.0, 900.0, true),
                (500.0, 920.0, true),
                (700.0, 900.0, false),
            ]),
        }),
    )?;
    write_index(
        dir,
        &[
            "ramp.RampSmoothEnd.json",
            "wall.WallSmoothEnd.json",
            "ramp.RampBow.json",
            "wall.WallBow.json",
            "ramp.RampSplineOvershoot.json",
            "ramp.CleanSmoothRamp.json",
        ],
    )?;

    let report = validate_directory(dir)?;
    let found = codes_of(&report);
    assert!(
        report.findings.iter().any(|finding| {
            finding.code == codes::RAMP_ENDPOINT_SMOOTH
                && finding.object.as_deref() == Some("RampSmoothEnd")
        }),
        "{report:#?}"
    );
    assert!(
        report.findings.iter().any(|finding| {
            finding.code == codes::WALL_ENDPOINT_SMOOTH
                && finding.object.as_deref() == Some("WallSmoothEnd")
        }),
        "{report:#?}"
    );
    assert!(
        report.findings.iter().any(|finding| {
            finding.code == codes::RAMP_SELF_INTERSECTION
                && finding.object.as_deref() == Some("RampBow")
        }),
        "{report:#?}"
    );
    assert!(
        report.findings.iter().any(|finding| {
            finding.code == codes::WALL_SELF_INTERSECTION
                && finding.object.as_deref() == Some("WallBow")
        }),
        "{report:#?}"
    );
    assert!(
        report.findings.iter().any(|finding| {
            finding.code == codes::RAMP_SPLINE_DEVIATION
                && finding.object.as_deref() == Some("RampSplineOvershoot")
        }),
        "{report:#?}"
    );
    assert!(
        !report
            .findings
            .iter()
            .any(|finding| finding.object.as_deref() == Some("CleanSmoothRamp")),
        "gentle smooth control must stay clean: {report:#?} {found:?}"
    );
    Ok(())
}

#[test]
fn narrow_gaps_below_ball_size_are_reported_without_flagging_passable_lanes() -> anyhow::Result<()>
{
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    init_tree(dir, Some("Const BallSize = 50\r\n"))?;
    // Defect lane: 30 VPU between wall faces.
    write_item(
        dir,
        "wall.GapLeft.json",
        "Wall",
        rectangular_wall("GapLeft", 100.0, 140.0, 100.0, 300.0),
    )?;
    write_item(
        dir,
        "wall.GapRight.json",
        "Wall",
        rectangular_wall("GapRight", 170.0, 210.0, 100.0, 300.0),
    )?;
    // Clean control lane: 70 VPU between wall faces.
    write_item(
        dir,
        "wall.CleanLaneLeft.json",
        "Wall",
        rectangular_wall("CleanLaneLeft", 400.0, 440.0, 100.0, 300.0),
    )?;
    write_item(
        dir,
        "wall.CleanLaneRight.json",
        "Wall",
        rectangular_wall("CleanLaneRight", 510.0, 550.0, 100.0, 300.0),
    )?;
    // Bumper-to-wall gap: wall face at x=700, bumper radius 30 at x=740 => 10.
    write_item(
        dir,
        "wall.NearBumperWall.json",
        "Wall",
        rectangular_wall("NearBumperWall", 650.0, 700.0, 100.0, 300.0),
    )?;
    write_item(
        dir,
        "bumper.NearBumper.json",
        "Bumper",
        json!({
            "name": "NearBumper",
            "center": {"x": 740.0, "y": 200.0},
            "radius": 30.0,
            "height_scale": 80.0,
        }),
    )?;
    // Target-to-wall gap: wall face at x=950, target left face at 954 => 4.
    write_item(
        dir,
        "wall.NearTargetWall.json",
        "Wall",
        rectangular_wall("NearTargetWall", 900.0, 950.0, 100.0, 300.0),
    )?;
    write_item(
        dir,
        "target.NearTarget.json",
        "HitTarget",
        json!({
            "name": "NearTarget",
            "position": {"x": 970.0, "y": 200.0, "z": 0.0},
            "size": {"x": 32.0, "y": 32.0, "z": 32.0},
            "rot_z": 0.0,
        }),
    )?;
    // Flipper-to-wall gap: wall face at x=1150, flipper center x=1220 radius 21.5 => 48.5.
    write_item(
        dir,
        "wall.NearFlipperWall.json",
        "Wall",
        rectangular_wall("NearFlipperWall", 1100.0, 1150.0, 100.0, 300.0),
    )?;
    write_item(
        dir,
        "flipper.NearFlipper.json",
        "Flipper",
        json!({
            "name": "NearFlipper",
            "center": {"x": 1220.0, "y": 200.0},
            "base_radius": 21.5,
            "end_radius": 13.0,
            "flipper_radius_max": 100.0,
            "start_angle": 121.0,
            "height": 50.0,
        }),
    )?;
    // Ramp side gap: ramp left side at 1480 (half width 20 at x=1500), wall face at 1450 => 30.
    write_item(
        dir,
        "wall.RampNearWallSide.json",
        "Wall",
        rectangular_wall("RampNearWallSide", 1380.0, 1450.0, 100.0, 400.0),
    )?;
    write_item(
        dir,
        "ramp.RampNearWall.json",
        "Ramp",
        ramp_payload(
            "RampNearWall",
            &[(1500.0, 100.0), (1500.0, 400.0)],
            40.0,
            0.0,
            0.0,
        ),
    )?;
    write_index(
        dir,
        &[
            "wall.GapLeft.json",
            "wall.GapRight.json",
            "wall.CleanLaneLeft.json",
            "wall.CleanLaneRight.json",
            "wall.NearBumperWall.json",
            "bumper.NearBumper.json",
            "wall.NearTargetWall.json",
            "target.NearTarget.json",
            "wall.NearFlipperWall.json",
            "flipper.NearFlipper.json",
            "wall.RampNearWallSide.json",
            "ramp.RampNearWall.json",
        ],
    )?;

    let report = validate_directory(dir)?;
    let code = codes::COLLIDER_NARROW_GAP;
    assert!(
        has_pair(&report, code, "GapLeft", "GapRight"),
        "{report:#?}"
    );
    assert!(
        has_pair(&report, code, "NearBumperWall", "NearBumper"),
        "{report:#?}"
    );
    assert!(
        has_pair(&report, code, "NearTargetWall", "NearTarget"),
        "{report:#?}"
    );
    assert!(
        has_pair(&report, code, "NearFlipperWall", "NearFlipper"),
        "{report:#?}"
    );
    assert!(
        has_pair(&report, code, "RampNearWallSide", "RampNearWall"),
        "{report:#?}"
    );
    assert!(
        !has_pair(&report, code, "CleanLaneLeft", "CleanLaneRight"),
        "70 VPU passable lane must not be a narrow gap: {report:#?}"
    );
    assert!(
        !report
            .findings
            .iter()
            .any(|finding| finding.code == codes::RAMP_COLLIDER_INTERFERENCE),
        "30 VPU ramp side clearance is a narrow gap, not ball-radius interference: {report:#?}"
    );

    let gap_findings: Vec<_> = report
        .findings
        .iter()
        .filter(|finding| finding.code == code)
        .collect();
    assert!(
        gap_findings
            .iter()
            .any(|finding| finding.message.contains("Z wall")),
        "narrow-gap messages must include the compared Z ranges: {report:#?}"
    );
    Ok(())
}

#[test]
fn degenerate_collinear_and_duplicate_walls_are_reported() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    init_tree(dir, Some("Const BallSize = 50\r\n"))?;
    write_item(
        dir,
        "wall.TwoPoint.json",
        "Wall",
        wall_payload("TwoPoint", &[(100.0, 100.0), (300.0, 100.0)]),
    )?;
    write_item(
        dir,
        "wall.Collinear.json",
        "Wall",
        wall_payload(
            "Collinear",
            &[
                (500.0, 100.0),
                (600.0, 100.0),
                (700.0, 100.0),
                (800.0, 100.0),
            ],
        ),
    )?;
    write_item(
        dir,
        "wall.DupA.json",
        "Wall",
        rectangular_wall("DupA", 1000.0, 1100.0, 100.0, 200.0),
    )?;
    write_item(
        dir,
        "wall.DupB.json",
        "Wall",
        wall_payload(
            "DupB",
            &[
                (1100.0, 100.0),
                (1100.0, 200.0),
                (1000.0, 200.0),
                (1000.0, 100.0),
            ],
        ),
    )?;
    write_item(
        dir,
        "wall.DupPoints.json",
        "Wall",
        wall_payload(
            "DupPoints",
            &[
                (2000.0, 100.0),
                (2100.0, 100.0),
                (2100.0, 100.0),
                (2100.0, 200.0),
                (2000.0, 200.0),
            ],
        ),
    )?;
    write_item(
        dir,
        "wall.DupTwoA.json",
        "Wall",
        wall_payload("DupTwoA", &[(1200.0, 500.0), (1400.0, 500.0)]),
    )?;
    write_item(
        dir,
        "wall.DupTwoB.json",
        "Wall",
        wall_payload("DupTwoB", &[(1200.0, 500.0), (1400.0, 500.0)]),
    )?;
    write_index(
        dir,
        &[
            "wall.TwoPoint.json",
            "wall.Collinear.json",
            "wall.DupA.json",
            "wall.DupB.json",
            "wall.DupPoints.json",
            "wall.DupTwoA.json",
            "wall.DupTwoB.json",
        ],
    )?;

    let report = validate_directory(dir)?;
    let found = codes_of(&report);
    let two_point = report
        .findings
        .iter()
        .find(|finding| {
            finding.code == codes::WALL_DEGENERATE_TWO_POINT
                && finding.object.as_deref() == Some("TwoPoint")
        })
        .unwrap_or_else(|| panic!("two-point wall finding missing: {report:#?}"));
    assert_eq!(two_point.severity, "warning", "{two_point:#?}");
    assert!(
        two_point.fix.contains("to enclose a polygon add points"),
        "two-point wall fix must include a concrete example: {}",
        two_point.fix
    );
    assert!(
        report.findings.iter().any(|finding| {
            finding.code == codes::WALL_COLLINEAR_ZERO_THICKNESS
                && finding.object.as_deref() == Some("Collinear")
        }),
        "{report:#?}"
    );
    assert!(has_pair(
        &report,
        codes::WALL_DUPLICATE_GEOMETRY,
        "DupA",
        "DupB"
    ));
    assert!(
        report.findings.iter().any(|finding| {
            finding.code == codes::WALL_DUPLICATE_POINTS
                && finding.object.as_deref() == Some("DupPoints")
        }),
        "{report:#?}"
    );
    let dup_findings: Vec<_> = report
        .findings
        .iter()
        .filter(|finding| finding.object.as_deref() == Some("DupPoints"))
        .collect();
    assert_eq!(dup_findings.len(), 1, "{report:#?}");
    assert_eq!(dup_findings[0].code, codes::WALL_DUPLICATE_POINTS);
    assert_eq!(dup_findings[0].severity, "warning");
    assert!(
        !report.findings.iter().any(|finding| {
            finding.code == codes::WALL_SELF_INTERSECTION
                && finding.object.as_deref() == Some("DupPoints")
        }),
        "adjacent duplicate points must not report a false self-intersection: {report:#?}"
    );
    assert!(has_pair(
        &report,
        codes::WALL_DUPLICATE_GEOMETRY,
        "DupTwoA",
        "DupTwoB"
    ));
    assert!(found.contains(&codes::WALL_DEGENERATE_TWO_POINT));
    Ok(())
}

#[test]
fn trigger_hit_height_below_nearby_elevated_ramp_is_reported() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    init_tree(dir, Some("Const BallSize = 50\r\n"))?;
    write_item(
        dir,
        "ramp.ElevatedRamp.json",
        "Ramp",
        ramp_payload(
            "ElevatedRamp",
            &[(100.0, 100.0), (500.0, 100.0)],
            60.0,
            120.0,
            120.0,
        ),
    )?;
    write_item(
        dir,
        "trigger.LowTrigger.json",
        "Trigger",
        json!({
            "name": "LowTrigger",
            "is_enabled": true,
            "shape": "wire_a",
            "radius": 25.0,
            "hit_height": 50.0,
            "surface": "",
            "drag_points": points(&[(250.0, 80.0), (290.0, 80.0), (270.0, 120.0)]),
        }),
    )?;
    write_item(
        dir,
        "trigger.TallTrigger.json",
        "Trigger",
        json!({
            "name": "TallTrigger",
            "is_enabled": true,
            "shape": "wire_a",
            "radius": 25.0,
            "hit_height": 160.0,
            "surface": "",
            "drag_points": points(&[(320.0, 80.0), (360.0, 80.0), (340.0, 120.0)]),
        }),
    )?;
    write_item(
        dir,
        "trigger.OnSurfaceTrigger.json",
        "Trigger",
        json!({
            "name": "OnSurfaceTrigger",
            "is_enabled": true,
            "shape": "star",
            "center": {"x": 420.0, "y": 100.0},
            "radius": 25.0,
            "hit_height": 50.0,
            "surface": "ElevatedRamp",
        }),
    )?;
    write_item(
        dir,
        "trigger.FarTrigger.json",
        "Trigger",
        json!({
            "name": "FarTrigger",
            "is_enabled": true,
            "shape": "star",
            "center": {"x": 800.0, "y": 800.0},
            "radius": 25.0,
            "hit_height": 50.0,
            "surface": "",
        }),
    )?;
    write_index(
        dir,
        &[
            "ramp.ElevatedRamp.json",
            "trigger.LowTrigger.json",
            "trigger.TallTrigger.json",
            "trigger.OnSurfaceTrigger.json",
            "trigger.FarTrigger.json",
        ],
    )?;

    let report = validate_directory(dir)?;
    let trigger_findings: Vec<_> = report
        .findings
        .iter()
        .filter(|finding| finding.code == codes::TRIGGER_HIT_HEIGHT_BELOW_RAMP)
        .collect();
    assert_eq!(trigger_findings.len(), 1, "{report:#?}");
    assert_eq!(trigger_findings[0].object.as_deref(), Some("LowTrigger"));
    assert!(
        trigger_findings[0]
            .related_objects
            .iter()
            .any(|name| name == "ElevatedRamp")
    );
    Ok(())
}

#[test]
fn ball_size_script_override_and_default_control_gap_clearance() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    init_tree(dir, None)?;
    // 45 VPU gap between wall faces.
    write_item(
        dir,
        "wall.Left.json",
        "Wall",
        rectangular_wall("Left", 100.0, 140.0, 100.0, 300.0),
    )?;
    write_item(
        dir,
        "wall.Right.json",
        "Wall",
        rectangular_wall("Right", 185.0, 225.0, 100.0, 300.0),
    )?;
    write_index(dir, &["wall.Left.json", "wall.Right.json"])?;

    let default_report = validate_directory(dir)?;
    assert_eq!(default_report.ball_size, 50.0);
    assert!(
        default_report
            .findings
            .iter()
            .any(|finding| finding.code == codes::COLLIDER_NARROW_GAP)
    );

    fs::write(
        dir.join("script.vbs"),
        "Const BallSize = 40\r\n' Const BallSize = 200\r\n",
    )?;
    let small_report = validate_directory(dir)?;
    assert_eq!(small_report.ball_size, 40.0);
    assert!(
        !small_report
            .findings
            .iter()
            .any(|finding| finding.code == codes::COLLIDER_NARROW_GAP)
    );

    fs::write(dir.join("script.vbs"), "const ballsize=80\r\n")?;
    let large_report = validate_directory(dir)?;
    assert_eq!(large_report.ball_size, 80.0);
    assert!(
        large_report
            .findings
            .iter()
            .any(|finding| finding.code == codes::COLLIDER_NARROW_GAP)
    );
    Ok(())
}

#[test]
fn report_is_deterministic_and_findings_are_bounded() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    init_tree(dir, Some("Const BallSize = 50\r\n"))?;
    let total = MAX_FINDINGS + 10;
    let mut files = Vec::new();
    for index in 0..total {
        let name = format!("Short{index:03}");
        let file = format!("wall.Short{index:03}.json");
        write_item(
            dir,
            &file,
            "Wall",
            wall_payload(
                &name,
                &[
                    (100.0 + index as f64 * 10.0, 100.0),
                    (150.0 + index as f64 * 10.0, 100.0),
                ],
            ),
        )?;
        files.push(file);
    }
    let file_refs: Vec<&str> = files.iter().map(String::as_str).collect();
    write_index(dir, &file_refs)?;

    let first = validate_directory(dir)?;
    let second = validate_directory(dir)?;
    assert_eq!(first.findings.len(), MAX_FINDINGS);
    assert_eq!(first.counts.findings, total);
    assert_eq!(first.counts.findings_truncated, total - MAX_FINDINGS);
    assert_eq!(first.status, "findings");
    assert_eq!(
        serde_json::to_string(&first)?,
        serde_json::to_string(&second)?
    );
    Ok(())
}

/// Reviewer regression: qualified Const declarations are parsed, and the first
/// declaration wins consistently with the documented behavior.
#[test]
fn qualified_ball_size_const_is_parsed_and_first_value_wins() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    init_tree(dir, None)?;
    for declaration in [
        "Private Const BallSize = 40",
        "Public Const BallSize = 40",
        "Global Const BallSize = 40",
        "Public  Const BallSize = 40",
        "Private\tConst BallSize = 40",
    ] {
        fs::write(
            dir.join("script.vbs"),
            format!("{declaration}\r\nConst BallSize = 80\r\n"),
        )?;
        let report = validate_directory(dir)?;
        assert_eq!(
            report.ball_size, 40.0,
            "declaration={declaration:?} report={report:#?}"
        );
    }
    Ok(())
}

/// Reviewer regression: validate_vpx expands a real (.vpx) table and reports
/// the same geometry preflight findings as the directory path.
#[test]
fn validate_vpx_reads_table_and_reports_geometry_defect() -> anyhow::Result<()> {
    use vpin::vpx::gameitem::{GameItemEnum, dragpoint::DragPoint};
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("BadGeometry.vpx");
    vpin::vpx::new_minimal_vpx(&path)?;
    let mut table = vpin::vpx::read(&path)?;
    let mut wall = vpin::vpx::gameitem::wall::Wall::default();
    wall.name = "BadWall".into();
    wall.is_collidable = true;
    wall.height_bottom = 0.0;
    wall.height_top = 50.0;
    wall.drag_points = vec![
        DragPoint {
            x: 0.0,
            y: 0.0,
            ..Default::default()
        },
        DragPoint {
            x: 0.0,
            y: 0.0,
            ..Default::default()
        },
        DragPoint {
            x: 100.0,
            y: 0.0,
            ..Default::default()
        },
        DragPoint {
            x: 0.0,
            y: 100.0,
            ..Default::default()
        },
    ];
    table.add_game_item(GameItemEnum::Wall(wall));
    table.gamedata.gameitems_size = table.gameitems.len() as u32;
    vpin::vpx::write(&path, &table)?;
    let report = geometry_preflight::validate_vpx(&path)?;
    assert!(
        report
            .findings
            .iter()
            .any(|finding| finding.code == codes::WALL_DUPLICATE_POINTS),
        "report={report:#?}"
    );
    Ok(())
}

#[test]
fn broad_trigger_footprints_cover_high_end_of_rising_ramp() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    init_tree(dir, Some("Const BallSize = 50\r\n"))?;
    write_item(
        dir,
        "ramp.RisingRamp.json",
        "Ramp",
        ramp_payload(
            "RisingRamp",
            &[(100.0, 100.0), (500.0, 100.0)],
            40.0,
            0.0,
            200.0,
        ),
    )?;
    write_item(
        dir,
        "trigger.BroadPolygon.json",
        "Trigger",
        json!({
            "name": "BroadPolygon",
            "is_enabled": true,
            "shape": "wire_a",
            "radius": 25.0,
            "hit_height": 130.0,
            "surface": "",
            "drag_points": points(&[
                (100.0, 50.0),
                (500.0, 50.0),
                (500.0, 150.0),
                (100.0, 150.0),
            ]),
        }),
    )?;
    write_item(
        dir,
        "trigger.BroadCircle.json",
        "Trigger",
        json!({
            "name": "BroadCircle",
            "is_enabled": true,
            "shape": "star",
            "center": {"x": 100.0, "y": 100.0},
            "radius": 450.0,
            "hit_height": 130.0,
            "surface": "",
        }),
    )?;
    write_index(
        dir,
        &[
            "ramp.RisingRamp.json",
            "trigger.BroadPolygon.json",
            "trigger.BroadCircle.json",
        ],
    )?;

    let report = validate_directory(dir)?;
    for trigger in ["BroadPolygon", "BroadCircle"] {
        assert!(
            report.findings.iter().any(|finding| {
                finding.code == codes::TRIGGER_HIT_HEIGHT_BELOW_RAMP
                    && finding.object.as_deref() == Some(trigger)
                    && finding
                        .related_objects
                        .iter()
                        .any(|name| name == "RisingRamp")
            }),
            "{trigger} must report the high ramp section: {report:#?}"
        );
    }
    Ok(())
}

#[test]
fn sloped_ramp_z_overlap_is_local_to_the_contact_point() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    init_tree(dir, Some("Const BallSize = 50\r\n"))?;
    let slope = |name: &str, x0: f64, x1: f64| {
        ramp_payload(name, &[(x0, 100.0), (x1, 100.0)], 40.0, 0.0, 200.0)
    };
    write_item(
        dir,
        "ramp.HighCross.json",
        "Ramp",
        slope("HighCross", 100.0, 500.0),
    )?;
    write_item(
        dir,
        "wall.HighCrossWall.json",
        "Wall",
        rectangular_wall("HighCrossWall", 440.0, 460.0, 120.0, 80.0),
    )?;
    write_item(
        dir,
        "ramp.LowHit.json",
        "Ramp",
        slope("LowHit", 700.0, 1100.0),
    )?;
    write_item(
        dir,
        "wall.LowHitWall.json",
        "Wall",
        rectangular_wall("LowHitWall", 720.0, 740.0, 120.0, 80.0),
    )?;
    write_item(
        dir,
        "ramp.SideHigh.json",
        "Ramp",
        slope("SideHigh", 1300.0, 1700.0),
    )?;
    write_item(
        dir,
        "wall.SideHighWall.json",
        "Wall",
        rectangular_wall("SideHighWall", 1650.0, 1690.0, 200.0, 150.0),
    )?;
    write_item(
        dir,
        "ramp.SideLow.json",
        "Ramp",
        slope("SideLow", 1900.0, 2300.0),
    )?;
    write_item(
        dir,
        "wall.SideLowWall.json",
        "Wall",
        rectangular_wall("SideLowWall", 1900.0, 1940.0, 200.0, 150.0),
    )?;
    write_index(
        dir,
        &[
            "ramp.HighCross.json",
            "wall.HighCrossWall.json",
            "ramp.LowHit.json",
            "wall.LowHitWall.json",
            "ramp.SideHigh.json",
            "wall.SideHighWall.json",
            "ramp.SideLow.json",
            "wall.SideLowWall.json",
        ],
    )?;

    let report = validate_directory(dir)?;
    assert!(
        has_pair(
            &report,
            codes::RAMP_COLLIDER_INTERFERENCE,
            "LowHit",
            "LowHitWall"
        ),
        "low-end crossing must still report interference: {report:#?}"
    );
    assert!(
        has_pair(
            &report,
            codes::COLLIDER_NARROW_GAP,
            "SideLow",
            "SideLowWall"
        ),
        "low-end side gap must still report a narrow gap: {report:#?}"
    );
    assert!(
        !has_pair(
            &report,
            codes::RAMP_COLLIDER_INTERFERENCE,
            "HighCross",
            "HighCrossWall"
        ),
        "high-end wall below the local ramp floor must not interfere: {report:#?}"
    );
    assert!(
        !has_pair(
            &report,
            codes::COLLIDER_NARROW_GAP,
            "SideHigh",
            "SideHighWall"
        ),
        "high-end side wall below the local ramp floor must not be a narrow gap: {report:#?}"
    );
    Ok(())
}

#[test]
fn elevated_bumper_and_flipper_use_surface_base_height() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    init_tree(dir, Some("Const BallSize = 50\r\n"))?;
    write_item(
        dir,
        "wall.ElevatedSurface.json",
        "Wall",
        json!({
            "name": "ElevatedSurface",
            "is_collidable": true,
            "height_bottom": 100.0,
            "height_top": 100.0,
            "drag_points": points(&[
                (100.0, 100.0),
                (200.0, 100.0),
                (200.0, 200.0),
                (100.0, 200.0),
            ]),
        }),
    )?;
    // Elevated bumper: base 100 + height 80 clears a low wall at z 0..50.
    write_item(
        dir,
        "wall.LowBumperWall.json",
        "Wall",
        rectangular_wall("LowBumperWall", 500.0, 540.0, 300.0, 100.0),
    )?;
    write_item(
        dir,
        "bumper.ElevatedBumper.json",
        "Bumper",
        json!({
            "name": "ElevatedBumper",
            "is_collidable": true,
            "center": {"x": 580.0, "y": 200.0},
            "radius": 30.0,
            "height_scale": 80.0,
            "surface": "ElevatedSurface",
        }),
    )?;
    write_item(
        dir,
        "wall.PlayfieldBumperWall.json",
        "Wall",
        rectangular_wall("PlayfieldBumperWall", 700.0, 740.0, 300.0, 100.0),
    )?;
    write_item(
        dir,
        "bumper.PlayfieldBumper.json",
        "Bumper",
        json!({
            "name": "PlayfieldBumper",
            "is_collidable": true,
            "center": {"x": 780.0, "y": 200.0},
            "radius": 30.0,
            "height_scale": 80.0,
            "surface": "",
        }),
    )?;
    // Elevated flipper: base 100 + height 50 clears a low wall at z 0..50.
    write_item(
        dir,
        "wall.LowFlipperWall.json",
        "Wall",
        rectangular_wall("LowFlipperWall", 1000.0, 1040.0, 250.0, 150.0),
    )?;
    write_item(
        dir,
        "flipper.ElevatedFlipper.json",
        "Flipper",
        json!({
            "name": "ElevatedFlipper",
            "is_enabled": true,
            "center": {"x": 1080.0, "y": 200.0},
            "base_radius": 21.5,
            "end_radius": 13.0,
            "flipper_radius_max": 100.0,
            "start_angle": 180.0,
            "height": 50.0,
            "surface": "ElevatedSurface",
        }),
    )?;
    write_item(
        dir,
        "wall.PlayfieldFlipperWall.json",
        "Wall",
        rectangular_wall("PlayfieldFlipperWall", 1300.0, 1340.0, 250.0, 150.0),
    )?;
    write_item(
        dir,
        "flipper.PlayfieldFlipper.json",
        "Flipper",
        json!({
            "name": "PlayfieldFlipper",
            "is_enabled": true,
            "center": {"x": 1380.0, "y": 200.0},
            "base_radius": 21.5,
            "end_radius": 13.0,
            "flipper_radius_max": 100.0,
            "start_angle": 180.0,
            "height": 50.0,
            "surface": "",
        }),
    )?;
    write_index(
        dir,
        &[
            "wall.ElevatedSurface.json",
            "wall.LowBumperWall.json",
            "bumper.ElevatedBumper.json",
            "wall.PlayfieldBumperWall.json",
            "bumper.PlayfieldBumper.json",
            "wall.LowFlipperWall.json",
            "flipper.ElevatedFlipper.json",
            "wall.PlayfieldFlipperWall.json",
            "flipper.PlayfieldFlipper.json",
        ],
    )?;

    let report = validate_directory(dir)?;
    assert!(
        has_pair(
            &report,
            codes::COLLIDER_NARROW_GAP,
            "PlayfieldBumperWall",
            "PlayfieldBumper"
        ),
        "playfield bumper must overlap the low wall in Z: {report:#?}"
    );
    assert!(
        has_pair(
            &report,
            codes::COLLIDER_NARROW_GAP,
            "PlayfieldFlipperWall",
            "PlayfieldFlipper"
        ),
        "playfield flipper must overlap the low wall in Z: {report:#?}"
    );
    assert!(
        !has_pair(
            &report,
            codes::COLLIDER_NARROW_GAP,
            "LowBumperWall",
            "ElevatedBumper"
        ),
        "elevated bumper must use surface base height: {report:#?}"
    );
    assert!(
        !has_pair(
            &report,
            codes::COLLIDER_NARROW_GAP,
            "LowFlipperWall",
            "ElevatedFlipper"
        ),
        "elevated flipper must use surface base height: {report:#?}"
    );
    Ok(())
}

#[test]
fn wire_ramp_widths_respect_ramp_type() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    init_tree(dir, Some("Const BallSize = 50\r\n"))?;
    let wire_ramp = |name: &str, y: f64, ramp_type: &str, diameter: f64, spacing: f64| {
        json!({
            "name": name,
            "is_collidable": true,
            "ramp_type": ramp_type,
            "width_bottom": 40.0,
            "width_top": 40.0,
            "wire_diameter": diameter,
            "wire_distance_x": spacing,
            "height_bottom": 0.0,
            "height_top": 0.0,
            "drag_points": points(&[(100.0, y), (300.0, y)]),
        })
    };
    write_item(
        dir,
        "ramp.OneWireClean.json",
        "Ramp",
        wire_ramp("OneWireClean", 100.0, "one_wire", 10.0, 38.0),
    )?;
    write_item(
        dir,
        "wall.OneWireCleanWall.json",
        "Wall",
        rectangular_wall("OneWireCleanWall", 100.0, 300.0, 200.0, 160.0),
    )?;
    write_item(
        dir,
        "ramp.OneWireDefect.json",
        "Ramp",
        wire_ramp("OneWireDefect", 400.0, "one_wire", 10.0, 38.0),
    )?;
    write_item(
        dir,
        "wall.OneWireDefectWall.json",
        "Wall",
        rectangular_wall("OneWireDefectWall", 100.0, 300.0, 472.0, 432.0),
    )?;
    write_item(
        dir,
        "ramp.FourWireClean.json",
        "Ramp",
        wire_ramp("FourWireClean", 700.0, "four_wire", 8.0, 80.0),
    )?;
    write_item(
        dir,
        "wall.FourWireCleanWall.json",
        "Wall",
        rectangular_wall("FourWireCleanWall", 100.0, 300.0, 835.0, 795.0),
    )?;
    write_item(
        dir,
        "ramp.FourWireDefect.json",
        "Ramp",
        wire_ramp("FourWireDefect", 1000.0, "four_wire", 8.0, 80.0),
    )?;
    write_item(
        dir,
        "wall.FourWireDefectWall.json",
        "Wall",
        rectangular_wall("FourWireDefectWall", 100.0, 300.0, 1112.0, 1072.0),
    )?;
    write_index(
        dir,
        &[
            "ramp.OneWireClean.json",
            "wall.OneWireCleanWall.json",
            "ramp.OneWireDefect.json",
            "wall.OneWireDefectWall.json",
            "ramp.FourWireClean.json",
            "wall.FourWireCleanWall.json",
            "ramp.FourWireDefect.json",
            "wall.FourWireDefectWall.json",
        ],
    )?;

    let report = validate_directory(dir)?;
    assert!(
        !has_pair(
            &report,
            codes::COLLIDER_NARROW_GAP,
            "OneWireClean",
            "OneWireCleanWall"
        ),
        "one-wire ramp uses wire_diameter, so this gap is clean: {report:#?}"
    );
    assert!(
        has_pair(
            &report,
            codes::COLLIDER_NARROW_GAP,
            "OneWireDefect",
            "OneWireDefectWall"
        ),
        "one-wire narrow gap must be reported: {report:#?}"
    );
    assert!(
        !has_pair(
            &report,
            codes::COLLIDER_NARROW_GAP,
            "FourWireClean",
            "FourWireCleanWall"
        ),
        "four-wire ramp uses wire_distance_x, so this gap is clean: {report:#?}"
    );
    assert!(
        has_pair(
            &report,
            codes::COLLIDER_NARROW_GAP,
            "FourWireDefect",
            "FourWireDefectWall"
        ),
        "four-wire narrow gap must be reported: {report:#?}"
    );
    Ok(())
}

#[test]
fn long_ramp_circle_trigger_uses_exact_overlap_interval() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    init_tree(dir, Some("Const BallSize = 50\r\n"))?;
    write_item(
        dir,
        "ramp.LongRamp.json",
        "Ramp",
        ramp_payload(
            "LongRamp",
            &[(100.0, 100.0), (1100.0, 100.0)],
            2.0,
            0.0,
            200.0,
        ),
    )?;
    // The overlap window sits between the old 1/8 sample positions (0.875 and 1.0).
    write_item(
        dir,
        "trigger.NarrowCircle.json",
        "Trigger",
        json!({
            "name": "NarrowCircle",
            "is_enabled": true,
            "shape": "star",
            "center": {"x": 1035.0, "y": 100.0},
            "radius": 10.0,
            "hit_height": 100.0,
            "surface": "",
        }),
    )?;
    write_index(dir, &["ramp.LongRamp.json", "trigger.NarrowCircle.json"])?;

    let report = validate_directory(dir)?;
    assert!(
        report.findings.iter().any(|finding| {
            finding.code == codes::TRIGGER_HIT_HEIGHT_BELOW_RAMP
                && finding.object.as_deref() == Some("NarrowCircle")
                && finding
                    .related_objects
                    .iter()
                    .any(|name| name == "LongRamp")
        }),
        "circle overlap on a long ramp must be evaluated exactly: {report:#?}"
    );
    Ok(())
}

#[test]
fn steep_polygon_intersection_uses_actual_ramp_fraction() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    init_tree(dir, Some("Const BallSize = 50\r\n"))?;
    write_item(
        dir,
        "ramp.SteepRamp.json",
        "Ramp",
        ramp_payload(
            "SteepRamp",
            &[(100.0, 100.0), (1100.0, 100.0)],
            2.0,
            0.0,
            200.0,
        ),
    )?;
    // Thin polygon crossing the ramp only near its high end (t = 0.95).
    write_item(
        dir,
        "trigger.SteepPolygon.json",
        "Trigger",
        json!({
            "name": "SteepPolygon",
            "is_enabled": true,
            "shape": "wire_a",
            "radius": 25.0,
            "hit_height": 130.0,
            "surface": "",
            "drag_points": points(&[
                (1045.0, 70.0),
                (1055.0, 70.0),
                (1055.0, 130.0),
                (1045.0, 130.0),
            ]),
        }),
    )?;
    write_index(dir, &["ramp.SteepRamp.json", "trigger.SteepPolygon.json"])?;

    let report = validate_directory(dir)?;
    assert!(
        report.findings.iter().any(|finding| {
            finding.code == codes::TRIGGER_HIT_HEIGHT_BELOW_RAMP
                && finding.object.as_deref() == Some("SteepPolygon")
                && finding
                    .related_objects
                    .iter()
                    .any(|name| name == "SteepRamp")
        }),
        "polygon/ramp intersection must use the actual local ramp height: {report:#?}"
    );
    Ok(())
}

#[test]
fn parallel_and_collinear_ramp_z_overlap_evaluates_candidate_intervals() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    init_tree(dir, Some("Const BallSize = 50\r\n"))?;
    write_item(
        dir,
        "ramp.ParallelRamp.json",
        "Ramp",
        ramp_payload(
            "ParallelRamp",
            &[(100.0, 100.0), (500.0, 100.0)],
            40.0,
            0.0,
            200.0,
        ),
    )?;
    write_item(
        dir,
        "wall.ParallelWall.json",
        "Wall",
        json!({
            "name": "ParallelWall",
            "is_collidable": true,
            "height_bottom": 120.0,
            "height_top": 170.0,
            "drag_points": points(&[
                (100.0, 140.0),
                (500.0, 140.0),
                (500.0, 180.0),
                (100.0, 180.0),
            ]),
        }),
    )?;
    write_item(
        dir,
        "ramp.OppositeRampA.json",
        "Ramp",
        ramp_payload(
            "OppositeRampA",
            &[(100.0, 500.0), (500.0, 500.0)],
            40.0,
            0.0,
            200.0,
        ),
    )?;
    write_item(
        dir,
        "ramp.OppositeRampB.json",
        "Ramp",
        ramp_payload(
            "OppositeRampB",
            &[(500.0, 500.0), (100.0, 500.0)],
            40.0,
            0.0,
            200.0,
        ),
    )?;
    write_index(
        dir,
        &[
            "ramp.ParallelRamp.json",
            "wall.ParallelWall.json",
            "ramp.OppositeRampA.json",
            "ramp.OppositeRampB.json",
        ],
    )?;

    let report = validate_directory(dir)?;
    assert!(
        has_pair(
            &report,
            codes::RAMP_COLLIDER_INTERFERENCE,
            "ParallelRamp",
            "ParallelWall"
        ),
        "parallel overlap in the middle must be evaluated: {report:#?}"
    );
    assert!(
        has_pair(
            &report,
            codes::RAMP_COLLIDER_INTERFERENCE,
            "OppositeRampA",
            "OppositeRampB"
        ),
        "collinear opposite-slope ramps overlap in the middle: {report:#?}"
    );
    Ok(())
}

#[test]
fn unknown_ramp_type_falls_back_to_flat_widths() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    init_tree(dir, Some("Const BallSize = 50\r\n"))?;
    write_item(
        dir,
        "ramp.UnknownType.json",
        "Ramp",
        json!({
            "name": "UnknownType",
            "is_collidable": true,
            "ramp_type": 999,
            "width_bottom": 40.0,
            "width_top": 40.0,
            "wire_diameter": 8.0,
            "wire_distance_x": 100.0,
            "height_bottom": 0.0,
            "height_top": 0.0,
            "drag_points": points(&[(100.0, 100.0), (300.0, 100.0)]),
        }),
    )?;
    write_item(
        dir,
        "wall.UnknownTypeWall.json",
        "Wall",
        rectangular_wall("UnknownTypeWall", 100.0, 300.0, 200.0, 170.0),
    )?;
    write_index(dir, &["ramp.UnknownType.json", "wall.UnknownTypeWall.json"])?;

    let report = validate_directory(dir)?;
    assert!(
        !has_pair(
            &report,
            codes::COLLIDER_NARROW_GAP,
            "UnknownType",
            "UnknownTypeWall"
        ),
        "unknown ramp_type must fall back to flat width (half 20, gap 50): {report:#?}"
    );
    Ok(())
}

#[test]
fn parallel_z_overlap_is_solved_analytically_between_sample_points() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    init_tree(dir, Some("Const BallSize = 50\r\n"))?;
    write_item(
        dir,
        "ramp.LowBandRamp.json",
        "Ramp",
        ramp_payload(
            "LowBandRamp",
            &[(100.0, 100.0), (500.0, 100.0)],
            40.0,
            0.0,
            200.0,
        ),
    )?;
    write_item(
        dir,
        "wall.LowBandWall.json",
        "Wall",
        json!({
            "name": "LowBandWall",
            "is_collidable": true,
            "height_bottom": 60.0,
            "height_top": 90.0,
            "drag_points": points(&[
                (100.0, 140.0),
                (500.0, 140.0),
                (500.0, 180.0),
                (100.0, 180.0),
            ]),
        }),
    )?;
    write_item(
        dir,
        "ramp.HighBandRamp.json",
        "Ramp",
        ramp_payload(
            "HighBandRamp",
            &[(100.0, 700.0), (500.0, 700.0)],
            40.0,
            0.0,
            200.0,
        ),
    )?;
    write_item(
        dir,
        "wall.HighBandWall.json",
        "Wall",
        json!({
            "name": "HighBandWall",
            "is_collidable": true,
            "height_bottom": 160.0,
            "height_top": 190.0,
            "drag_points": points(&[
                (100.0, 740.0),
                (500.0, 740.0),
                (500.0, 780.0),
                (100.0, 780.0),
            ]),
        }),
    )?;
    write_index(
        dir,
        &[
            "ramp.LowBandRamp.json",
            "wall.LowBandWall.json",
            "ramp.HighBandRamp.json",
            "wall.HighBandWall.json",
        ],
    )?;

    let report = validate_directory(dir)?;
    assert!(
        has_pair(
            &report,
            codes::RAMP_COLLIDER_INTERFERENCE,
            "LowBandRamp",
            "LowBandWall"
        ),
        "overlap only between lo and midpoint must be found: {report:#?}"
    );
    assert!(
        has_pair(
            &report,
            codes::RAMP_COLLIDER_INTERFERENCE,
            "HighBandRamp",
            "HighBandWall"
        ),
        "overlap only between midpoint and hi must be found: {report:#?}"
    );
    Ok(())
}

#[test]
fn circle_trigger_includes_touch_epsilon_on_borderline_overlap() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    init_tree(dir, Some("Const BallSize = 50\r\n"))?;
    write_item(
        dir,
        "ramp.Ramp.json",
        "Ramp",
        ramp_payload(
            "TouchRamp",
            &[(100.0, 100.0), (500.0, 100.0)],
            2.0,
            0.0,
            200.0,
        ),
    )?;
    // Effective radius without touch margin is 10 + 1 + 25 = 36; 36.4 is a
    // borderline touch that only qualifies with the shared 0.5 epsilon.
    write_item(
        dir,
        "trigger.TouchCircle.json",
        "Trigger",
        json!({
            "name": "TouchCircle",
            "is_enabled": true,
            "shape": "star",
            "center": {"x": 500.0, "y": 136.4},
            "radius": 10.0,
            "hit_height": 100.0,
            "surface": "",
        }),
    )?;
    write_index(dir, &["ramp.Ramp.json", "trigger.TouchCircle.json"])?;

    let report = validate_directory(dir)?;
    assert!(
        report.findings.iter().any(|finding| {
            finding.code == codes::TRIGGER_HIT_HEIGHT_BELOW_RAMP
                && finding.object.as_deref() == Some("TouchCircle")
                && finding
                    .related_objects
                    .iter()
                    .any(|name| name == "TouchRamp")
        }),
        "borderline circle touch must use the same epsilon as consider: {report:#?}"
    );
    Ok(())
}

#[test]
fn parallel_wall_touching_ramp_volume_top_at_one_endpoint_is_not_overlap() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    init_tree(dir, Some("Const BallSize = 50\r\n"))?;
    write_item(
        dir,
        "ramp.TouchRamp.json",
        "Ramp",
        ramp_payload(
            "TouchRamp",
            &[(100.0, 100.0), (500.0, 100.0)],
            40.0,
            0.0,
            200.0,
        ),
    )?;
    write_item(
        dir,
        "wall.TouchWall.json",
        "Wall",
        json!({
            "name": "TouchWall",
            "is_collidable": true,
            "height_bottom": 250.0,
            "height_top": 300.0,
            "drag_points": points(&[
                (450.0, 140.0),
                (500.0, 140.0),
                (500.0, 180.0),
                (450.0, 180.0),
            ]),
        }),
    )?;
    write_index(dir, &["ramp.TouchRamp.json", "wall.TouchWall.json"])?;

    let report = validate_directory(dir)?;
    assert!(
        !has_pair(
            &report,
            codes::RAMP_COLLIDER_INTERFERENCE,
            "TouchRamp",
            "TouchWall"
        ),
        "touching Z boundary at one endpoint must not count as overlap: {report:#?}"
    );
    Ok(())
}

#[test]
fn two_point_wall_severity_tracks_legal_semantics_and_illegal_cases_get_examples()
-> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    init_tree(dir, Some("Const BallSize = 50\r\n"))?;
    write_item(
        dir,
        "wall.InfoTwoPoint.json",
        "Wall",
        json!({
            "name": "InfoTwoPoint",
            "is_collidable": false,
            "height_bottom": 0.0,
            "height_top": 50.0,
            "drag_points": points(&[(100.0, 1000.0), (300.0, 1000.0)]),
        }),
    )?;
    write_item(
        dir,
        "wall.SlingTwoPoint.json",
        "Wall",
        json!({
            "name": "SlingTwoPoint",
            "is_collidable": true,
            "height_bottom": 0.0,
            "height_top": 50.0,
            "drag_points": [
                {"x": 600.0, "y": 1000.0, "z": 0.0, "is_slingshot": true},
                {"x": 700.0, "y": 1000.0, "z": 0.0, "is_slingshot": true}
            ],
        }),
    )?;
    write_index(dir, &["wall.InfoTwoPoint.json", "wall.SlingTwoPoint.json"])?;

    let report = validate_directory(dir)?;
    let info = report
        .findings
        .iter()
        .find(|finding| finding.object.as_deref() == Some("InfoTwoPoint"))
        .expect("non-collidable two-point wall finding");
    assert_eq!(info.code, codes::WALL_DEGENERATE_TWO_POINT);
    assert_eq!(info.severity, "info", "{info:#?}");
    let sling = report
        .findings
        .iter()
        .find(|finding| finding.object.as_deref() == Some("SlingTwoPoint"))
        .expect("slingshot two-point wall finding");
    assert_eq!(sling.severity, "error", "{sling:#?}");
    assert!(
        sling.fix.contains("enclose a polygon") && sling.fix.contains("("),
        "illegal two-point slingshot must include a concrete fix example: {}",
        sling.fix
    );
    Ok(())
}

#[test]
fn kicker_aim_check_is_opt_in_info_and_respects_elevation() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    init_tree(dir, Some("Const BallSize = 50\r\n"))?;
    write_item(
        dir,
        "wall.AimWall.json",
        "Wall",
        rectangular_wall("AimWall", 220.0, 240.0, 180.0, 120.0),
    )?;
    write_item(
        dir,
        "kicker.BlockedKicker.json",
        "Kicker",
        json!({
            "name": "BlockedKicker",
            "center": {"x": 150.0, "y": 150.0},
            "radius": 20.0,
            "orientation": 0.0,
            "hit_height": 35.0,
            "is_enabled": true,
        }),
    )?;
    write_item(
        dir,
        "wall.HighAimWall.json",
        "Wall",
        rectangular_wall("HighAimWall", 220.0, 240.0, 700.0, 620.0),
    )?;
    write_item(
        dir,
        "kicker.ElevatedKicker.json",
        "Kicker",
        json!({
            "name": "ElevatedKicker",
            "center": {"x": 150.0, "y": 650.0},
            "radius": 20.0,
            "orientation": 0.0,
            "hit_height": 35.0,
            "surface": "HighAimWall",
            "is_enabled": true,
        }),
    )?;
    write_index(
        dir,
        &[
            "wall.AimWall.json",
            "kicker.BlockedKicker.json",
            "wall.HighAimWall.json",
            "kicker.ElevatedKicker.json",
        ],
    )?;

    let default_report = validate_directory(dir)?;
    assert!(
        !default_report
            .findings
            .iter()
            .any(|finding| finding.code == codes::KICKER_AIM_BLOCKED),
        "kicker aim check must be opt-in: {default_report:#?}"
    );
    let report = validate_directory_with_options(dir, Options { kicker_aim: true })?;
    let blocked: Vec<_> = report
        .findings
        .iter()
        .filter(|finding| finding.code == codes::KICKER_AIM_BLOCKED)
        .collect();
    assert_eq!(blocked.len(), 1, "{report:#?}");
    assert_eq!(blocked[0].severity, "info");
    assert_eq!(blocked[0].object.as_deref(), Some("BlockedKicker"));
    assert!(
        blocked[0]
            .related_objects
            .iter()
            .any(|name| name == "AimWall")
    );
    assert!(blocked[0].message.contains("Z kicker"), "{blocked:?}");
    assert!(
        report
            .rules_run
            .iter()
            .any(|rule| rule == "geometry.kicker-aim")
    );
    Ok(())
}
