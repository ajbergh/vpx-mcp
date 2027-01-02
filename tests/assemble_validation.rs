//! CLI coverage for the bounded extracted-tree validator
//! (`vpx-mcp --assemble-validate <dir> [--json <fresh file>]`).
//!
//! Every tree is generated in a temporary directory; no VPX host is launched.
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_vpx-mcp")
}

fn run(args: &[&str]) -> Output {
    Command::new(binary())
        .args(args)
        .env_remove("VPX_SCRIPT_ROOTS")
        .output()
        .expect("run vpx-mcp")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn parse_report(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|error| panic!("stdout is not JSON: {error}\n{}", text(&output.stdout)))
}

fn codes(report: &Value) -> Vec<String> {
    report["findings"]
        .as_array()
        .map(|findings| {
            findings
                .iter()
                .map(|finding| finding["code"].as_str().unwrap_or_default().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn points(coords: &[(f64, f64)]) -> Value {
    Value::Array(
        coords
            .iter()
            .map(|(x, y)| json!({"x": x, "y": y, "z": 0.0}))
            .collect(),
    )
}

fn typed(kind: &str, payload: Value) -> Value {
    let mut map = serde_json::Map::new();
    map.insert(kind.to_string(), payload);
    Value::Object(map)
}

fn write_json(path: &Path, value: &Value) -> anyhow::Result<()> {
    fs::write(path, serde_json::to_vec_pretty(value)?)?;
    Ok(())
}

fn write_item(dir: &Path, file: &str, kind: &str, payload: Value) -> anyhow::Result<()> {
    let items_dir = dir.join("gameitems");
    fs::create_dir_all(&items_dir)?;
    write_json(&items_dir.join(file), &typed(kind, payload))?;
    Ok(())
}

fn write_index(dir: &Path, file_names: &[&str]) -> anyhow::Result<()> {
    let entries: Vec<Value> = file_names
        .iter()
        .map(|file_name| json!({"file_name": file_name}))
        .collect();
    write_json(&dir.join("gameitems.json"), &Value::Array(entries))?;
    Ok(())
}

fn init_tree(dir: &Path, script: &str) -> anyhow::Result<()> {
    fs::create_dir_all(dir.join("images"))?;
    fs::create_dir_all(dir.join("sounds"))?;
    write_json(&dir.join("gamedata.json"), &json!({}))?;
    write_json(&dir.join("info.json"), &json!({}))?;
    write_json(&dir.join("collections.json"), &json!([]))?;
    write_json(&dir.join("materials.json"), &json!([]))?;
    write_json(&dir.join("images.json"), &json!([]))?;
    fs::write(dir.join("script.vbs"), script)?;
    Ok(())
}

/// A clean minimal extracted tree: one of each geometry-bearing object type
/// plus a timer and a kicker, a matching trigger handler and empty catalogs.
fn valid_tree(dir: &Path) -> anyhow::Result<()> {
    init_tree(
        dir,
        "Sub Trig1_Hit()\r\nEnd Sub\r\nSub Noop()\r\nEnd Sub\r\n",
    )?;
    write_item(
        dir,
        "wall.Wall1.json",
        "Wall",
        json!({
            "name": "Wall1",
            "hit_event": false,
            "is_droppable": false,
            "is_slingshot": false,
            "image": "",
            "side_image": "",
            "top_material": "",
            "side_material": "",
            "slingshot_material": "",
            "drag_points": points(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)]),
        }),
    )?;
    write_item(
        dir,
        "light.Light1.json",
        "Light",
        json!({
            "name": "Light1",
            "image": "",
            "is_bulb_light": false,
            "drag_points": points(&[(0.0, 0.0), (40.0, 0.0), (40.0, 40.0), (0.0, 40.0)]),
        }),
    )?;
    write_item(
        dir,
        "ramp.Ramp1.json",
        "Ramp",
        json!({
            "name": "Ramp1",
            "image": "",
            "material": "",
            "drag_points": points(&[(300.0, 300.0), (400.0, 300.0)]),
        }),
    )?;
    write_item(
        dir,
        "rubber.Rubber1.json",
        "Rubber",
        json!({
            "name": "Rubber1",
            "image": "",
            "material": "",
            "drag_points": points(&[(0.0, 0.0), (100.0, 0.0), (50.0, 60.0)]),
        }),
    )?;
    write_item(
        dir,
        "flasher.Flasher1.json",
        "Flasher",
        json!({
            "name": "Flasher1",
            "image_a": "",
            "image_b": "",
            "drag_points": points(&[(0.0, 0.0), (100.0, 0.0), (100.0, 80.0)]),
        }),
    )?;
    write_item(
        dir,
        "kicker.Kicker1.json",
        "Kicker",
        json!({
            "name": "Kicker1",
            "radius": 25.0,
            "orientation": 0.0,
            "hit_height": 35.0,
            "is_enabled": true,
        }),
    )?;
    write_item(
        dir,
        "timer.Timer1.json",
        "Timer",
        json!({
            "name": "Timer1",
            "timer_interval": 100,
            "is_timer_enabled": false,
        }),
    )?;
    write_item(
        dir,
        "trigger.Trig1.json",
        "Trigger",
        json!({
            "name": "Trig1",
            "radius": 25.0,
            "shape": "wire_a",
            "hit_height": 50.0,
            "material": "",
            "surface": "",
            "drag_points": points(&[(0.0, 0.0), (50.0, 0.0), (25.0, 50.0)]),
        }),
    )?;
    write_index(
        dir,
        &[
            "wall.Wall1.json",
            "light.Light1.json",
            "ramp.Ramp1.json",
            "rubber.Rubber1.json",
            "flasher.Flasher1.json",
            "kicker.Kicker1.json",
            "timer.Timer1.json",
            "trigger.Trig1.json",
        ],
    )
}

#[test]
fn valid_minimal_tree_is_clean() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    valid_tree(temp.path())?;
    let out = run(&["--assemble-validate", temp.path().to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let report = parse_report(&out);
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["status"], "clean");
    assert_eq!(report["runtime_tested"], false);
    assert_eq!(report["counts"]["game_items"], 8);
    assert_eq!(report["counts"]["walls"], 1);
    assert_eq!(report["counts"]["lights"], 1);
    assert_eq!(report["counts"]["triggers"], 1);
    assert_eq!(report["counts"]["ramps"], 1);
    assert_eq!(report["counts"]["rubbers"], 1);
    assert_eq!(report["counts"]["flashers"], 1);
    assert_eq!(report["counts"]["kickers"], 1);
    assert_eq!(report["counts"]["timers"], 1);
    assert_eq!(report["counts"]["findings"], 0);
    assert_eq!(report["findings"].as_array().map(Vec::len), Some(0));
    let rules_run: Vec<&str> = report["rules_run"]
        .as_array()
        .expect("rules_run")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(rules_run.contains(&"geometry.points"), "{report}");
    assert!(rules_run.contains(&"geometry.preflight"), "{report}");
    let not_run = report["rules_not_run"].as_array().expect("rules_not_run");
    for rule in [
        "script.globalplugin-collision",
        "script.core-vbs-collision",
        "script.solcallback-builtin-collision",
    ] {
        assert!(
            not_run.iter().any(|entry| entry["rule"] == rule),
            "{rule} missing: {report}"
        );
        assert!(!rules_run.contains(&rule), "{rule} in rules_run: {report}");
    }

    let report_path = temp.path().join("report.json");
    let out = run(&[
        "--assemble-validate",
        temp.path().to_str().unwrap(),
        "--json",
        report_path.to_str().unwrap(),
    ]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let written: Value = serde_json::from_slice(&fs::read(&report_path)?)?;
    assert_eq!(written, parse_report(&out));
    Ok(())
}

#[test]
fn malformed_shapes_and_geometry_are_detected() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    init_tree(dir, "Sub Noop()\r\nEnd Sub\r\n")?;
    write_item(
        dir,
        "wall.TooFew.json",
        "Wall",
        json!({"name": "TooFew", "drag_points": points(&[(0.0, 0.0)])}),
    )?;
    write_item(
        dir,
        "wall.Sling.json",
        "Wall",
        json!({
            "name": "Sling",
            "drag_points": [
                {"x": 0.0, "y": 0.0, "z": 0.0, "is_slingshot": true},
                {"x": 50.0, "y": 0.0, "z": 0.0, "is_slingshot": true}
            ]
        }),
    )?;
    write_item(
        dir,
        "light.NaN.json",
        "Light",
        json!({
            "name": "NaNL",
            "drag_points": [
                {"x": "NaN|0000c07f", "y": 0.0, "z": 0.0},
                {"x": 10.0, "y": 0.0, "z": 0.0},
                {"x": 10.0, "y": 10.0, "z": 0.0}
            ]
        }),
    )?;
    write_item(
        dir,
        "light.Zero.json",
        "Light",
        json!({
            "name": "ZeroL",
            "drag_points": points(&[(5.0, 5.0), (5.0, 5.0), (5.0, 5.0)])
        }),
    )?;
    write_item(
        dir,
        "wall.Malformed.json",
        "Wall",
        json!({
            "name": "MalWall",
            "drag_points": [
                {"x": 0.0, "y": 0.0},
                {"x": 10.0}
            ]
        }),
    )?;
    write_item(
        dir,
        "ramp.Short.json",
        "Ramp",
        json!({"name": "BadRamp", "drag_points": points(&[(0.0, 0.0)])}),
    )?;
    write_item(
        dir,
        "rubber.Short.json",
        "Rubber",
        json!({"name": "BadRubber", "drag_points": points(&[(0.0, 0.0), (10.0, 0.0)])}),
    )?;
    write_item(
        dir,
        "flasher.Short.json",
        "Flasher",
        json!({"name": "BadFlash", "drag_points": points(&[(0.0, 0.0), (10.0, 0.0)])}),
    )?;
    write_item(
        dir,
        "trigger.Bad.json",
        "Trigger",
        json!({
            "name": "BadTrig",
            "radius": 0.0,
            "shape": "wire_a",
            "hit_height": 50.0,
            "drag_points": points(&[(0.0, 0.0), (10.0, 0.0)])
        }),
    )?;
    write_index(
        dir,
        &[
            "wall.TooFew.json",
            "wall.Sling.json",
            "light.NaN.json",
            "light.Zero.json",
            "wall.Malformed.json",
            "ramp.Short.json",
            "rubber.Short.json",
            "flasher.Short.json",
            "trigger.Bad.json",
        ],
    )?;

    let out = run(&["--assemble-validate", dir.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(3), "{}", text(&out.stderr));
    let report = parse_report(&out);
    let found = codes(&report);
    for code in [
        "geometry.points-too-few",
        "geometry.nonfinite-value",
        "geometry.zero-size",
        "geometry.malformed-point",
        "geometry.radius-invalid",
    ] {
        assert!(
            found.contains(&code.to_owned()),
            "{code} missing from {report}"
        );
    }
    let too_few: Vec<_> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|finding| finding["code"] == "geometry.points-too-few")
        .collect();
    // TooFew, Sling (slingshot needs 3), Malformed (1 valid point), BadRamp,
    // BadRubber (legal two-point rubber, downgraded to info), BadFlash and
    // BadTrig all report too few points.
    assert!(too_few.len() >= 5, "{report}");

    let bad_rubber = too_few
        .iter()
        .find(|finding| finding["object"] == "BadRubber")
        .unwrap_or_else(|| panic!("BadRubber finding missing: {report}"));
    assert_eq!(bad_rubber["severity"], "info", "{bad_rubber}");
    assert!(
        bad_rubber["fix"]
            .as_str()
            .unwrap_or_default()
            .contains("{x: 50.0, y: 60.0}"),
        "two-point rubber info must suggest a concrete loop point: {bad_rubber}"
    );
    Ok(())
}

#[test]
fn duplicate_and_invalid_names_are_detected() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    init_tree(dir, "Sub Noop()\r\nEnd Sub\r\n")?;
    let wall = |name: &str| {
        json!({
            "name": name,
            "drag_points": points(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)])
        })
    };
    write_item(dir, "wall.a.json", "Wall", wall("DupName"))?;
    write_item(dir, "wall.b.json", "Wall", wall("dupname"))?;
    write_item(dir, "wall.empty.json", "Wall", wall(""))?;
    write_item(dir, "wall.bad.json", "Wall", wall("1 bad name"))?;
    write_index(
        dir,
        &[
            "wall.a.json",
            "wall.b.json",
            "wall.empty.json",
            "wall.bad.json",
        ],
    )?;

    let out = run(&["--assemble-validate", dir.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(3), "{}", text(&out.stderr));
    let report = parse_report(&out);
    let found = codes(&report);
    assert!(found.contains(&"name.duplicate".to_owned()), "{report}");
    assert!(found.contains(&"name.empty".to_owned()), "{report}");
    assert!(
        found.contains(&"name.not-identifier".to_owned()),
        "{report}"
    );
    Ok(())
}

