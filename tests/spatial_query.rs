//! WF-06 deterministic spatial/collider inspection tests (library, CLI and MCP).
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Duration,
};
use vpin::vpx::gameitem::{GameItemEnum, dragpoint::DragPoint};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_vpx-mcp")
}

fn point(x: f32, y: f32) -> DragPoint {
    DragPoint {
        x,
        y,
        ..Default::default()
    }
}

fn fixture_in(directory: &Path, name: &str) -> anyhow::Result<PathBuf> {
    let path = directory.join(name);
    vpin::vpx::new_minimal_vpx(&path)?;
    let mut table = vpin::vpx::read(&path)?;

    // Wall: 40x40 square, non-collidable to exercise stored collidability.
    let mut wall = vpin::vpx::gameitem::wall::Wall::default();
    wall.name = "WallBox".into();
    wall.is_collidable = false;
    wall.height_bottom = 10.0;
    wall.height_top = 60.0;
    wall.drag_points = vec![
        point(100.0, 100.0),
        point(140.0, 100.0),
        point(140.0, 140.0),
        point(100.0, 140.0),
    ];
    table.add_game_item(GameItemEnum::Wall(wall));

    // Ramp: centerline from (200,100) to (300,100), width narrows 40 -> 20.
    let mut ramp = vpin::vpx::gameitem::ramp::Ramp::default();
    ramp.name = "Ramp1".into();
    ramp.height_bottom = 10.0;
    ramp.height_top = 50.0;
    ramp.width_bottom = 40.0;
    ramp.width_top = 20.0;
    ramp.is_collidable = true;
    ramp.drag_points = vec![point(200.0, 100.0), point(300.0, 100.0)];
    table.add_game_item(GameItemEnum::Ramp(ramp));

    // Flipper: pivot (400,400), start_angle=180 gives tip (500,400).
    let mut flipper = vpin::vpx::gameitem::flipper::Flipper::default();
    flipper.name = "LeftFlipper".into();
    flipper.center.x = 400.0;
    flipper.center.y = 400.0;
    flipper.flipper_radius_max = 100.0;
    flipper.base_radius = 20.0;
    flipper.end_radius = 10.0;
    flipper.start_angle = 180.0;
    flipper.height = 55.0;
    flipper.is_enabled = true;
    table.add_game_item(GameItemEnum::Flipper(flipper));

    // Hit target: centered rectangle 40x20 rotated 0, bottom z=10, height 30.
    let mut target = vpin::vpx::gameitem::hittarget::HitTarget::default();
    target.name = "Target1".into();
    target.position.x = 600.0;
    target.position.y = 100.0;
    target.position.z = 10.0;
    target.size.x = 40.0;
    target.size.y = 20.0;
    target.size.z = 30.0;
    target.is_collidable = true;
    table.add_game_item(GameItemEnum::HitTarget(target));

    // Bumper: circle center (700,700), radius 30, default collidable (None).
    let mut bumper = vpin::vpx::gameitem::bumper::Bumper::default();
    bumper.name = "Bumper1".into();
    bumper.center.x = 700.0;
    bumper.center.y = 700.0;
    bumper.radius = 30.0;
    bumper.height_scale = 80.0;
    table.add_game_item(GameItemEnum::Bumper(bumper));

    // Trigger: circular default wire trigger center (100,300), radius 25.
    let mut trigger = vpin::vpx::gameitem::trigger::Trigger::default();
    trigger.name = "Trigger1".into();
    trigger.center.x = 100.0;
    trigger.center.y = 300.0;
    trigger.radius = 25.0;
    trigger.hit_height = 45.0;
    trigger.is_enabled = true;
    table.add_game_item(GameItemEnum::Trigger(trigger));

    // Polygon trigger: 40x40 square through drag points.
    let mut polygon_trigger = vpin::vpx::gameitem::trigger::Trigger::default();
    polygon_trigger.name = "TriggerPoly".into();
    polygon_trigger.shape = vpin::vpx::gameitem::trigger::TriggerShape::None;
    polygon_trigger.center.x = 320.0;
    polygon_trigger.center.y = 420.0;
    polygon_trigger.hit_height = 35.0;
    polygon_trigger.is_enabled = true;
    polygon_trigger.drag_points = vec![
        point(300.0, 400.0),
        point(340.0, 400.0),
        point(340.0, 440.0),
        point(300.0, 440.0),
    ];
    table.add_game_item(GameItemEnum::Trigger(polygon_trigger));

    // Kicker: disabled circle center (800,400), radius 20, stored hit_height.
    let mut kicker = vpin::vpx::gameitem::kicker::Kicker::default();
    kicker.name = "Kicker1".into();
    kicker.center.x = 800.0;
    kicker.center.y = 400.0;
    kicker.radius = 20.0;
    kicker.hit_height = Some(30.0);
    kicker.is_enabled = false;
    table.add_game_item(GameItemEnum::Kicker(kicker));

    // Spinner: center (500,700), length 100 -> segment 450..550 at y=700.
    let mut spinner = vpin::vpx::gameitem::spinner::Spinner::default();
    spinner.name = "Spinner1".into();
    spinner.center.x = 500.0;
    spinner.center.y = 700.0;
    spinner.rotation = 0.0;
    spinner.length = 100.0;
    spinner.height = 60.0;
    table.add_game_item(GameItemEnum::Spinner(spinner));

    // Rubber: 40x40 square, thickness 10 (radius 5), height 25.
    let mut rubber = vpin::vpx::gameitem::rubber::Rubber::default();
    rubber.name = "Rubber1".into();
    rubber.height = 25.0;
    rubber.thickness = 10;
    rubber.is_collidable = true;
    rubber.drag_points = vec![
        point(900.0, 100.0),
        point(940.0, 100.0),
        point(940.0, 140.0),
        point(900.0, 140.0),
    ];
    table.add_game_item(GameItemEnum::Rubber(rubber));

    vpin::vpx::write(&path, &table)?;
    Ok(path)
}

fn many_fixture_in(directory: &Path, name: &str) -> anyhow::Result<PathBuf> {
    let path = directory.join(name);
    vpin::vpx::new_minimal_vpx(&path)?;
    let mut table = vpin::vpx::read(&path)?;
    for index in 0..12 {
        let mut bumper = vpin::vpx::gameitem::bumper::Bumper::default();
        bumper.name = format!("B{index}");
        bumper.center.x = 100.0 + index as f32;
        bumper.center.y = 100.0;
        bumper.radius = 25.0;
        table.add_game_item(GameItemEnum::Bumper(bumper));
    }
    vpin::vpx::write(&path, &table)?;
    Ok(path)
}