#[test]
fn timer_and_kicker_field_bounds_are_detected() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    init_tree(dir, "Sub Noop()\r\nEnd Sub\r\n")?;
    write_item(
        dir,
        "timer.zero.json",
        "Timer",
        json!({"name": "TimerZero", "timer_interval": 0, "is_timer_enabled": true}),
    )?;
    write_item(
        dir,
        "timer.neg.json",
        "Timer",
        json!({"name": "TimerNeg", "timer_interval": -5, "is_timer_enabled": true}),
    )?;
    write_item(
        dir,
        "timer.frame.json",
        "Timer",
        json!({"name": "TimerFrame", "timer_interval": -1, "is_timer_enabled": true}),
    )?;
    write_item(
        dir,
        "kicker.bad.json",
        "Kicker",
        json!({
            "name": "BadKicker",
            "radius": 0.0,
            "orientation": "Inf",
            "hit_height": 0.0,
            "is_enabled": true
        }),
    )?;
    write_index(
        dir,
        &[
            "timer.zero.json",
            "timer.neg.json",
            "timer.frame.json",
            "kicker.bad.json",
        ],
    )?;

    let out = run(&["--assemble-validate", dir.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(3), "{}", text(&out.stderr));
    let report = parse_report(&out);
    let found = codes(&report);
    assert!(
        found.contains(&"timer.interval-invalid".to_owned()),
        "{report}"
    );
    assert!(
        found.contains(&"kicker.radius-invalid".to_owned()),
        "{report}"
    );
    assert!(
        found.contains(&"geometry.nonfinite-value".to_owned()),
        "{report}"
    );
    assert!(
        found.contains(&"kicker.hit-height-invalid".to_owned()),
        "{report}"
    );
    let invalid_timers: Vec<_> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|finding| finding["code"] == "timer.interval-invalid")
        .collect();
    assert!(
        !invalid_timers
            .iter()
            .any(|finding| finding["object"] == "TimerFrame"),
        "interval -1 (per frame) must stay valid: {report}"
    );
    Ok(())
}

#[test]
fn stale_catalog_and_surface_references_are_detected() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    init_tree(dir, "Sub Noop()\r\nEnd Sub\r\n")?;
    write_json(&dir.join("materials.json"), &json!([{"name": "KnownMat"}]))?;
    write_json(&dir.join("images.json"), &json!([{"name": "KnownImg"}]))?;
    write_item(
        dir,
        "wall.ref.json",
        "Wall",
        json!({
            "name": "RefWall",
            "image": "MissingImg",
            "side_image": "KnownImg",
            "top_material": "MissingMat",
            "side_material": "KnownMat",
            "drag_points": points(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)])
        }),
    )?;
    write_item(
        dir,
        "trigger.ref.json",
        "Trigger",
        json!({
            "name": "RefTrig",
            "radius": 25.0,
            "shape": "wire_a",
            "hit_height": 50.0,
            "surface": "GhostSurface",
            "material": "KnownMat",
            "drag_points": points(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)])
        }),
    )?;
    write_index(dir, &["wall.ref.json", "trigger.ref.json"])?;

    let out = run(&["--assemble-validate", dir.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(3), "{}", text(&out.stderr));
    let report = parse_report(&out);
    let found = codes(&report);
    assert!(
        found.contains(&"reference.missing-image".to_owned()),
        "{report}"
    );
    assert!(
        found.contains(&"reference.missing-material".to_owned()),
        "{report}"
    );
    assert!(
        found.contains(&"reference.missing-surface".to_owned()),
        "{report}"
    );
    // Known references must not produce findings.
    let refs: Vec<_> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|finding| finding["code"] == "reference.missing-image")
        .collect();
    assert_eq!(refs.len(), 1, "{report}");
    Ok(())
}