fn collision_fixture_in(directory: &Path, name: &str) -> anyhow::Result<PathBuf> {
    let path = directory.join(name);
    vpin::vpx::new_minimal_vpx(&path)?;
    let mut table = vpin::vpx::read(&path)?;
    let mut wall = vpin::vpx::gameitem::wall::Wall::default();
    wall.name = "CollisionWall".into();
    wall.is_collidable = true;
    wall.height_bottom = 0.0;
    wall.height_top = 50.0;
    wall.drag_points = vec![
        point(0.0, 0.0),
        point(100.0, 0.0),
        point(100.0, 100.0),
        point(0.0, 100.0),
    ];
    table.add_game_item(GameItemEnum::Wall(wall));

    let mut bumper = vpin::vpx::gameitem::bumper::Bumper::default();
    bumper.name = "CollisionBumper".into();
    bumper.center.x = 120.0;
    bumper.center.y = 50.0;
    bumper.radius = 10.0;
    bumper.height_scale = 80.0;
    table.add_game_item(GameItemEnum::Bumper(bumper));
    vpin::vpx::write(&path, &table)?;
    Ok(path)
}

fn run(args: &[&str]) -> std::process::Output {
    Command::new(binary())
        .args(args)
        .output()
        .expect("run vpx-mcp")
}

fn run_in(cwd: &Path, args: &[&str], env: &[(&str, &str)]) -> std::process::Output {
    let mut command = Command::new(binary());
    command.args(args).current_dir(cwd);
    for (key, value) in env {
        command.env(key, value);
    }
    command.output().expect("run vpx-mcp")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn approx(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 0.05,
        "expected {expected}, got {actual}"
    );
}