#[test]
fn absent_optional_catalogs_are_noted_and_skipped() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    fs::create_dir_all(dir)?;
    write_json(&dir.join("gamedata.json"), &json!({}))?;
    write_item(
        dir,
        "wall.only.json",
        "Wall",
        json!({
            "name": "OnlyWall",
            "drag_points": points(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)])
        }),
    )?;
    write_index(dir, &["wall.only.json"])?;

    let out = run(&["--assemble-validate", dir.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let report = parse_report(&out);
    let not_run: Vec<_> = report["rules_not_run"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["rule"].as_str().unwrap_or_default().to_owned())
        .collect();
    for rule in [
        "references.images",
        "references.materials",
        "script.handlers",
    ] {
        assert!(
            not_run.contains(&rule.to_owned()),
            "{rule} missing: {report}"
        );
    }
    let notes = report["notes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|note| note.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    assert!(notes.contains("images catalog absent"), "{report}");
    assert!(notes.contains("materials catalog absent"), "{report}");
    assert!(notes.contains("script.vbs absent"), "{report}");
    Ok(())
}

#[test]
fn script_handler_consistency_is_checked() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    init_tree(dir, "Sub Ghost_Hit()\r\nEnd Sub\r\n")?;
    write_item(
        dir,
        "wall.hit.json",
        "Wall",
        json!({
            "name": "HitWall",
            "hit_event": true,
            "drag_points": points(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)])
        }),
    )?;
    write_item(
        dir,
        "trigger.orphan.json",
        "Trigger",
        json!({
            "name": "NoHandlerTrigger",
            "radius": 25.0,
            "shape": "wire_a",
            "hit_height": 50.0,
            "drag_points": points(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)])
        }),
    )?;
    write_index(dir, &["wall.hit.json", "trigger.orphan.json"])?;

    let out = run(&["--assemble-validate", dir.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(3), "{}", text(&out.stderr));
    let report = parse_report(&out);
    let findings = report["findings"].as_array().unwrap();
    let stale: Vec<_> = findings
        .iter()
        .filter(|finding| finding["code"] == "script.handler-without-object")
        .collect();
    assert_eq!(stale.len(), 1, "{report}");
    assert_eq!(stale[0]["object"], "ghost_hit");
    let missing: Vec<_> = findings
        .iter()
        .filter(|finding| finding["code"] == "script.object-without-handler")
        .map(|finding| finding["object"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert!(missing.contains(&"HitWall".to_owned()), "{report}");
    assert!(missing.contains(&"NoHandlerTrigger".to_owned()), "{report}");
    Ok(())
}

#[test]
fn output_no_clobber_and_invalid_inputs() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path().join("tree");
    fs::create_dir_all(&dir)?;
    valid_tree(&dir)?;

    let existing = temp.path().join("existing.json");
    fs::write(&existing, b"keep")?;
    let out = run(&[
        "--assemble-validate",
        dir.to_str().unwrap(),
        "--json",
        existing.to_str().unwrap(),
    ]);
    assert_eq!(out.status.code(), Some(4), "{}", text(&out.stderr));
    assert_eq!(fs::read(&existing)?, b"keep");

    let missing = temp.path().join("no-such-tree");
    let out = run(&["--assemble-validate", missing.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(2), "{}", text(&out.stderr));

    let file = temp.path().join("not-a-dir");
    fs::write(&file, b"x")?;
    let out = run(&["--assemble-validate", file.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(2), "{}", text(&out.stderr));

    let out = run(&["--assemble-validate", dir.to_str().unwrap(), "--bogus"]);
    assert_eq!(out.status.code(), Some(2), "{}", text(&out.stderr));

    let out = run(&["--assemble-validate"]);
    assert_eq!(out.status.code(), Some(2), "{}", text(&out.stderr));
    Ok(())
}

#[test]
fn malformed_json_and_unsafe_index_paths_are_findings() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    init_tree(dir, "Sub Noop()\r\nEnd Sub\r\n")?;
    write_item(
        dir,
        "wall.ok.json",
        "Wall",
        json!({
            "name": "OkWall",
            "drag_points": points(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)])
        }),
    )?;
    fs::write(dir.join("gameitems.json"), b"{not json")?;
    let out = run(&["--assemble-validate", dir.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(3), "{}", text(&out.stderr));
    let report = parse_report(&out);
    assert!(
        codes(&report).contains(&"schema.invalid-json".to_owned()),
        "{report}"
    );

    // Traversal in the index must be rejected, never followed.
    write_json(
        &dir.join("gameitems.json"),
        &json!([
            {"file_name": "wall.ok.json"},
            {"file_name": "../escape.json"}
        ]),
    )?;
    let out = run(&["--assemble-validate", dir.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(3), "{}", text(&out.stderr));
    let report = parse_report(&out);
    assert!(
        codes(&report).contains(&"tree.path-unsafe".to_owned()),
        "{report}"
    );
    Ok(())
}

#[test]
fn disabled_trigger_without_handler_is_clean() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let tree = dir.path().join("tree");
    fs::create_dir_all(&tree)?;
    init_tree(&tree, "")?;
    write_item(
        &tree,
        "trigger.Disabled.json",
        "Trigger",
        json!({
            "name": "Disabled",
            "radius": 25.0,
            "shape": "wire_a",
            "is_enabled": false,
            "hit_height": 50.0,
            "material": "",
            "surface": "",
            "drag_points": points(&[(0.0, 0.0), (50.0, 0.0), (25.0, 50.0)]),
        }),
    )?;
    write_index(&tree, &["trigger.Disabled.json"])?;
    let output = run(&["--assemble-validate", tree.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stdout));
    let report = parse_report(&output);
    assert_eq!(report["status"], "clean", "{report}");
    assert!(codes(&report).is_empty(), "{report}");
    Ok(())
}

/// Reviewer regression: geometry defects, compile findings and missing-script
/// reporting flow through the CLI assemble validator (not just unit helpers).
#[test]
fn geometry_and_compile_findings_appear_in_assemble_validate() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    init_tree(
        dir,
        "Sub Main()\r\n  Dim count\r\n  Dim count\r\nEnd Sub\r\n",
    )?;
    write_item(
        dir,
        "wall.Dup.json",
        "Wall",
        json!({
            "name": "DupWall",
            "drag_points": points(&[(0.0, 0.0), (0.0, 0.0), (100.0, 0.0), (0.0, 100.0)])
        }),
    )?;
    write_index(dir, &["wall.Dup.json"])?;
    let out = run(&["--assemble-validate", dir.to_str().unwrap()]);
    let report = parse_report(&out);
    let found = codes(&report);
    assert!(
        found.contains(&"wall.duplicate-points".to_owned()),
        "report={report}"
    );
    assert!(
        found.contains(&"script.duplicate-declaration".to_owned()),
        "report={report}"
    );
    let rules = report["rules_run"].as_array().expect("rules_run");
    assert!(
        rules.iter().any(|rule| rule == "geometry.preflight")
            && rules.iter().any(|rule| rule == "script.compile"),
        "report={report}"
    );

    let temp2 = tempfile::tempdir()?;
    let dir2 = temp2.path();
    init_tree(dir2, "")?;
    fs::remove_file(dir2.join("script.vbs"))?;
    let out = run(&["--assemble-validate", dir2.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let report = parse_report(&out);
    let not_run = report["rules_not_run"].as_array().expect("rules_not_run");
    assert!(
        not_run.iter().any(|entry| entry["rule"] == "script.compile"
            && entry["reason"]
                .as_str()
                .is_some_and(|reason| reason.contains("script.vbs is absent"))),
        "report={report}"
    );
    Ok(())
}

fn single_wall_tree(dir: &Path, script: &str) -> anyhow::Result<()> {
    init_tree(dir, script)?;
    write_item(
        dir,
        "wall.Wall1.json",
        "Wall",
        json!({
            "name": "Wall1",
            "hit_event": false,
            "is_droppable": false,
            "is_slingshot": false,
            "image": "",
            "side_image": "",
            "top_material": "",
            "side_material": "",
            "slingshot_material": "",
            "drag_points": points(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)]),
        }),
    )?;
    write_index(dir, &["wall.Wall1.json"])?;
    Ok(())
}

/// OI-27 / OI-41: full dialect lint findings (not just compile preflight)
/// surface in validation and dry-run with rule, severity, location and fix.
#[test]
fn dialect_lint_findings_appear_in_validate_and_dry_run() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path().join("ThenBareElse");
    single_wall_tree(
        &dir,
        "Sub Main()\r\n  If Shade Then Foo Else Bar\r\nEnd Sub\r\n",
    )?;
    let out = run(&["--assemble-validate", dir.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(3), "{}", text(&out.stderr));
    let report = parse_report(&out);
    let finding = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|finding| finding["code"] == "dialect.then-bare-else")
        .unwrap_or_else(|| panic!("then-bare-else missing: {report}"));
    assert_eq!(finding["severity"], "warning", "{finding}");
    assert_eq!(finding["line"], 2, "{finding}");
    assert!(
        !finding["fix"].as_str().unwrap_or_default().is_empty(),
        "{finding}"
    );
    assert!(
        report["rules_run"]
            .as_array()
            .unwrap()
            .iter()
            .any(|rule| rule == "script.compile"),
        "{report}"
    );

    let output = temp.path().join("ThenBareElse.vpx");
    let dry = run(&[
        "assemble",
        "--dry-run",
        "--json",
        dir.to_str().unwrap(),
        output.to_str().unwrap(),
    ]);
    assert_eq!(dry.status.code(), Some(3), "{}", text(&dry.stderr));
    assert!(!output.exists());
    let dry_report: Value = serde_json::from_slice(&dry.stdout)?;
    assert!(
        dry_report["validation"]["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|finding| finding["code"] == "dialect.then-bare-else"),
        "{dry_report}"
    );

    let temp2 = tempfile::tempdir()?;
    let dir2 = temp2.path().join("ConstRedefinition");
    single_wall_tree(
        &dir2,
        "Const Value = 1\r\nConst Value = 2\r\nSub Main()\r\nEnd Sub\r\n",
    )?;
    let out = run(&["--assemble-validate", dir2.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(3), "{}", text(&out.stderr));
    let report = parse_report(&out);
    let const_finding = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|finding| finding["code"] == "script.const-redefinition")
        .unwrap_or_else(|| panic!("const-redefinition missing: {report}"));
    assert_eq!(const_finding["line"], 2, "{const_finding}");
    assert!(
        !const_finding["fix"].as_str().unwrap_or_default().is_empty(),
        "{const_finding}"
    );
    Ok(())
}