#[test]
fn nearest_colliders_cover_all_supported_types() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let table = fixture_in(dir.path(), "Spatial.vpx")?;
    // Use the CLI to verify the serialized report and the geometry results.
    let query = |x: &str, y: &str, radius: &str, extra: &[&str]| -> anyhow::Result<Value> {
        let table_arg = table.to_str().unwrap();
        let mut args = vec![
            "--query-nearby-objects",
            table_arg,
            "--x",
            x,
            "--y",
            y,
            "--radius",
            radius,
        ];
        args.extend_from_slice(extra);
        let output = run(&args);
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
        Ok(serde_json::from_slice(&output.stdout)?)
    };
    let object = |report: &Value, name: &str| -> Value {
        report["objects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == name)
            .unwrap_or_else(|| panic!("missing {name} in {report}"))
            .clone()
    };

    // Wall: left edge at x=100, query x=90 -> distance 10; stored non-collidable.
    let report = query("90", "120", "30", &[])?;
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["runtime_tested"], false);
    assert_eq!(
        report["table"]["path"]
            .as_str()
            .unwrap()
            .ends_with("Spatial.vpx"),
        true
    );
    assert_eq!(report["table"]["sha256"].as_str().unwrap().len(), 64);
    let wall = object(&report, "WallBox");
    assert_eq!(wall["type"], "Wall");
    approx(wall["distance"].as_f64().unwrap(), 10.0);
    assert_eq!(wall["collidable"], false);
    assert_eq!(wall["collidable_source"], "is_collidable");
    assert_eq!(wall["height"]["bottom"], 10.0);
    assert_eq!(wall["height"]["top"], 60.0);
    assert_eq!(wall["closest_segment"]["start_index"], 3);
    assert_eq!(wall["closest_segment"]["end_index"], 0);
    approx(
        wall["closest_segment"]["projection"][0].as_f64().unwrap(),
        100.0,
    );
    approx(
        wall["closest_segment"]["projection"][1].as_f64().unwrap(),
        120.0,
    );
    approx(wall["closest_vertex"]["point"][0].as_f64().unwrap(), 100.0);
    assert_eq!(wall["closest_vertex"]["index"], 0);

    // collidable_only excludes the stored non-collidable wall.
    let filtered = query("90", "120", "30", &["--collidable-only"])?;
    assert_eq!(filtered["objects"].as_array().unwrap().len(), 0);

    // Ramp: centerline y=100, midpoint half-width 15, query y=130 -> 15.
    let report = query("250", "130", "40", &[])?;
    let ramp = object(&report, "Ramp1");
    assert_eq!(ramp["type"], "Ramp");
    approx(ramp["distance"].as_f64().unwrap(), 15.0);
    assert_eq!(ramp["collidable"], true);
    assert_eq!(ramp["height"]["bottom"], 10.0);
    assert_eq!(ramp["height"]["top"], 50.0);
    assert_eq!(ramp["geometry_kind"], "capped_path");
    approx(
        ramp["closest_segment"]["projection"][0].as_f64().unwrap(),
        250.0,
    );
    approx(
        ramp["closest_segment"]["centerline_distance"]
            .as_f64()
            .unwrap(),
        30.0,
    );
    approx(ramp["closest_segment"]["radius"].as_f64().unwrap(), 15.0);

    // Flipper: segment y=400, query y=425 at midpoint (t=0.5) radius 15 -> 10.
    let report = query("450", "425", "30", &[])?;
    let flipper = object(&report, "LeftFlipper");
    assert_eq!(flipper["type"], "Flipper");
    approx(flipper["distance"].as_f64().unwrap(), 10.0);
    assert_eq!(flipper["collidable"], true);
    assert_eq!(flipper["collidable_source"], "is_enabled");
    assert_eq!(flipper["height"]["top"], 55.0);
    approx(flipper["closest_segment"]["radius"].as_f64().unwrap(), 15.0);
    approx(
        flipper["closest_segment"]["projection"][0]
            .as_f64()
            .unwrap(),
        450.0,
    );

    // HitTarget: rectangle bottom edge y=110, query y=125 -> 15.
    let report = query("600", "125", "30", &[])?;
    let target = object(&report, "Target1");
    assert_eq!(target["type"], "HitTarget");
    approx(target["distance"].as_f64().unwrap(), 15.0);
    assert_eq!(target["collidable"], true);
    assert_eq!(target["height"]["bottom"], 10.0);
    assert_eq!(target["height"]["top"], 40.0);
    approx(
        target["closest_segment"]["projection"][1].as_f64().unwrap(),
        110.0,
    );

    // Bumper: radius 30, query 40 from center -> 10; default collidable true.
    let report = query("700", "740", "30", &[])?;
    let bumper = object(&report, "Bumper1");
    assert_eq!(bumper["type"], "Bumper");
    approx(bumper["distance"].as_f64().unwrap(), 10.0);
    assert_eq!(bumper["collidable"], true);
    assert_eq!(bumper["collidable_source"], "default_true");
    assert_eq!(bumper["height"]["top"], 80.0);
    assert_eq!(bumper["closest_kind"], "circle");
    approx(bumper["closest_point"][1].as_f64().unwrap(), 730.0);

    // Circular trigger: radius 25, query 30 from center -> 5.
    let report = query("100", "330", "20", &[])?;
    let trigger = object(&report, "Trigger1");
    assert_eq!(trigger["type"], "Trigger");
    approx(trigger["distance"].as_f64().unwrap(), 5.0);
    assert_eq!(trigger["collidable"], true);
    assert_eq!(trigger["height"]["hit_height"], 45.0);

    // Polygon trigger: square edge x=340, query x=350 -> 10.
    let report = query("350", "420", "20", &[])?;
    let polygon_trigger = object(&report, "TriggerPoly");
    assert_eq!(polygon_trigger["type"], "Trigger");
    approx(polygon_trigger["distance"].as_f64().unwrap(), 10.0);
    assert_eq!(polygon_trigger["geometry_kind"], "polygon");
    assert_eq!(polygon_trigger["height"]["hit_height"], 35.0);

    // Kicker: radius 20, query 25 from center -> 5; disabled stored flag false.
    let report = query("800", "425", "20", &[])?;
    let kicker = object(&report, "Kicker1");
    assert_eq!(kicker["type"], "Kicker");
    approx(kicker["distance"].as_f64().unwrap(), 5.0);
    assert_eq!(kicker["collidable"], false);
    assert_eq!(kicker["collidable_source"], "is_enabled");
    assert_eq!(kicker["enabled"], false);
    assert_eq!(kicker["height"]["hit_height"], 30.0);

    // Spinner: 100-unit segment with plate radius 4, query y=720 -> 16.
    let report = query("500", "720", "30", &[])?;
    let spinner = object(&report, "Spinner1");
    assert_eq!(spinner["type"], "Spinner");
    approx(spinner["distance"].as_f64().unwrap(), 16.0);
    assert_eq!(spinner["collidable"], true);
    assert_eq!(spinner["collidable_source"], "implicit_true");
    assert_eq!(spinner["height"]["top"], 60.0);
    approx(
        spinner["closest_segment"]["projection"][0]
            .as_f64()
            .unwrap(),
        500.0,
    );

    // Rubber: left tube center x=900, radius 5, query x=890 -> 5.
    let report = query("890", "120", "20", &[])?;
    let rubber = object(&report, "Rubber1");
    assert_eq!(rubber["type"], "Rubber");
    approx(rubber["distance"].as_f64().unwrap(), 5.0);
    assert_eq!(rubber["collidable"], true);
    assert_eq!(rubber["height"]["top"], 25.0);
    approx(rubber["closest_segment"]["radius"].as_f64().unwrap(), 5.0);

    // Type filtering and sorting by distance.
    let report = query("450", "420", "150", &["--types", "Flipper,Trigger"])?;
    let names: Vec<&str> = report["objects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["LeftFlipper", "TriggerPoly"]);
    let distances: Vec<f64> = report["objects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["distance"].as_f64().unwrap())
        .collect();
    assert!(distances[0] <= distances[1]);
    Ok(())
}

#[test]
fn radius_coordinate_and_limit_validation_is_enforced() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let table = fixture_in(dir.path(), "Spatial.vpx")?;
    let table_arg = table.to_str().unwrap();
    let invalid_cases: Vec<Vec<&str>> = vec![
        vec!["--query-nearby-objects"],
        vec![
            "--query-nearby-objects",
            table_arg,
            "--x",
            "10",
            "--y",
            "20",
        ],
        vec![
            "--query-nearby-objects",
            table_arg,
            "--x",
            "NaN",
            "--y",
            "20",
            "--radius",
            "10",
        ],
        vec![
            "--query-nearby-objects",
            table_arg,
            "--x",
            "10",
            "--y",
            "inf",
            "--radius",
            "10",
        ],
        vec![
            "--query-nearby-objects",
            table_arg,
            "--x",
            "10",
            "--y",
            "20",
            "--radius",
            "0",
        ],
        vec![
            "--query-nearby-objects",
            table_arg,
            "--x",
            "10",
            "--y",
            "20",
            "--radius",
            "-5",
        ],
        vec![
            "--query-nearby-objects",
            table_arg,
            "--x",
            "10",
            "--y",
            "20",
            "--radius",
            "10001",
        ],
        vec![
            "--query-nearby-objects",
            table_arg,
            "--x",
            "10",
            "--y",
            "20",
            "--radius",
            "10",
            "--limit",
            "0",
        ],
        vec![
            "--query-nearby-objects",
            table_arg,
            "--x",
            "10",
            "--y",
            "20",
            "--radius",
            "10",
            "--limit",
            "1001",
        ],
        vec![
            "--query-nearby-objects",
            table_arg,
            "--x",
            "10",
            "--y",
            "20",
            "--radius",
            "10",
            "--bogus",
        ],
    ];
    for args in invalid_cases {
        let output = run(&args);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?}: {}",
            text(&output.stderr)
        );
        assert!(
            text(&output.stderr).contains("VPX_SPATIAL_QUERY_INVALID_INPUT"),
            "{args:?}: {}",
            text(&output.stderr)
        );
        assert!(output.stdout.is_empty(), "{args:?}");
    }

    // Positional x/y/radius form works as an equivalent CLI surface.
    let output = run(&["--query-nearby-objects", table_arg, "90", "120", "20"]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let report: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(report["objects"][0]["name"], "WallBox");

    // Relative paths follow VPX_TABLES_ROOT, like other CLI/table tools.
    let elsewhere = tempfile::tempdir()?;
    let root = dir.path().to_str().unwrap();
    let relative = run_in(
        elsewhere.path(),
        &[
            "--query-nearby-objects",
            "Spatial.vpx",
            "--x",
            "90",
            "--y",
            "120",
            "--radius",
            "20",
        ],
        &[("VPX_TABLES_ROOT", root)],
    );
    assert_eq!(
        relative.status.code(),
        Some(0),
        "{}",
        text(&relative.stderr)
    );
    let report: Value = serde_json::from_slice(&relative.stdout)?;
    assert_eq!(report["objects"][0]["name"], "WallBox");
    Ok(())
}

#[test]
fn nearby_output_is_bounded_and_deterministic() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let table = many_fixture_in(dir.path(), "Many.vpx")?;
    let table_arg = table.to_str().unwrap();
    let output = run(&[
        "--query-nearby-objects",
        table_arg,
        "--x",
        "105",
        "--y",
        "200",
        "--radius",
        "300",
        "--limit",
        "4",
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let report: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(report["counts"]["matched_items"], 12);
    assert_eq!(report["counts"]["returned_items"], 4);
    assert_eq!(report["counts"]["truncated"], true);
    assert_eq!(report["objects"].as_array().unwrap().len(), 4);
    let names: Vec<&str> = report["objects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["name"].as_str().unwrap())
        .collect();
    // The closest row is on top and ties are ordered by stored index.
    assert_eq!(names, vec!["B5", "B4", "B6", "B3"]);
    Ok(())
}

#[test]
fn collision_report_reports_narrow_gaps_with_bounded_output() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let table = collision_fixture_in(dir.path(), "Collision.vpx")?;
    let table_arg = table.to_str().unwrap();

    let output = run(&["--report-collisions", table_arg, "--ball-size", "25"]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let report: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["runtime_tested"], false);
    assert_eq!(report["query"]["ball_size"], 25.0);
    assert_eq!(report["query"]["ball_radius"], 12.5);
    let collisions = report["collisions"].as_array().unwrap();
    assert_eq!(collisions.len(), 1, "{report}");
    let finding = &collisions[0];
    assert_eq!(finding["code"], "narrow_gap");
    approx(finding["gap"].as_f64().unwrap(), 10.0);
    assert_eq!(finding["both_collidable"], true);
    assert_eq!(finding["a"]["name"], "CollisionWall");
    assert_eq!(finding["a"]["type"], "Wall");
    assert_eq!(finding["a"]["collidable"], true);
    assert_eq!(finding["a"]["height"]["top"], 50.0);
    assert!(finding["a"]["closest_segment"].is_object());
    assert_eq!(finding["b"]["name"], "CollisionBumper");
    assert_eq!(finding["b"]["type"], "Bumper");
    approx(finding["b"]["distance"].as_f64().unwrap(), 10.0);
    assert_eq!(finding["b"]["height"]["top"], 80.0);

    // A smaller ball fits through the 10-unit gap.
    let output = run(&["--report-collisions", table_arg, "--ball-size", "5"]);
    let report: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(report["collisions"].as_array().unwrap().len(), 0);
    assert_eq!(report["counts"]["matched_pairs"], 0);

    // Collidable-only respects stored flags, and invalid ball size is rejected.
    let output = run(&[
        "--report-collisions",
        table_arg,
        "--ball-size",
        "25",
        "--collidable-only",
    ]);
    assert_eq!(output.status.code(), Some(0));
    for bad in ["0", "-1", "nan", "inf", "10001"] {
        let output = run(&["--report-collisions", table_arg, "--ball-size", bad]);
        assert_eq!(output.status.code(), Some(2), "ball_size={bad}");
        assert!(
            text(&output.stderr).contains("VPX_COLLISION_REPORT_INVALID_INPUT"),
            "{bad}: {}",
            text(&output.stderr)
        );
    }

    // Bounded and deterministic ordering for many overlapping objects.
    let dir = tempfile::tempdir()?;
    let many = many_fixture_in(dir.path(), "ManyCollisions.vpx")?;
    let output = run(&[
        "--report-collisions",
        many.to_str().unwrap(),
        "--ball-size",
        "100",
        "--limit",
        "3",
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let report: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(report["counts"]["returned_pairs"], 3);
    assert_eq!(report["counts"]["truncated"], true);
    assert!(report["counts"]["matched_pairs"].as_u64().unwrap() > 3);
    let pairs: Vec<(&str, &str)> = report["collisions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["a"]["name"].as_str().unwrap(),
                row["b"]["name"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(pairs, vec![("B0", "B1"), ("B0", "B2"), ("B0", "B3")]);
    Ok(())
}

/// Minimal stdio MCP client used to verify the server surface without adding a
/// dependency.
struct McpClient {
    child: Child,
    stdin: Option<ChildStdin>,
    pending: Arc<Mutex<HashMap<u64, mpsc::Sender<Value>>>>,
    next_id: u64,
}

impl McpClient {
    fn spawn(env: &[(&str, &str)]) -> Self {
        let mut command = Command::new(binary());
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (key, _) in std::env::vars() {
            if key.starts_with("VPX_") {
                command.env_remove(key);
            }
        }
        for (key, value) in env {
            command.env(key, value);
        }
        let mut child = command.spawn().expect("start vpx-mcp MCP server");
        let stdin = child.stdin.take().expect("server stdin");
        let stdout = child.stdout.take().expect("server stdout");
        let pending: Arc<Mutex<HashMap<u64, mpsc::Sender<Value>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let reader_pending = Arc::clone(&pending);
        thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines() {
                let Ok(line) = line else { break };
                let Ok(message) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if let Some(id) = message.get("id").and_then(Value::as_u64)
                    && let Some(sender) = reader_pending.lock().unwrap().remove(&id)
                {
                    let _ = sender.send(message);
                }
            }
        });
        let mut client = Self {
            child,
            stdin: Some(stdin),
            pending,
            next_id: 0,
        };
        let init = client.request(
            "initialize",
            json!({
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "spatial-query-test", "version": "1"}
            }),
        );
        assert!(init.get("result").is_some(), "initialize failed: {init}");
        client.notify("notifications/initialized", json!({}));
        client
    }

    fn write(&mut self, value: &Value) {
        let line = serde_json::to_string(value).expect("serialize request");
        let stdin = self.stdin.as_mut().expect("server stdin open");
        stdin.write_all(line.as_bytes()).expect("write request");
        stdin.write_all(b"\n").expect("write newline");
        stdin.flush().expect("flush request");
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.write(&json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        let (sender, receiver) = mpsc::channel();
        self.pending.lock().unwrap().insert(id, sender);
        self.write(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        }));
        receiver
            .recv_timeout(Duration::from_secs(120))
            .unwrap_or_else(|_| panic!("timed out waiting for {method} response"))
    }

    fn call_ok(&mut self, name: &str, arguments: Value) -> Value {
        let reply = self.request("tools/call", json!({"name": name, "arguments": arguments}));
        assert!(reply.get("error").is_none(), "{name} RPC error: {reply}");
        let result = &reply["result"];
        assert_ne!(
            result.get("isError").and_then(Value::as_bool),
            Some(true),
            "{name} tool error: {reply}"
        );
        if let Some(structured) = result.get("structuredContent") {
            return structured.clone();
        }
        serde_json::from_str(
            result["content"][0]["text"]
                .as_str()
                .unwrap_or_else(|| panic!("{name} no structured content: {reply}")),
        )
        .unwrap()
    }

    fn call_error(&mut self, name: &str, arguments: Value) {
        let reply = self.request("tools/call", json!({"name": name, "arguments": arguments}));
        let error = reply.get("error").is_some()
            || reply["result"].get("isError").and_then(Value::as_bool) == Some(true);
        assert!(error, "{name} unexpectedly succeeded: {reply}");
    }

    fn tools(&mut self) -> Vec<Value> {
        let reply = self.request("tools/list", json!({}));
        assert!(reply.get("error").is_none(), "tools/list failed: {reply}");
        reply["result"]["tools"].as_array().cloned().unwrap()
    }
}

impl Drop for McpClient {
    fn drop(&mut self) {
        self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn mcp_tools_have_inspect_profile_parity_and_validate_requests() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let _table = fixture_in(dir.path(), "Spatial.vpx")?;
    let root = dir.path().to_str().unwrap();
    let mut client = McpClient::spawn(&[("VPX_TABLES_ROOT", root)]);
    let tools = client.tools();
    let names: Vec<&str> = tools
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    for required in ["vpx_query_nearby_objects", "vpx_report_collisions"] {
        assert!(names.contains(&required), "missing {required}");
        let tool = tools.iter().find(|tool| tool["name"] == required).unwrap();
        assert_eq!(tool["annotations"]["readOnlyHint"], true, "{tool}");
    }

    let nearby = client.call_ok(
        "vpx_query_nearby_objects",
        json!({"path": "Spatial.vpx", "x": 90.0, "y": 120.0, "radius": 30.0}),
    );
    assert_eq!(nearby["schema_version"], 1);
    assert_eq!(nearby["objects"][0]["name"], "WallBox");
    assert_eq!(nearby["objects"][0]["type"], "Wall");
    assert_eq!(nearby["objects"][0]["collidable"], false);
    assert_eq!(nearby["runtime_tested"], false);

    let collisions = client.call_ok(
        "vpx_report_collisions",
        json!({"path": "Spatial.vpx", "ball_size": 60.0, "limit": 5}),
    );
    assert_eq!(collisions["schema_version"], 1);
    assert_eq!(collisions["query"]["ball_size"], 60.0);
    assert_eq!(collisions["runtime_tested"], false);

    for arguments in [
        json!({"path": "Spatial.vpx", "x": 0.0, "y": 0.0, "radius": 0.0}),
        json!({"path": "Spatial.vpx", "x": 0.0, "y": 0.0, "radius": -1.0}),
        json!({"path": "Spatial.vpx", "x": 0.0, "y": 0.0, "radius": 10001.0}),
        json!({"path": "Spatial.vpx", "x": 100001.0, "y": 0.0, "radius": 10.0}),
        json!({"path": "Spatial.vpx", "x": 0.0, "y": 0.0, "radius": 10.0, "limit": 0}),
        json!({"path": "../outside.vpx", "x": 0.0, "y": 0.0, "radius": 10.0}),
    ] {
        client.call_error("vpx_query_nearby_objects", arguments);
    }
    for arguments in [
        json!({"path": "Spatial.vpx", "ball_size": 0.0}),
        json!({"path": "Spatial.vpx", "ball_size": -1.0}),
        json!({"path": "Spatial.vpx", "ball_size": 10001.0}),
        json!({"path": "../outside.vpx", "ball_size": 50.0}),
    ] {
        client.call_error("vpx_report_collisions", arguments);
    }

    // The read-only tools remain in the inspect profile.
    let mut inspect =
        McpClient::spawn(&[("VPX_TABLES_ROOT", root), ("VPX_TOOL_PROFILES", "inspect")]);
    let inspect_names: Vec<String> = inspect
        .tools()
        .iter()
        .filter_map(|tool| tool["name"].as_str().map(str::to_string))
        .collect();
    assert!(
        inspect_names
            .iter()
            .any(|name| name == "vpx_query_nearby_objects")
    );
    assert!(
        inspect_names
            .iter()
            .any(|name| name == "vpx_report_collisions")
    );
    Ok(())
}

fn wire_width_fixture_in(directory: &Path, name: &str) -> anyhow::Result<PathBuf> {
    use vpin::vpx::gameitem::ramp::RampType;
    let path = directory.join(name);
    vpin::vpx::new_minimal_vpx(&path)?;
    let mut table = vpin::vpx::read(&path)?;
    let add_ramp =
        |table: &mut vpin::vpx::VPX, name: &str, y: f32, ramp_type: RampType, width: f32| {
            let mut ramp = vpin::vpx::gameitem::ramp::Ramp::default();
            ramp.name = name.into();
            ramp.ramp_type = ramp_type;
            ramp.height_bottom = 0.0;
            ramp.height_top = 0.0;
            ramp.width_bottom = 100.0;
            ramp.width_top = 100.0;
            ramp.wire_diameter = width;
            ramp.wire_distance_x = width;
            ramp.is_collidable = true;
            ramp.drag_points = vec![point(100.0, y), point(200.0, y)];
            table.add_game_item(GameItemEnum::Ramp(ramp));
        };
    let add_wall = |table: &mut vpin::vpx::VPX, name: &str, top: f32, bottom: f32| {
        let mut wall = vpin::vpx::gameitem::wall::Wall::default();
        wall.name = name.into();
        wall.is_collidable = true;
        wall.height_bottom = 0.0;
        wall.height_top = 50.0;
        wall.drag_points = vec![
            point(100.0, top),
            point(200.0, top),
            point(200.0, bottom),
            point(100.0, bottom),
        ];
        table.add_game_item(GameItemEnum::Wall(wall));
    };
    add_ramp(&mut table, "OneWireClean", 100.0, RampType::OneWire, 10.0);
    add_wall(&mut table, "OneWireCleanWall", 160.0, 200.0);
    add_ramp(&mut table, "OneWireDefect", 300.0, RampType::OneWire, 10.0);
    add_wall(&mut table, "OneWireDefectWall", 332.0, 372.0);
    add_ramp(&mut table, "FourWireClean", 500.0, RampType::FourWire, 80.0);
    add_wall(&mut table, "FourWireCleanWall", 590.0, 630.0);
    add_ramp(
        &mut table,
        "FourWireDefect",
        700.0,
        RampType::FourWire,
        80.0,
    );
    add_wall(&mut table, "FourWireDefectWall", 750.0, 790.0);
    vpin::vpx::write(&path, &table)?;
    Ok(path)
}

#[test]
fn wire_ramp_widths_are_used_by_spatial_queries_and_collisions() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let table = wire_width_fixture_in(dir.path(), "WireWidths.vpx")?;
    let table_arg = table.to_str().unwrap();

    let query = |x: &str, y: &str| -> anyhow::Result<Value> {
        let output = run(&[
            "--query-nearby-objects",
            table_arg,
            "--x",
            x,
            "--y",
            y,
            "--radius",
            "200",
        ]);
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
        Ok(serde_json::from_slice(&output.stdout)?)
    };
    let one = query("150", "140")?;
    let object = |report: &Value, name: &str| -> Value {
        report["objects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == name)
            .unwrap_or_else(|| panic!("missing {name} in {report}"))
            .clone()
    };
    let one_wire = object(&one, "OneWireClean");
    approx(one_wire["distance"].as_f64().unwrap(), 35.0);
    approx(one_wire["closest_segment"]["radius"].as_f64().unwrap(), 5.0);

    let four = query("150", "600")?;
    let four_wire = object(&four, "FourWireClean");
    approx(four_wire["distance"].as_f64().unwrap(), 60.0);
    approx(
        four_wire["closest_segment"]["radius"].as_f64().unwrap(),
        40.0,
    );

    let output = run(&["--report-collisions", table_arg, "--ball-size", "40"]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let report: Value = serde_json::from_slice(&output.stdout)?;
    let collisions = report["collisions"].as_array().unwrap();
    let pair = |first: &str, second: &str| -> bool {
        collisions.iter().any(|row| {
            (row["a"]["name"] == first && row["b"]["name"] == second)
                || (row["a"]["name"] == second && row["b"]["name"] == first)
        })
    };
    assert!(
        pair("OneWireDefect", "OneWireDefectWall"),
        "one-wire narrow gap: {report}"
    );
    assert!(
        pair("FourWireDefect", "FourWireDefectWall"),
        "four-wire narrow gap: {report}"
    );
    assert!(
        !pair("OneWireClean", "OneWireCleanWall"),
        "one-wire clean gap: {report}"
    );
    assert!(
        !pair("FourWireClean", "FourWireCleanWall"),
        "four-wire clean gap: {report}"
    );
    Ok(())
}

#[test]
fn dropped_hit_targets_are_excluded_from_spatial_reports() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("Dropped.vpx");
    vpin::vpx::new_minimal_vpx(&path)?;
    let mut table = vpin::vpx::read(&path)?;
    let mut wall = vpin::vpx::gameitem::wall::Wall::default();
    wall.name = "DroppedWall".into();
    wall.is_collidable = true;
    wall.height_bottom = 0.0;
    wall.height_top = 50.0;
    wall.drag_points = vec![
        point(0.0, 0.0),
        point(100.0, 0.0),
        point(100.0, 100.0),
        point(0.0, 100.0),
    ];
    table.add_game_item(GameItemEnum::Wall(wall));

    let mut dropped = vpin::vpx::gameitem::hittarget::HitTarget::default();
    dropped.name = "DroppedTarget".into();
    dropped.position.x = 50.0;
    dropped.position.y = 50.0;
    dropped.size.x = 20.0;
    dropped.size.y = 20.0;
    dropped.size.z = 20.0;
    dropped.is_collidable = true;
    dropped.is_dropped = true;
    table.add_game_item(GameItemEnum::HitTarget(dropped));

    let mut active = vpin::vpx::gameitem::hittarget::HitTarget::default();
    active.name = "ActiveTarget".into();
    active.position.x = 200.0;
    active.position.y = 50.0;
    active.size.x = 20.0;
    active.size.y = 20.0;
    active.size.z = 20.0;
    active.is_collidable = true;
    table.add_game_item(GameItemEnum::HitTarget(active));
    vpin::vpx::write(&path, &table)?;
    let table_arg = path.to_str().unwrap();

    let output = run(&[
        "--query-nearby-objects",
        table_arg,
        "--x",
        "50",
        "--y",
        "50",
        "--radius",
        "20",
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let report: Value = serde_json::from_slice(&output.stdout)?;
    assert!(
        !report["objects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["name"] == "DroppedTarget"),
        "dropped target must not be reported: {report}"
    );

    let output = run(&[
        "--query-nearby-objects",
        table_arg,
        "--x",
        "50",
        "--y",
        "50",
        "--radius",
        "300",
        "--collidable-only",
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let report: Value = serde_json::from_slice(&output.stdout)?;
    assert!(
        !report["objects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["name"] == "DroppedTarget"),
        "dropped target must be filtered by --collidable-only: {report}"
    );
    assert!(
        report["objects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["name"] == "ActiveTarget"),
        "active target control must remain visible: {report}"
    );

    let output = run(&["--report-collisions", table_arg, "--ball-size", "50"]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let report: Value = serde_json::from_slice(&output.stdout)?;
    assert!(
        !report["collisions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["a"]["name"] == "DroppedTarget" || row["b"]["name"] == "DroppedTarget"),
        "dropped target must be absent from collision findings: {report}"
    );
    Ok(())
}

#[test]
fn containment_carries_inside_flags_and_closest_features() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("Containment.vpx");
    vpin::vpx::new_minimal_vpx(&path)?;
    let mut table = vpin::vpx::read(&path)?;

    let add_square_wall = |table: &mut vpin::vpx::VPX, name: &str, x0: f32| {
        let mut wall = vpin::vpx::gameitem::wall::Wall::default();
        wall.name = name.into();
        wall.is_collidable = true;
        wall.height_bottom = 0.0;
        wall.height_top = 50.0;
        wall.drag_points = vec![
            point(x0, 0.0),
            point(x0 + 100.0, 0.0),
            point(x0 + 100.0, 100.0),
            point(x0, 100.0),
        ];
        table.add_game_item(GameItemEnum::Wall(wall));
    };
    add_square_wall(&mut table, "WallContainBumper", 0.0);
    let mut bumper = vpin::vpx::gameitem::bumper::Bumper::default();
    bumper.name = "BumperInside".into();
    bumper.center.x = 50.0;
    bumper.center.y = 50.0;
    bumper.radius = 10.0;
    bumper.height_scale = 50.0;
    table.add_game_item(GameItemEnum::Bumper(bumper));

    add_square_wall(&mut table, "WallContainCapsule", 200.0);
    let mut flipper = vpin::vpx::gameitem::flipper::Flipper::default();
    flipper.name = "CapsuleInside".into();
    flipper.center.x = 250.0;
    flipper.center.y = 50.0;
    flipper.flipper_radius_max = 20.0;
    flipper.base_radius = 5.0;
    flipper.end_radius = 5.0;
    flipper.start_angle = 0.0;
    flipper.height = 50.0;
    flipper.is_enabled = true;
    table.add_game_item(GameItemEnum::Flipper(flipper));

    // Crossing rectangles partially overlap; neither truly contains the other.
    add_square_wall(&mut table, "CrossingWallA", 500.0);
    let mut wall_b = vpin::vpx::gameitem::wall::Wall::default();
    wall_b.name = "CrossingWallB".into();
    wall_b.is_collidable = true;
    wall_b.height_bottom = 0.0;
    wall_b.height_top = 50.0;
    wall_b.drag_points = vec![
        point(550.0, 50.0),
        point(650.0, 50.0),
        point(650.0, 150.0),
        point(550.0, 150.0),
    ];
    table.add_game_item(GameItemEnum::Wall(wall_b));

    // A wall wholly inside a bumper circle is true containment.
    add_square_wall(&mut table, "SmallInnerWall", 780.0);
    let mut bumper_container = vpin::vpx::gameitem::bumper::Bumper::default();
    bumper_container.name = "ContainerBumper".into();
    bumper_container.center.x = 830.0;
    bumper_container.center.y = 50.0;
    bumper_container.radius = 100.0;
    bumper_container.height_scale = 50.0;
    table.add_game_item(GameItemEnum::Bumper(bumper_container));
    vpin::vpx::write(&path, &table)?;

    let output = run(&[
        "--report-collisions",
        path.to_str().unwrap(),
        "--ball-size",
        "50",
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let report: Value = serde_json::from_slice(&output.stdout)?;
    let collisions = report["collisions"].as_array().unwrap();
    let find_pair = |first: &str, second: &str| -> Value {
        collisions
            .iter()
            .find(|row| {
                (row["a"]["name"] == first && row["b"]["name"] == second)
                    || (row["a"]["name"] == second && row["b"]["name"] == first)
            })
            .unwrap_or_else(|| panic!("missing pair {first}/{second}: {report}"))
            .clone()
    };
    for (wall_name, inner_name) in [
        ("WallContainBumper", "BumperInside"),
        ("WallContainCapsule", "CapsuleInside"),
    ] {
        let finding = find_pair(wall_name, inner_name);
        assert_eq!(finding["code"], "overlap", "{finding}");
        approx(finding["gap"].as_f64().unwrap(), 0.0);
        let wall = if finding["a"]["name"] == wall_name {
            &finding["a"]
        } else {
            &finding["b"]
        };
        let inner = if finding["a"]["name"] == inner_name {
            &finding["a"]
        } else {
            &finding["b"]
        };
        assert_eq!(
            wall["inside"], true,
            "containing wall inside flag: {finding}"
        );
        assert_eq!(
            inner["inside"], false,
            "contained shape inside flag: {finding}"
        );
        assert!(wall["closest_point"].is_array(), "{finding}");
        assert!(inner["closest_point"].is_array(), "{finding}");
    }

    let crossing = find_pair("CrossingWallA", "CrossingWallB");
    assert_eq!(crossing["code"], "overlap", "{crossing}");
    assert_eq!(crossing["a"]["inside"], false, "{crossing}");
    assert_eq!(crossing["b"]["inside"], false, "{crossing}");
    let a_point = crossing["a"]["closest_point"].as_array().unwrap();
    let b_point = crossing["b"]["closest_point"].as_array().unwrap();
    assert_eq!(a_point.len(), 2, "{crossing}");
    assert_eq!(b_point.len(), 2, "{crossing}");
    approx(
        crossing["a"]["closest_segment"]["centerline_distance"]
            .as_f64()
            .unwrap(),
        0.0,
    );

    let circle_pair = find_pair("SmallInnerWall", "ContainerBumper");
    assert_eq!(circle_pair["code"], "overlap", "{circle_pair}");
    assert_eq!(circle_pair["a"]["inside"], false, "{circle_pair}");
    assert_eq!(circle_pair["b"]["inside"], true, "{circle_pair}");
    Ok(())
}

#[test]
fn spatial_mcp_classifies_validation_and_execution_errors() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let table = fixture_in(dir.path(), "Spatial.vpx")?;
    std::fs::write(dir.path().join("Corrupt.vpx"), b"not a real vpx table")?;
    let root = dir.path().to_str().unwrap();
    let mut client = McpClient::spawn(&[("VPX_TABLES_ROOT", root)]);
    let _ = table;

    for (tool, valid_args) in [
        (
            "vpx_query_nearby_objects",
            json!({"path": "Corrupt.vpx", "x": 10.0, "y": 20.0, "radius": 30.0}),
        ),
        (
            "vpx_report_collisions",
            json!({"path": "Corrupt.vpx", "ball_size": 50.0}),
        ),
    ] {
        let reply = client.request("tools/call", json!({"name": tool, "arguments": valid_args}));
        let code = reply["error"]["code"]
            .as_i64()
            .or_else(|| reply["result"]["error"]["code"].as_i64());
        assert_eq!(
            code,
            Some(-32603),
            "corrupt table must be an internal error for {tool}: {reply}"
        );
    }

    for (tool, invalid_args) in [
        (
            "vpx_query_nearby_objects",
            json!({"path": "Spatial.vpx", "x": 10.0, "y": 20.0, "radius": 0.0}),
        ),
        (
            "vpx_report_collisions",
            json!({"path": "Spatial.vpx", "ball_size": 0.0}),
        ),
    ] {
        let reply = client.request(
            "tools/call",
            json!({"name": tool, "arguments": invalid_args}),
        );
        let code = reply["error"]["code"]
            .as_i64()
            .or_else(|| reply["result"]["error"]["code"].as_i64());
        assert_eq!(
            code,
            Some(-32602),
            "invalid input must be invalid_params for {tool}: {reply}"
        );
    }
    Ok(())
}

#[test]
fn unknown_ramp_type_matches_flat_fallback_in_spatial_query() -> anyhow::Result<()> {
    use vpin::vpx::gameitem::ramp::RampType;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("UnknownRampType.vpx");
    vpin::vpx::new_minimal_vpx(&path)?;
    let mut table = vpin::vpx::read(&path)?;
    let mut ramp = vpin::vpx::gameitem::ramp::Ramp::default();
    ramp.name = "UnknownRamp".into();
    ramp.ramp_type = RampType::Other(999);
    ramp.height_bottom = 0.0;
    ramp.height_top = 0.0;
    ramp.width_bottom = 40.0;
    ramp.width_top = 40.0;
    ramp.wire_diameter = 8.0;
    ramp.wire_distance_x = 100.0;
    ramp.is_collidable = true;
    ramp.drag_points = vec![point(100.0, 100.0), point(300.0, 100.0)];
    table.add_game_item(GameItemEnum::Ramp(ramp));
    vpin::vpx::write(&path, &table)?;

    let output = run(&[
        "--query-nearby-objects",
        path.to_str().unwrap(),
        "--x",
        "200",
        "--y",
        "145",
        "--radius",
        "100",
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let report: Value = serde_json::from_slice(&output.stdout)?;
    let ramp = &report["objects"][0];
    assert_eq!(ramp["name"], "UnknownRamp");
    approx(ramp["distance"].as_f64().unwrap(), 25.0);
    approx(ramp["closest_segment"]["radius"].as_f64().unwrap(), 20.0);
    Ok(())
}

#[test]
fn spatial_cli_corrupt_table_returns_execution_exit_code_four() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let corrupt = dir.path().join("Corrupt.vpx");
    std::fs::write(&corrupt, b"not a real vpx table")?;
    let path = corrupt.to_str().unwrap();

    let output = run(&[
        "--query-nearby-objects",
        path,
        "--x",
        "10",
        "--y",
        "20",
        "--radius",
        "30",
    ]);
    assert_eq!(output.status.code(), Some(4), "{}", text(&output.stderr));
    assert!(
        text(&output.stderr).contains("VPX_SPATIAL_QUERY_EXECUTION_ERROR"),
        "{}",
        text(&output.stderr)
    );

    let output = run(&["--report-collisions", path, "--ball-size", "50"]);
    assert_eq!(output.status.code(), Some(4), "{}", text(&output.stderr));
    assert!(
        text(&output.stderr).contains("VPX_COLLISION_REPORT_EXECUTION_ERROR"),
        "{}",
        text(&output.stderr)
    );
    Ok(())
}

#[test]
fn containment_rejects_protruding_circle_and_capsule_caps() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("ProtrudingContainment.vpx");
    vpin::vpx::new_minimal_vpx(&path)?;
    let mut table = vpin::vpx::read(&path)?;

    let mut diamond = vpin::vpx::gameitem::wall::Wall::default();
    diamond.name = "DiamondWall".into();
    diamond.is_collidable = true;
    diamond.height_bottom = 0.0;
    diamond.height_top = 50.0;
    diamond.drag_points = vec![
        point(500.0, 400.0),
        point(600.0, 500.0),
        point(500.0, 600.0),
        point(400.0, 500.0),
    ];
    table.add_game_item(GameItemEnum::Wall(diamond));
    let mut corner_circle = vpin::vpx::gameitem::bumper::Bumper::default();
    corner_circle.name = "CornerCircle".into();
    corner_circle.center.x = 500.0;
    corner_circle.center.y = 450.0;
    corner_circle.radius = 45.0;
    corner_circle.height_scale = 50.0;
    table.add_game_item(GameItemEnum::Bumper(corner_circle));

    let mut circle_container = vpin::vpx::gameitem::bumper::Bumper::default();
    circle_container.name = "CircleContainer".into();
    circle_container.center.x = 800.0;
    circle_container.center.y = 500.0;
    circle_container.radius = 50.0;
    circle_container.height_scale = 50.0;
    table.add_game_item(GameItemEnum::Bumper(circle_container));
    let mut axial_capsule = vpin::vpx::gameitem::flipper::Flipper::default();
    axial_capsule.name = "AxialCapsule".into();
    axial_capsule.center.x = 845.0;
    axial_capsule.center.y = 500.0;
    axial_capsule.flipper_radius_max = 90.0;
    axial_capsule.base_radius = 10.0;
    axial_capsule.end_radius = 10.0;
    axial_capsule.start_angle = 0.0;
    axial_capsule.height = 50.0;
    axial_capsule.is_enabled = true;
    table.add_game_item(GameItemEnum::Flipper(axial_capsule));
    vpin::vpx::write(&path, &table)?;

    let output = run(&[
        "--report-collisions",
        path.to_str().unwrap(),
        "--ball-size",
        "40",
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let report: Value = serde_json::from_slice(&output.stdout)?;
    let collisions = report["collisions"].as_array().unwrap();
    let find_pair = |first: &str, second: &str| -> Value {
        collisions
            .iter()
            .find(|row| {
                (row["a"]["name"] == first && row["b"]["name"] == second)
                    || (row["a"]["name"] == second && row["b"]["name"] == first)
            })
            .unwrap_or_else(|| panic!("missing pair {first}/{second}: {report}"))
            .clone()
    };
    for (first, second) in [
        ("DiamondWall", "CornerCircle"),
        ("CircleContainer", "AxialCapsule"),
    ] {
        let finding = find_pair(first, second);
        assert_eq!(finding["a"]["inside"], false, "{finding}");
        assert_eq!(finding["b"]["inside"], false, "{finding}");
    }
    Ok(())
}

#[test]
fn polygon_containment_handles_concavities_and_tapered_capsules() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("PolygonContainment.vpx");
    vpin::vpx::new_minimal_vpx(&path)?;
    let mut table = vpin::vpx::read(&path)?;

    // U-shaped concave wall with an open notch in the middle of the top.
    let mut u_wall = vpin::vpx::gameitem::wall::Wall::default();
    u_wall.name = "UShapeWall".into();
    u_wall.is_collidable = true;
    u_wall.height_bottom = 0.0;
    u_wall.height_top = 50.0;
    u_wall.drag_points = vec![
        point(0.0, 0.0),
        point(300.0, 0.0),
        point(300.0, 300.0),
        point(240.0, 300.0),
        point(240.0, 100.0),
        point(60.0, 100.0),
        point(60.0, 300.0),
        point(0.0, 300.0),
    ];
    table.add_game_item(GameItemEnum::Wall(u_wall));
    // All four corners are in the U arms, but its horizontal edges span the
    // outside notch.
    let mut spanning = vpin::vpx::gameitem::wall::Wall::default();
    spanning.name = "SpanningRectangle".into();
    spanning.is_collidable = true;
    spanning.height_bottom = 0.0;
    spanning.height_top = 50.0;
    spanning.drag_points = vec![
        point(40.0, 150.0),
        point(260.0, 150.0),
        point(260.0, 200.0),
        point(40.0, 200.0),
    ];
    table.add_game_item(GameItemEnum::Wall(spanning));

    let mut container = vpin::vpx::gameitem::wall::Wall::default();
    container.name = "TaperContainer".into();
    container.is_collidable = true;
    container.height_bottom = 0.0;
    container.height_top = 50.0;
    container.drag_points = vec![
        point(500.0, 0.0),
        point(700.0, 0.0),
        point(700.0, 200.0),
        point(500.0, 200.0),
    ];
    table.add_game_item(GameItemEnum::Wall(container));
    // Base radius 20 sits 50 VPU from the left edge; tip radius 5 sits 10 VPU
    // from the right edge, so a max-radius check would falsely reject it.
    let mut tapered = vpin::vpx::gameitem::flipper::Flipper::default();
    tapered.name = "TaperedCapsule".into();
    tapered.center.x = 550.0;
    tapered.center.y = 100.0;
    tapered.flipper_radius_max = 140.0;
    tapered.base_radius = 20.0;
    tapered.end_radius = 5.0;
    tapered.start_angle = 180.0;
    tapered.height = 50.0;
    tapered.is_enabled = true;
    table.add_game_item(GameItemEnum::Flipper(tapered));
    vpin::vpx::write(&path, &table)?;

    let output = run(&[
        "--report-collisions",
        path.to_str().unwrap(),
        "--ball-size",
        "30",
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let report: Value = serde_json::from_slice(&output.stdout)?;
    let collisions = report["collisions"].as_array().unwrap();
    let find_pair = |first: &str, second: &str| -> Value {
        collisions
            .iter()
            .find(|row| {
                (row["a"]["name"] == first && row["b"]["name"] == second)
                    || (row["a"]["name"] == second && row["b"]["name"] == first)
            })
            .unwrap_or_else(|| panic!("missing pair {first}/{second}: {report}"))
            .clone()
    };

    let spanning_pair = find_pair("UShapeWall", "SpanningRectangle");
    assert_eq!(spanning_pair["a"]["inside"], false, "{spanning_pair}");
    assert_eq!(spanning_pair["b"]["inside"], false, "{spanning_pair}");

    let tapered_pair = find_pair("TaperContainer", "TaperedCapsule");
    let container = if tapered_pair["a"]["name"] == "TaperContainer" {
        &tapered_pair["a"]
    } else {
        &tapered_pair["b"]
    };
    let capsule = if tapered_pair["a"]["name"] == "TaperedCapsule" {
        &tapered_pair["a"]
    } else {
        &tapered_pair["b"]
    };
    assert_eq!(container["inside"], true, "{tapered_pair}");
    assert_eq!(capsule["inside"], false, "{tapered_pair}");
    Ok(())
}