/// OI-27: duplicate Dim is a compile-preflight finding promoted to error so
/// MCP `vpx_apply_assemble_tree allow_warnings=true` cannot bypass it.
#[test]
fn compile_preflight_findings_are_errors_in_assembly_validation() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    single_wall_tree(
        dir,
        "Option Explicit\r\nSub Main()\r\n  Dim count\r\n  Dim count\r\nEnd Sub\r\n",
    )?;
    let out = run(&["--assemble-validate", dir.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(3), "{}", text(&out.stderr));
    let report = parse_report(&out);
    let compile = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|finding| finding["code"] == "script.duplicate-declaration")
        .unwrap_or_else(|| panic!("duplicate declaration missing: {report}"));
    assert_eq!(compile["severity"], "error", "{compile}");
    assert_eq!(compile["line"], 4, "{compile}");
    assert_eq!(compile["column"], 7, "{compile}");
    Ok(())
}

/// OI-34 / OI-41: geometry notes, rules_not_run and truncation counts are
/// carried through the assemble report.
#[test]
fn geometry_notes_rules_and_truncation_are_propagated() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path().join("Notes");
    single_wall_tree(&dir, "Sub Main()\r\nEnd Sub\r\n")?;
    let out = run(&["--assemble-validate", dir.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let report = parse_report(&out);
    let notes = report["notes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(" ");
    assert!(notes.contains("BallSize defaults"), "{report}");
    assert!(notes.contains("approximated"), "{report}");
    assert!(notes.contains("static geometry analysis"), "{report}");
    let rules_run = report["rules_run"].as_array().unwrap();
    assert!(
        rules_run.iter().any(|rule| rule == "geometry.preflight")
            && rules_run
                .iter()
                .any(|rule| rule == "geometry.ramp-collider-interference"),
        "{report}"
    );
    assert!(
        !report["rules_not_run"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["rule"] == "geometry.preflight"),
        "{report}"
    );

    // Empty geometry propagates geometry.rules_not_run.
    let empty = temp.path().join("Empty");
    init_tree(&empty, "Sub Main()\r\nEnd Sub\r\n")?;
    let out = run(&["--assemble-validate", empty.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let empty_report = parse_report(&out);
    assert!(
        empty_report["rules_not_run"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["rule"] == "geometry"),
        "{empty_report}"
    );

    // More than MAX_FINDINGS geometry findings must count as truncated.
    let many = temp.path().join("Many");
    init_tree(&many, "Sub Main()\r\nEnd Sub\r\n")?;
    let mut files = Vec::new();
    for index in 0..205 {
        let file = format!("wall.Bad{index}.json");
        write_item(
            &many,
            &file,
            "Wall",
            json!({
                "name": format!("Bad{index}"),
                "is_collidable": false,
                "drag_points": points(&[
                    ((index * 10) as f64, 0.0),
                    ((index * 10 + 5) as f64, 0.0),
                ]),
            }),
        )?;
        files.push(file);
    }
    let file_refs: Vec<&str> = files.iter().map(String::as_str).collect();
    write_index(&many, &file_refs)?;
    let out = run(&["--assemble-validate", many.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(3), "{}", text(&out.stderr));
    let many_report = parse_report(&out);
    assert_eq!(many_report["counts"]["findings"], 205, "{many_report}");
    assert_eq!(
        many_report["counts"]["findings_truncated"], 5,
        "{many_report}"
    );
    assert_eq!(
        many_report["findings"].as_array().map(Vec::len),
        Some(200),
        "{many_report}"
    );
    let many_notes = many_report["notes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(" ");
    assert!(many_notes.contains("truncated"), "{many_report}");
    Ok(())
}

/// Reviewer regression: dialect rules_not_run propagate to the assemble report
/// and a token-limited script removes `script.compile` from rules_run.
#[test]
fn dialect_rules_not_run_and_token_limit_compile_are_reported() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path().join("SkippedDialect");
    single_wall_tree(&dir, "Sub Main()\r\nEnd Sub\r\n")?;
    let out = run(&["--assemble-validate", dir.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let report = parse_report(&out);
    let rules_run: Vec<&str> = report["rules_run"]
        .as_array()
        .expect("rules_run")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    for rule in [
        "script.globalplugin-collision",
        "script.core-vbs-collision",
        "script.solcallback-builtin-collision",
    ] {
        let entry = report["rules_not_run"]
            .as_array()
            .expect("rules_not_run")
            .iter()
            .find(|entry| entry["rule"] == rule)
            .unwrap_or_else(|| panic!("{rule} missing: {report}"));
        assert!(
            !entry["reason"].as_str().unwrap_or_default().is_empty(),
            "{entry}"
        );
        assert!(!rules_run.contains(&rule), "{rule} in rules_run: {report}");
    }

    let huge_dir = temp.path().join("HugeStatement");
    let mut expression = String::from("x = 1");
    for _ in 0..3000 {
        expression.push_str(" + 1");
    }
    let script =
        format!("Option Explicit\r\nSub Main()\r\n  Dim x\r\n  {expression}\r\nEnd Sub\r\n");
    single_wall_tree(&huge_dir, &script)?;
    let out = run(&["--assemble-validate", huge_dir.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(3), "{}", text(&out.stderr));
    let report = parse_report(&out);
    let not_run = report["rules_not_run"].as_array().expect("rules_not_run");
    let compile = not_run
        .iter()
        .find(|entry| entry["rule"] == "script.compile")
        .unwrap_or_else(|| panic!("script.compile not_run missing: {report}"));
    assert!(
        compile["reason"]
            .as_str()
            .unwrap_or_default()
            .contains("4096-token"),
        "{compile}"
    );
    assert!(
        !report["rules_run"]
            .as_array()
            .expect("rules_run")
            .iter()
            .any(|rule| rule == "script.compile"),
        "script.compile must not remain in rules_run: {report}"
    );
    Ok(())
}

#[test]
fn two_point_rubber_is_info_and_kicker_aim_check_is_opt_in_via_cli() -> anyhow::Result<()> {
    let rubber_dir = tempfile::tempdir()?;
    let rubber_root = rubber_dir.path();
    init_tree(rubber_root, "Sub Noop()\r\nEnd Sub\r\n")?;
    write_item(
        rubber_root,
        "rubber.Straight.json",
        "Rubber",
        json!({
            "name": "StraightRubber",
            "drag_points": points(&[(0.0, 0.0), (100.0, 0.0)]),
        }),
    )?;
    write_index(rubber_root, &["rubber.Straight.json"])?;
    let out = run(&["--assemble-validate", rubber_root.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(3), "{}", text(&out.stderr));
    let report = parse_report(&out);
    let finding = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|finding| finding["code"] == "geometry.points-too-few")
        .unwrap_or_else(|| panic!("rubber finding missing: {report}"));
    assert_eq!(finding["severity"], "info", "{finding}");
    assert!(
        finding["fix"]
            .as_str()
            .unwrap_or_default()
            .contains("straight rubber band"),
        "{finding}"
    );

    let aim_dir = tempfile::tempdir()?;
    let aim_root = aim_dir.path();
    init_tree(aim_root, "Sub Noop()\r\nEnd Sub\r\n")?;
    write_item(
        aim_root,
        "wall.AimWall.json",
        "Wall",
        json!({
            "name": "AimWall",
            "height_bottom": 0.0,
            "height_top": 50.0,
            "drag_points": points(&[
                (220.0, 120.0),
                (240.0, 120.0),
                (240.0, 180.0),
                (220.0, 180.0),
            ]),
        }),
    )?;
    write_item(
        aim_root,
        "kicker.Aimer.json",
        "Kicker",
        json!({
            "name": "Aimer",
            "center": {"x": 150.0, "y": 150.0},
            "radius": 20.0,
            "orientation": 0.0,
            "hit_height": 35.0,
            "is_enabled": true,
        }),
    )?;
    write_index(aim_root, &["wall.AimWall.json", "kicker.Aimer.json"])?;

    let default = run(&["--assemble-validate", aim_root.to_str().unwrap()]);
    assert_eq!(default.status.code(), Some(0), "{}", text(&default.stderr));
    let report = parse_report(&default);
    assert!(
        !codes(&report)
            .iter()
            .any(|code| code == "kicker.aim-blocked"),
        "{report}"
    );
    let opt_in = run(&[
        "--assemble-validate",
        "--geometry-kicker-aim",
        aim_root.to_str().unwrap(),
    ]);
    assert_eq!(opt_in.status.code(), Some(3), "{}", text(&opt_in.stderr));
    let report = parse_report(&opt_in);
    assert!(
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|finding| {
                finding["code"] == "kicker.aim-blocked" && finding["severity"] == "info"
            }),
        "{report}"
    );
    Ok(())
}
