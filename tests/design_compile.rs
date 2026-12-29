//! Phase 03: one versioned machine model compiles into a fresh run directory
//! with deterministic output and a generated-file ownership manifest. Every
//! fixture is a generated table; no donor content is used.
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use vpin::vpx;

fn design_bytes(profile: &str, format: u32) -> Vec<u8> {
    let mut machine = json!({
        "schema_version": 1,
        "profile": profile,
        "format_version": format,
        "table": {"name": "From Scratch Control", "author": "VPX MCP", "version": "0.1"},
        "bounds": {"left": 0.0, "top": 0.0, "right": 953.0, "bottom": 1976.0},
        "balls": 3,
        "assumptions": ["Playable bounds measured from the source pack"],
    });
    if profile == "vpw-modules" {
        machine["modules"] = json!(["nfozzy-physics", "fleep-sounds"]);
    }
    serde_json::to_vec_pretty(&machine).expect("design")
}

fn write_design(dir: &Path, bytes: &[u8]) -> Result<PathBuf> {
    let path = dir.join("machine.json");
    fs::write(&path, bytes)?;
    Ok(path)
}

fn run(design: &Path, run_root: &Path, resources: Option<&Path>) -> Result<(i32, Value, String)> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"));
    command
        .arg("--design-compile")
        .arg("--design")
        .arg(design)
        .arg("--run-root")
        .arg(run_root);
    command.env_remove("VPX_VPW_RESOURCES_ROOT");
    command.env_remove("VPX_VPW_TABLES_ROOT");
    if let Some(path) = resources {
        command.env("VPX_VPW_RESOURCES_ROOT", path);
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

fn strip_devices(extra_walls: u32) -> Vec<Value> {
    let mut devices = vec![
        json!({"kind": "flipper", "id": "flipper.left", "side": "left", "x": 260.0, "y": 1600.0, "length": 100.0, "strength": 2200.0}),
        json!({"kind": "flipper", "id": "flipper.right", "side": "right", "x": 700.0, "y": 1600.0, "length": 100.0, "strength": 2200.0}),
        json!({"kind": "plunger", "id": "plunger.main", "x": 890.0, "y": 1780.0, "stroke": 80.0}),
        json!({"kind": "gate", "id": "gate.shooter_exit", "x": 860.0, "y": 520.0, "length": 50.0, "height": 40.0, "rotation": -90.0}),
        json!({"kind": "trigger", "id": "trigger.shooter_lane", "x": 890.0, "y": 1620.0, "radius": 25.0}),
        json!({"kind": "kicker", "id": "kicker.release", "role": "release", "x": 890.0, "y": 1700.0, "radius": 20.0}),
        json!({"kind": "kicker", "id": "kicker.drain", "role": "drain", "x": 480.0, "y": 1900.0, "radius": 25.0}),
        json!({"kind": "target", "id": "target.score", "x": 150.0, "y": 600.0, "width": 25.0, "height": 60.0, "points": 100}),
        json!({"kind": "rubber", "id": "rubber.left", "points": [[100.0, 1300.0], [120.0, 1300.0], [120.0, 1400.0]], "height": 22.0}),
        json!({"kind": "wall", "id": "wall.shooter_inner", "points": [[820.0, 400.0], [860.0, 400.0], [860.0, 1900.0]], "height": 50.0}),
    ];
    for index in 0..extra_walls {
        devices.push(json!({
            "kind": "wall",
            "id": format!("wall.extra_{index}"),
            "points": [[10.0, 10.0], [20.0, 10.0], [20.0, 20.0]],
            "height": 40.0
        }));
    }
    devices
}

fn strip_design(extra_walls: u32) -> Vec<u8> {
    let mut machine: Value = serde_json::from_slice(&design_bytes("blank", 1080)).expect("design");
    machine["slope_degrees"] = json!(6.0);
    machine["glass_top_height"] = json!(260.0);
    machine["glass_bottom_height"] = json!(240.0);
    machine["devices"] = json!(strip_devices(extra_walls));
    serde_json::to_vec_pretty(&machine).expect("design")
}

fn verify(path: &Path) -> Result<Value> {
    let output = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"))
        .args(["--internal-vpxtool", "verify", "--json"])
        .arg(path)
        .output()?;
    assert!(output.status.success(), "verify failed");
    Ok(serde_json::from_slice(&output.stdout)?)
}

#[test]
fn repeated_blank_compiles_are_deterministic_for_1072_and_1080() -> Result<()> {
    for format in [1072u32, 1080u32] {
        let dir = tempfile::tempdir()?;
        let design = write_design(dir.path(), &design_bytes("blank", format))?;
        let before = fs::read(&design)?;
        let first_root = dir.path().join("runs/job/attempt-1");
        let second_root = dir.path().join("runs/job/attempt-2");
        let (code, first, stderr) = run(&design, &first_root, None)?;
        assert_eq!(code, 0, "{stderr}");
        assert_eq!(first["status"], "compiled");
        assert_eq!(first["profile"], "blank");
        assert_eq!(first["format_version"], format);
        assert_eq!(first["issues"], json!([]));
        assert_eq!(first["candidate"]["format_version"], format);
        assert_eq!(first["candidate"]["mac_verified"], true);
        assert_eq!(first["candidate"]["reopened_game_items"], 0);
        assert_eq!(first["candidate"]["script_bytes"], 0);
        assert_eq!(first["candidate"]["bounds"]["right"], 953.0);
        assert_eq!(first["candidate"]["bounds"]["bottom"], 1976.0);
        assert!(first["resources"].is_null(), "blank builds need no donor");

        let (code, second, stderr) = run(&design, &second_root, None)?;
        assert_eq!(code, 0, "{stderr}");
        // Semantic output is stable. The compound-file container records its
        // own timestamps, so byte equality is not claimed and the comparison
        // is the deterministic semantic expansion plus the reopened MAC.
        assert_eq!(
            first["semantic_snapshot_sha256"],
            second["semantic_snapshot_sha256"]
        );
        assert_eq!(second["candidate"]["mac_verified"], true);
        assert_eq!(second["candidate"]["format_version"], format);
        assert_eq!(second["candidate"]["bounds"], first["candidate"]["bounds"]);
        assert_eq!(fs::read(&design)?, before, "the design was modified");

        // The candidate reopens independently with a valid MAC.
        let candidate = first_root.join("candidate.vpx");
        let verified = verify(&candidate)?;
        assert_eq!(verified[0]["valid"], true, "{verified}");
        let reopened = vpx::read(&candidate)?;
        assert_eq!(reopened.version.u32(), format);
        assert_eq!(
            reopened.info.table_name.as_deref(),
            Some("From Scratch Control")
        );
        assert_eq!(reopened.info.author_name.as_deref(), Some("VPX MCP"));
        assert_eq!(reopened.gamedata.bottom, 1976.0);
        assert!(reopened.gameitems.is_empty());

        // The ownership manifest names exactly the generated files.
        let manifest: Value =
            serde_json::from_slice(&fs::read(first_root.join("ownership.json"))?)?;
        assert_eq!(manifest["schema_version"], 1);
        assert_eq!(manifest["profile"], "blank");
        assert_eq!(manifest["format_version"], format);
        assert_eq!(manifest["design_sha256"], first["design"]["sha256"]);
        assert_eq!(manifest["generated"].as_array().map(Vec::len), Some(1));
        assert_eq!(manifest["generated"][0]["path"], "candidate.vpx");
        assert_eq!(manifest["generated"][0]["role"], "candidate");
        assert_eq!(
            manifest["generated"][0]["sha256"],
            first["candidate"]["sha256"]
        );
    }
    Ok(())
}

#[test]
fn compiling_again_in_the_same_attempt_is_idempotent_and_conflicts_stop() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let design = write_design(dir.path(), &design_bytes("blank", 1080))?;
    let root = dir.path().join("runs/job/attempt-1");
    let (code, first, stderr) = run(&design, &root, None)?;
    assert_eq!(code, 0, "{stderr}");
    let candidate = root.join("candidate.vpx");
    let bytes = fs::read(&candidate)?;

    // Same design, same directory: nothing is rewritten.
    let (code, again, stderr) = run(&design, &root, None)?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(again["status"], "already_compiled");
    assert_eq!(again["candidate"]["sha256"], first["candidate"]["sha256"]);
    assert_eq!(fs::read(&candidate)?, bytes);

    // A manual edit of a generated file stops regeneration.
    let mut edited = bytes.clone();
    edited.extend_from_slice(b"manual-edit");
    fs::write(&candidate, &edited)?;
    let (code, blocked, stderr) = run(&design, &root, None)?;
    assert_eq!(code, 3, "{stderr}");
    assert_eq!(blocked["status"], "blocked");
    assert_eq!(blocked["issues"][0]["code"], "conflicting_manual_edit");
    assert_eq!(
        fs::read(&candidate)?,
        edited,
        "the manual edit was overwritten"
    );

    // Restore the file, then compile a changed design into the same attempt.
    fs::write(&candidate, &bytes)?;
    let changed_dir = dir.path().join("changed");
    fs::create_dir_all(&changed_dir)?;
    let changed = write_design(&changed_dir, &design_bytes("blank", 1072))?;
    let (code, blocked, stderr) = run(&changed, &root, None)?;
    assert_eq!(code, 3, "{stderr}");
    assert_eq!(
        blocked["issues"][0]["code"],
        "design_changed_needs_fresh_run"
    );
    Ok(())
}

#[test]
fn an_existing_destination_is_never_overwritten() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let design = write_design(dir.path(), &design_bytes("blank", 1080))?;
    let root = dir.path().join("runs/job/attempt-1");
    fs::create_dir_all(&root)?;
    fs::write(root.join("notes.txt"), b"operator notes")?;
    let (code, report, stderr) = run(&design, &root, None)?;
    assert_eq!(code, 3, "{stderr}");
    assert_eq!(report["issues"][0]["code"], "existing_destination_contents");
    assert_eq!(fs::read(root.join("notes.txt"))?, b"operator notes");
    assert!(!root.join("candidate.vpx").exists());
    assert!(!root.join("ownership.json").exists());
    Ok(())
}

#[test]
fn malformed_designs_unsupported_fields_and_formats_are_rejected() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("runs/job/attempt-1");

    // Malformed JSON.
    let broken = write_design(dir.path(), b"{not json")?;
    let (code, _, stderr) = run(&broken, &root, None)?;
    assert_eq!(code, 2);
    assert!(stderr.contains("VPX_DESIGN_INVALID_INPUT"), "{stderr}");

    // Unsupported field.
    let mut machine: Value = serde_json::from_slice(&design_bytes("blank", 1080))?;
    machine["mystery"] = json!(true);
    let unsupported = write_design(dir.path(), &serde_json::to_vec(&machine)?)?;
    let (code, _, stderr) = run(&unsupported, &root, None)?;
    assert_eq!(code, 2);
    assert!(stderr.contains("unknown field"), "{stderr}");

    // Bounds that cannot describe a playfield.
    let mut machine: Value = serde_json::from_slice(&design_bytes("blank", 1080))?;
    machine["bounds"]["right"] = json!(0.0);
    let collapsed = write_design(dir.path(), &serde_json::to_vec(&machine)?)?;
    let (code, _, stderr) = run(&collapsed, &root, None)?;
    assert_eq!(code, 2);
    assert!(stderr.contains("positive width"), "{stderr}");

    // Modules without the vpw-modules profile.
    let mut machine: Value = serde_json::from_slice(&design_bytes("blank", 1080))?;
    machine["modules"] = json!(["nfozzy-physics"]);
    let mismatched = write_design(dir.path(), &serde_json::to_vec(&machine)?)?;
    let (code, _, stderr) = run(&mismatched, &root, None)?;
    assert_eq!(code, 2, "{stderr}");

    // A format this project never constructs.
    let future = write_design(dir.path(), &design_bytes("blank", 1090))?;
    let (code, report, stderr) = run(&future, &root, None)?;
    assert_eq!(code, 3, "{stderr}");
    assert_eq!(report["status"], "blocked");
    assert_eq!(report["issues"][0]["code"], "unsupported_format");
    assert!(!root.join("candidate.vpx").exists());
    Ok(())
}

#[test]
fn a_requested_vpw_profile_reports_missing_resources_and_never_downgrades() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let design = write_design(dir.path(), &design_bytes("vpw-basic", 1080))?;
    let root = dir.path().join("runs/job/attempt-1");
    let (code, report, stderr) = run(&design, &root, None)?;
    assert_eq!(code, 3, "{stderr}");
    assert_eq!(report["status"], "blocked");
    assert_eq!(report["profile"], "vpw-basic");
    assert_eq!(report["issues"][0]["code"], "missing_vpw_basic_resource");
    let message = report["issues"][0]["message"].as_str().unwrap_or_default();
    assert!(message.contains("VPX_VPW_RESOURCES_ROOT"), "{message}");
    assert!(message.contains("vpuniverse.com"), "{message}");
    assert_eq!(report["resources"]["profile"], "vpw-basic");
    assert!(report["candidate"].is_null());
    assert!(
        !root.join("candidate.vpx").exists(),
        "a vpw build must not silently fall back to the blank control"
    );

    let modules = write_design(dir.path(), &design_bytes("vpw-modules", 1080))?;
    let (code, report, stderr) = run(&modules, &dir.path().join("runs/job/attempt-2"), None)?;
    assert_eq!(code, 3, "{stderr}");
    assert_eq!(
        report["issues"][0]["code"],
        "missing_vpw_reference_resource"
    );
    Ok(())
}

#[test]
fn a_local_basic_variant_is_staged_privately_and_its_source_stays_unchanged() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let resources = dir.path().join("resources");
    fs::create_dir_all(&resources)?;
    let variant = resources.join("VPW Basic.vpx");
    vpx::new_minimal_vpx(&variant)?;
    let mut table = vpx::read(&variant)?;
    table.info.table_name = Some("VPW Basic".into());
    table.set_script(
        "Sub UpdatePhysics()\r\n' nFozzy physics\r\nEnd Sub\r\n' Fleep mechanical sounds\r\n"
            .into(),
    );
    vpx::write(&variant, &table)?;
    let source_bytes = fs::read(&variant)?;

    let design = write_design(dir.path(), &design_bytes("vpw-basic", 1080))?;
    let root = dir.path().join("runs/job/attempt-1");
    let (code, report, stderr) = run(&design, &root, Some(&resources))?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["status"], "compiled");
    assert_eq!(report["resources"]["profile"], "vpw-basic");
    assert!(
        report["resources"]["detail"]
            .as_str()
            .is_some_and(|detail| detail.contains("staged the local 'basic' variant")),
        "{}",
        report["resources"]
    );
    // The staged copy is private to the run directory and byte equal to the
    // local source; the candidate is a new file with a different digest.
    let staged = fs::read(root.join("donor/vpw-variant.vpx"))?;
    assert_eq!(staged, source_bytes);
    assert_eq!(fs::read(&variant)?, source_bytes, "the source was modified");
    let manifest: Value = serde_json::from_slice(&fs::read(root.join("ownership.json"))?)?;
    let roles: Vec<_> = manifest["generated"]
        .as_array()
        .context("generated")?
        .iter()
        .map(|file| file["role"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(roles, ["staged_donor", "candidate"]);
    let donor_digest = manifest["generated"][0]["sha256"]
        .as_str()
        .unwrap_or_default();
    assert_ne!(
        donor_digest,
        report["candidate"]["sha256"].as_str().unwrap_or_default(),
        "the candidate must be a new output, not the donor bytes"
    );
    // Only the run directory received files.
    let mut entries: Vec<_> = fs::read_dir(dir.path())?
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    entries.sort();
    assert_eq!(entries, ["machine.json", "resources", "runs"]);
    Ok(())
}

#[test]
fn the_playable_strip_emits_one_ball_path_handlers_and_collections() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let design = write_design(dir.path(), &strip_design(0))?;
    let root = dir.path().join("runs/job/attempt-1");
    let (code, report, stderr) = run(&design, &root, None)?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["status"], "compiled");
    assert_eq!(
        report["strip"]["collections"],
        json!(["Flippers", "Switches", "Mechanisms"])
    );
    assert_eq!(
        report["strip"]["devices"].as_array().map(Vec::len),
        Some(10)
    );
    assert_eq!(report["strip"]["audit"]["duplicate_handlers"], json!([]));
    assert_eq!(report["strip"]["audit"]["missing_handlers"], json!([]));
    assert_eq!(
        report["strip"]["audit"]["unknown_object_handlers"],
        json!([])
    );
    assert_eq!(report["strip"]["audit"]["stale_demo_references"], json!([]));
    assert_eq!(report["candidate"]["reopened_game_items"], 10);
    assert!(report["candidate"]["script_bytes"].as_u64().unwrap_or(0) > 1000);

    let candidate = root.join("candidate.vpx");
    let table = vpx::read(&candidate)?;
    assert_eq!(table.gameitems.len(), 10);
    assert_eq!(table.gamedata.angle_tilt_max, 6.0);
    assert_eq!(table.gamedata.angle_tilt_min, 6.0);
    assert_eq!(table.gamedata.glass_top_height, 260.0);
    assert_eq!(table.gamedata.glass_bottom_height, Some(240.0));
    let collections: Vec<_> = table
        .collections
        .iter()
        .map(|collection| {
            (
                collection.name.clone(),
                collection.items.len(),
                collection.fire_events,
            )
        })
        .collect();
    assert_eq!(
        collections,
        [
            ("Flippers".to_owned(), 2, false),
            ("Switches".to_owned(), 4, true),
            ("Mechanisms".to_owned(), 4, false),
        ]
    );
    let names: Vec<_> = table
        .gameitems
        .iter()
        .map(|item| item.name().to_owned())
        .collect();
    for expected in [
        "FlipperLeft",
        "FlipperRight",
        "PlungerMain",
        "GateShooterExit",
        "TriggerShooterLane",
        "KickerRelease",
        "KickerDrain",
        "TargetScore",
        "RubberLeft",
        "WallShooterInner",
    ] {
        assert!(names.iter().any(|name| name == expected), "{expected}");
    }

    // The standalone script keeps the ball lifecycle, scoring and input
    // handlers separate and releases exactly one ball per ball. Its globals
    // carry the Strip prefix so a donor script cannot collide with them.
    // The plunger carries vpinball's nominal pull/release strength: a value
    // near zero leaves a pulled plunger unable to launch the ball (observed in
    // the first real player sessions).
    let plunger = table
        .gameitems
        .iter()
        .find_map(|item| match item {
            vpx::gameitem::GameItemEnum::Plunger(plunger) => Some(plunger),
            _ => None,
        })
        .context("plunger item")?;
    assert_eq!(plunger.speed_pull, 5.0);
    assert_eq!(plunger.speed_fire, 80.0);
    assert_eq!(plunger.stroke, 80.0);

    let script = table.gamedata.code.string.clone();
    assert_eq!(script.matches("CreateBall()").count(), 1, "{script}");
    assert_eq!(script.matches("StripScore = StripScore + 100").count(), 1);
    assert_eq!(
        script
            .matches("StripBallsRemaining = StripBallsRemaining - 1")
            .count(),
        1
    );
    assert_eq!(script.matches("Sub Table1_Init()").count(), 1);
    assert_eq!(script.matches("Option Explicit").count(), 1, "{script}");
    for declared in [
        "Dim StripScore",
        "Dim StripBallsRemaining",
        "Dim StripBallActive",
        "Dim StripCurrentBall",
        "Dim StripGameActive",
    ] {
        assert!(script.contains(declared), "{declared}");
    }
    assert!(script.contains("Sub KickerDrain_Hit()"));
    // The release kicker is switched on for the kick and off straight after it:
    // a kicker captures any ball entering it, so leaving it enabled makes the
    // ball stick in the kicker instead of resting against the plunger.
    assert_eq!(script.matches("KickerRelease.Enabled = True").count(), 1);
    assert_eq!(script.matches("KickerRelease.Enabled = False").count(), 1);
    let created = script
        .find("KickerRelease.CreateBall()")
        .context("CreateBall")?;
    let kicked = script.find("KickerRelease.Kick 0, 25").context("Kick")?;
    let disabled = script
        .find("KickerRelease.Enabled = False")
        .context("Enabled")?;
    assert!(created < kicked && kicked < disabled, "{script}");
    assert!(script.contains("KickerDrain.DestroyBall"));
    assert!(script.contains("Sub Table1_KeyDown(ByVal KeyCode)"));
    assert!(script.contains("LeftFlipperKey"));
    for stale in ["TargetLab1", "BumperTopLeft", "RampLeft"] {
        assert!(!script.contains(stale), "{stale}");
    }
    assert_eq!(verify(&candidate)?[0]["valid"], true);
    Ok(())
}

#[test]
fn a_second_device_claiming_one_role_is_refused() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut machine: Value = serde_json::from_slice(&strip_design(0))?;
    let mut devices = machine["devices"].as_array().cloned().context("devices")?;
    devices.push(json!({"kind": "target", "id": "target.bonus", "x": 200.0, "y": 900.0, "width": 25.0, "height": 60.0, "points": 250}));
    machine["devices"] = json!(devices);
    let design = write_design(dir.path(), &serde_json::to_vec(&machine)?)?;
    let (code, _, stderr) = run(&design, &dir.path().join("runs/job/a1"), None)?;
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("accepts one scoring target"), "{stderr}");
    assert!(stderr.contains("target.score") && stderr.contains("target.bonus"));

    // A second left flipper claims the same role.
    let mut machine: Value = serde_json::from_slice(&strip_design(0))?;
    let mut devices = machine["devices"].as_array().cloned().context("devices")?;
    devices.push(json!({"kind": "flipper", "id": "flipper.extra_left", "side": "left", "x": 200.0, "y": 1500.0, "length": 90.0, "strength": 2000.0}));
    machine["devices"] = json!(devices);
    let design = write_design(dir.path(), &serde_json::to_vec(&machine)?)?;
    let (code, _, stderr) = run(&design, &dir.path().join("runs/job/a2"), None)?;
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("accepts one left flipper"), "{stderr}");
    Ok(())
}

#[test]
fn an_incomplete_strip_and_duplicate_ids_are_refused() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut machine: Value = serde_json::from_slice(&strip_design(0))?;
    let devices = machine["devices"].as_array().cloned().context("devices")?;
    machine["devices"] = json!(
        devices
            .iter()
            .filter(|device| device["id"] != "kicker.drain")
            .cloned()
            .collect::<Vec<_>>()
    );
    let missing = write_design(dir.path(), &serde_json::to_vec(&machine)?)?;
    let (code, _, stderr) = run(&missing, &dir.path().join("runs/job/a1"), None)?;
    assert_eq!(code, 2);
    assert!(stderr.contains("drain kicker"), "{stderr}");

    let mut machine: Value = serde_json::from_slice(&strip_design(0))?;
    let mut devices = machine["devices"].as_array().cloned().context("devices")?;
    let duplicate = devices[0].clone();
    devices.push(duplicate);
    machine["devices"] = json!(devices);
    let doubled = write_design(dir.path(), &serde_json::to_vec(&machine)?)?;
    let (code, _, stderr) = run(&doubled, &dir.path().join("runs/job/a2"), None)?;
    assert_eq!(code, 2);
    assert!(stderr.contains("duplicate device id"), "{stderr}");
    Ok(())
}

#[test]
fn a_ball_release_below_the_plunger_is_refused() -> Result<()> {
    // The first real player session showed the consequence: a ball released
    // below the plunger settles against the bottom edge of the playfield and can
    // never be launched, so the strip refuses the layout instead of generating it.
    let dir = tempfile::tempdir()?;
    let mut machine: Value = serde_json::from_slice(&strip_design(0))?;
    let mut devices = machine["devices"].as_array().cloned().context("devices")?;
    for device in devices.iter_mut() {
        if device["id"] == "kicker.release" {
            device["y"] = json!(1950.0);
        }
    }
    machine["devices"] = json!(devices);
    let design = write_design(dir.path(), &serde_json::to_vec(&machine)?)?;
    let (code, _, stderr) = run(&design, &dir.path().join("runs/job/b1"), None)?;
    assert_eq!(code, 2);
    assert!(
        stderr.contains("ball release kicker 'kicker.release'"),
        "{stderr}"
    );
    assert!(stderr.contains("not above the plunger"), "{stderr}");

    // The same design with the release above the plunger compiles.
    let mut machine: Value = serde_json::from_slice(&strip_design(0))?;
    let mut devices = machine["devices"].as_array().cloned().context("devices")?;
    for device in devices.iter_mut() {
        if device["id"] == "kicker.release" {
            device["y"] = json!(1699.0);
        }
    }
    machine["devices"] = json!(devices);
    let design = write_design(dir.path(), &serde_json::to_vec(&machine)?)?;
    let root = dir.path().join("runs/job/b2");
    let (code, report, stderr) = run(&design, &root, None)?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["status"], "compiled");
    assert!(root.join("candidate.vpx").exists());
    Ok(())
}

#[test]
fn a_donor_script_with_a_duplicate_handler_is_rejected() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let resources = dir.path().join("resources");
    fs::create_dir_all(&resources)?;
    let variant = resources.join("VPW Basic.vpx");
    vpx::new_minimal_vpx(&variant)?;
    let mut table = vpx::read(&variant)?;
    table.info.table_name = Some("VPW Basic".into());
    // The donor already owns the ball release handler.
    table.set_script(
        "' nFozzy physics\r\n' Fleep sounds\r\nSub ReleaseBall()\r\nEnd Sub\r\n".into(),
    );
    vpx::write(&variant, &table)?;

    let mut machine: Value = serde_json::from_slice(&strip_design(0))?;
    machine["profile"] = json!("vpw-basic");
    let design = write_design(dir.path(), &serde_json::to_vec(&machine)?)?;
    let (code, _, stderr) = run(&design, &dir.path().join("runs/job/a1"), Some(&resources))?;
    assert_eq!(code, 2);
    assert!(stderr.contains("duplicate handlers"), "{stderr}");
    assert!(stderr.contains("ReleaseBall"), "{stderr}");

    // A donor that keeps its physics and sound modules merges cleanly.
    let mut table = vpx::read(&variant)?;
    table.set_script(
        "' nFozzy physics\r\n' Fleep sounds\r\nSub UpdatePhysics()\r\nEnd Sub\r\n".into(),
    );
    vpx::write(&variant, &table)?;
    let (code, report, stderr) = run(&design, &dir.path().join("runs/job/a2"), Some(&resources))?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["status"], "compiled");
    assert!(report["strip"]["donor_script_bytes"].as_u64().unwrap_or(0) > 0);
    let script = vpx::read(&dir.path().join("runs/job/a2/candidate.vpx"))?
        .gamedata
        .code
        .string
        .clone();
    assert!(script.contains("Sub UpdatePhysics()"));
    assert!(script.contains("Sub ReleaseBall()"));
    Ok(())
}

#[test]
fn a_donor_that_owns_the_lifecycle_is_hooked_not_overridden() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let resources = dir.path().join("resources");
    fs::create_dir_all(&resources)?;
    let variant = resources.join("VPW Basic.vpx");
    vpx::new_minimal_vpx(&variant)?;
    let mut table = vpx::read(&variant)?;
    table.info.table_name = Some("VPW Basic".into());
    // A donor with its own lifecycle, its own object handler and physics/sound.
    table.set_script(
        "Option Explicit\r\n' nFozzy physics\r\n' Fleep sounds\r\n\
         Dim BallsActive\r\n\
         Sub Table1_Init()\r\n    vpmInit Me\r\nEnd Sub\r\n\
         Sub Table1_KeyDown(ByVal KeyCode)\r\n    vpmUpdateKeyDown KeyCode\r\nEnd Sub\r\n\
         Sub Table1_KeyUp(ByVal KeyCode)\r\n    vpmUpdateKeyUp KeyCode\r\nEnd Sub\r\n\
         Sub DonorBumper_Hit()\r\nEnd Sub\r\n"
            .into(),
    );
    vpx::write(&variant, &table)?;
    let donor_bytes = fs::read(&variant)?;

    let mut machine: Value = serde_json::from_slice(&strip_design(0))?;
    machine["profile"] = json!("vpw-basic");
    let design = write_design(dir.path(), &serde_json::to_vec(&machine)?)?;
    let root = dir.path().join("runs/job/a1");
    let (code, report, stderr) = run(&design, &root, Some(&resources))?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["status"], "compiled");
    assert_eq!(report["strip"]["lifecycle"]["mode"], "donor_hooked");
    assert_eq!(report["strip"]["lifecycle"]["init"], "StripInit");
    assert_eq!(
        report["strip"]["lifecycle"]["hooked"],
        json!(["Table1_Init", "Table1_KeyDown", "Table1_KeyUp"])
    );
    assert_eq!(report["strip"]["audit"]["duplicate_handlers"], json!([]));
    assert_eq!(report["strip"]["audit"]["missing_handlers"], json!([]));
    assert_eq!(
        report["strip"]["audit"]["unknown_object_handlers"],
        json!([])
    );
    assert!(report["strip"]["donor_script_bytes"].as_u64().unwrap_or(0) > 0);

    let script = vpx::read(&root.join("candidate.vpx"))?
        .gamedata
        .code
        .string
        .clone();
    // The donor keeps its body and gains one forwarding call per lifecycle hook.
    assert!(script.contains("Sub Table1_Init()\r\n    StripInit\r\n    vpmInit Me\r\n"));
    assert!(script.contains("Sub Table1_KeyDown(ByVal KeyCode)\r\n    StripKeyDown KeyCode\r\n"));
    assert!(script.contains("Sub Table1_KeyUp(ByVal KeyCode)\r\n    StripKeyUp KeyCode\r\n"));
    assert!(script.contains("Sub StripInit()\r\n"));
    assert!(script.contains("Sub StripKeyDown(ByVal KeyCode)\r\n"));
    assert!(script.contains("Sub DonorBumper_Hit()\r\n"));
    // The strip owns its lifecycle names, so the donor's stay unique.
    assert_eq!(script.matches("Sub Table1_Init()").count(), 1, "{script}");
    assert_eq!(script.matches("Sub StripInit()").count(), 1, "{script}");
    assert_eq!(script.matches("Option Explicit").count(), 1, "{script}");
    // The staged donor copy and its source are byte identical to the original.
    assert_eq!(fs::read(root.join("donor/vpw-variant.vpx"))?, donor_bytes);
    assert_eq!(fs::read(&variant)?, donor_bytes);

    // A donor that does not own the lifecycle still gets a standalone init.
    let mut table = vpx::read(&variant)?;
    table.set_script(
        "' nFozzy physics\r\n' Fleep sounds\r\nSub DonorBumper_Hit()\r\nEnd Sub\r\n".into(),
    );
    vpx::write(&variant, &table)?;
    let (code, report, stderr) = run(&design, &dir.path().join("runs/job/a2"), Some(&resources))?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["strip"]["lifecycle"]["mode"], "donor_hooked");
    assert_eq!(report["strip"]["lifecycle"]["init"], "Table1_Init");
    assert_eq!(report["strip"]["lifecycle"]["hooked"], json!([]));
    Ok(())
}

#[test]
fn a_donor_script_declaring_a_strip_global_is_rejected() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let resources = dir.path().join("resources");
    fs::create_dir_all(&resources)?;
    let variant = resources.join("VPW Basic.vpx");
    vpx::new_minimal_vpx(&variant)?;
    let mut table = vpx::read(&variant)?;
    table.info.table_name = Some("VPW Basic".into());
    // The donor declares one of the strip globals itself.
    table.set_script(
        "' nFozzy physics\r\n' Fleep sounds\r\nDim StripScore\r\nSub UpdatePhysics()\r\nEnd Sub\r\n"
            .into(),
    );
    vpx::write(&variant, &table)?;
    let mut machine: Value = serde_json::from_slice(&strip_design(0))?;
    machine["profile"] = json!("vpw-basic");
    let design = write_design(dir.path(), &serde_json::to_vec(&machine)?)?;
    let (code, _, stderr) = run(&design, &dir.path().join("runs/job/a1"), Some(&resources))?;
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("duplicate declarations"), "{stderr}");
    assert!(stderr.contains("StripScore"), "{stderr}");

    // A donor with its own Option Explicit merges without a second declaration.
    let mut table = vpx::read(&variant)?;
    table.set_script(
        "Option Explicit\r\n' nFozzy physics\r\n' Fleep sounds\r\nSub UpdatePhysics()\r\nEnd Sub\r\n"
            .into(),
    );
    vpx::write(&variant, &table)?;
    let (code, report, stderr) = run(&design, &dir.path().join("runs/job/a2"), Some(&resources))?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["status"], "compiled");
    let script = vpx::read(&dir.path().join("runs/job/a2/candidate.vpx"))?
        .gamedata
        .code
        .string
        .clone();
    assert_eq!(script.matches("Option Explicit").count(), 1, "{script}");
    assert!(report["strip"]["donor_script_bytes"].as_u64().unwrap_or(0) > 0);
    Ok(())
}

#[test]
fn an_idempotent_strip_recompile_reports_the_strip_again() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let design = write_design(dir.path(), &strip_design(0))?;
    let root = dir.path().join("runs/job/attempt-1");
    let (code, first, stderr) = run(&design, &root, None)?;
    assert_eq!(code, 0, "{stderr}");
    let (code, again, stderr) = run(&design, &root, None)?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(again["status"], "already_compiled");
    assert_eq!(again["candidate"]["sha256"], first["candidate"]["sha256"]);
    assert_eq!(
        again["strip"]["audit"]["missing_handlers"],
        json!([]),
        "{again}"
    );
    assert_eq!(
        again["strip"]["script_sha256"],
        first["strip"]["script_sha256"]
    );
    assert_eq!(
        again["strip"]["collections"],
        json!(["Flippers", "Switches", "Mechanisms"])
    );
    assert_eq!(again["strip"]["devices"].as_array().map(Vec::len), Some(10));
    let indices: Vec<u64> = again["strip"]["devices"]
        .as_array()
        .expect("devices")
        .iter()
        .map(|device| device["native_index"].as_u64().unwrap_or(u64::MAX))
        .collect();
    assert_eq!(indices, (0..10).collect::<Vec<u64>>());
    assert_eq!(again["strip"]["donor_script_bytes"], 0);
    Ok(())
}

#[test]
fn four_hundred_items_compile_within_a_bounded_time() -> Result<()> {
    let dir = tempfile::tempdir()?;
    // 10 base devices plus 390 extra walls = 400 emitted items.
    let design = write_design(dir.path(), &strip_design(390))?;
    let root = dir.path().join("runs/job/attempt-1");
    let started = std::time::Instant::now();
    let (code, report, stderr) = run(&design, &root, None)?;
    let elapsed = started.elapsed();
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["candidate"]["reopened_game_items"], 400);
    assert_eq!(report["strip"]["audit"]["missing_handlers"], json!([]));
    println!(
        "strip_items=400 elapsed_ms={} candidate_bytes={}",
        elapsed.as_millis(),
        report["candidate"]["bytes"]
    );
    assert!(
        elapsed.as_secs() < 60,
        "compiling 400 items took {elapsed:?}"
    );
    Ok(())
}

#[test]
fn bumpers_spinners_ramps_and_subways_compile_into_native_items() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut machine: Value = serde_json::from_slice(&design_bytes("blank", 1080))?;
    machine["slope_degrees"] = json!(6.5);
    let mut devices = strip_devices(0);
    devices.extend([
        json!({"kind": "bumper", "id": "bumper.top", "x": 485.0, "y": 380.0, "radius": 42.0, "force": 16.0, "points": 100}),
        json!({"kind": "spinner", "id": "spinner.left", "x": 380.0, "y": 850.0, "length": 65.0, "height": 60.0, "rotation": 0.0, "points": 250}),
        json!({"kind": "ramp", "id": "ramp.left", "points": [[250.0, 1320.0], [220.0, 1000.0], [220.0, 600.0]], "width": 70.0, "height_bottom": 0.0, "height_top": 110.0}),
        json!({"kind": "ramp", "id": "ramp.wire", "points": [[680.0, 1320.0], [720.0, 1000.0], [720.0, 600.0]], "width": 70.0, "height_bottom": 20.0, "height_top": 110.0, "wire": true}),
        json!({"kind": "subway", "id": "subway.lower", "points": [[180.0, 1800.0], [380.0, 1800.0]], "width": 55.0, "height": 25.0, "exit_angle": 0.0, "exit_speed": 22.0, "points_awarded": 500}),
    ]);
    machine["devices"] = json!(devices);
    let design = write_design(dir.path(), &serde_json::to_vec_pretty(&machine)?)?;
    let root = dir.path().join("runs/job/attempt-1");
    let (code, report, stderr) = run(&design, &root, None)?;
    assert_eq!(code, 0, "{stderr}\n{report}");
    assert_eq!(report["status"], "compiled");
    // 10 base items + bumper + spinner + 2 ramps + subway ramp + subway exit.
    assert_eq!(report["candidate"]["reopened_game_items"], 16);
    let kinds: Vec<&str> = report["strip"]["devices"]
        .as_array()
        .expect("devices")
        .iter()
        .map(|device| device["kind"].as_str().unwrap_or_default())
        .collect();
    assert!(kinds.contains(&"bumper"));
    assert!(kinds.contains(&"spinner"));
    assert!(kinds.contains(&"ramp"));
    assert!(kinds.contains(&"subway"));
    let handlers: Vec<&str> = report["strip"]["audit"]["handlers"]
        .as_array()
        .expect("handlers")
        .iter()
        .map(|handler| handler.as_str().unwrap_or_default())
        .collect();
    assert!(handlers.contains(&"BumperTop_Hit"));
    assert!(handlers.contains(&"SpinnerLeft_Spin"));
    assert!(handlers.contains(&"SubwayLowerExit_Hit"));
    assert_eq!(report["strip"]["audit"]["missing_handlers"], json!([]));
    assert_eq!(
        report["strip"]["audit"]["unknown_object_handlers"],
        json!([])
    );

    let table = vpx::read(&root.join("candidate.vpx"))?;
    let item = |name: &str| {
        table
            .gameitems
            .iter()
            .find(|item| item.name() == name)
            .unwrap_or_else(|| panic!("missing native item {name}"))
    };
    match item("BumperTop") {
        vpx::gameitem::GameItemEnum::Bumper(bumper) => {
            assert_eq!(bumper.radius, 42.0);
            assert_eq!(bumper.force, 16.0);
            assert!((bumper.center.x - 485.0).abs() < 1e-6);
        }
        other => panic!("BumperTop is {other:?}"),
    }
    match item("SpinnerLeft") {
        vpx::gameitem::GameItemEnum::Spinner(spinner) => {
            assert_eq!(spinner.length, 65.0);
            assert_eq!(spinner.height, 60.0);
            assert_eq!(spinner.rotation, 0.0);
        }
        other => panic!("SpinnerLeft is {other:?}"),
    }
    match item("RampLeft") {
        vpx::gameitem::GameItemEnum::Ramp(ramp) => {
            assert_eq!(ramp.width_bottom, 70.0);
            assert_eq!(ramp.height_top, 110.0);
            assert!(matches!(
                ramp.ramp_type,
                vpx::gameitem::ramp::RampType::Flat
            ));
            assert_eq!(ramp.drag_points.len(), 3);
        }
        other => panic!("RampLeft is {other:?}"),
    }
    match item("RampWire") {
        vpx::gameitem::GameItemEnum::Ramp(ramp) => {
            assert!(matches!(
                ramp.ramp_type,
                vpx::gameitem::ramp::RampType::FourWire
            ));
            assert_eq!(ramp.wire_distance_x, 70.0);
            assert_eq!(ramp.wire_distance_y, 70.0);
        }
        other => panic!("RampWire is {other:?}"),
    }
    match item("SubwayLowerExit") {
        vpx::gameitem::GameItemEnum::Kicker(kicker) => {
            assert_eq!(kicker.surface, "SubwayLower");
            assert_eq!(kicker.orientation, 0.0);
            assert!((kicker.center.x - 380.0).abs() < 1e-6);
        }
        other => panic!("SubwayLowerExit is {other:?}"),
    }
    let script = &table.gamedata.code.string;
    assert!(script.contains("SubwayLowerExit.Kick 0, 22"));
    assert!(script.contains("StripScore = StripScore + 500"));
    assert!(script.contains("Sub BumperTop_Hit()"));
    assert!(script.contains("Sub SpinnerLeft_Spin()"));
    Ok(())
}

#[test]
fn new_device_validation_catches_bad_speeds_names_and_natural_ids() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut machine: Value = serde_json::from_slice(&design_bytes("blank", 1080))?;
    let mut devices = strip_devices(0);
    devices.push(json!({"kind": "bumper", "id": "bumper.top_left", "x": 485.0, "y": 380.0, "radius": 42.0, "force": 16.0, "points": 100}));
    devices.push(json!({"kind": "subway", "id": "subway.lower", "points": [[180.0, 1800.0], [380.0, 1800.0]], "width": 55.0, "height": 25.0, "exit_angle": 0.0, "exit_speed": 22.0, "points_awarded": 0}));
    // A natural id that matches the historical demo name must now compile.
    machine["devices"] = json!(devices);
    let design = write_design(dir.path(), &serde_json::to_vec_pretty(&machine)?)?;
    let (code, report, stderr) = run(&design, &dir.path().join("runs/job/attempt-1"), None)?;
    assert_eq!(code, 0, "{stderr}\n{report}");

    let cases: [(&str, fn(&mut Vec<Value>)); 2] = [
        ("overflowing exit speed", |devices: &mut Vec<Value>| {
            devices
                .iter_mut()
                .find(|device| device["kind"] == "subway")
                .expect("subway")["exit_speed"] = json!(1e39);
        }),
        ("exit name collision", |devices: &mut Vec<Value>| {
            devices.push(json!({"kind": "ramp", "id": "subway.lower_exit", "points": [[500.0, 1000.0], [500.0, 900.0]], "width": 55.0, "height_bottom": 0.0, "height_top": 20.0}));
        }),
    ];
    for (label, mutate) in cases {
        let mut broken: Value = serde_json::from_slice(&design_bytes("blank", 1080))?;
        let mut devices = strip_devices(0);
        devices.push(json!({"kind": "subway", "id": "subway.lower", "points": [[180.0, 1800.0], [380.0, 1800.0]], "width": 55.0, "height": 25.0, "exit_angle": 0.0, "exit_speed": 22.0}));
        mutate(&mut devices);
        broken["devices"] = json!(devices);
        let path = write_design(dir.path(), &serde_json::to_vec_pretty(&broken)?)?;
        let (code, _, stderr) = run(&path, &dir.path().join("runs/job/broken"), None)?;
        assert_eq!(code, 2, "{label}: {stderr}");
        assert!(
            stderr.contains("VPX_DESIGN_INVALID_INPUT"),
            "{label}: {stderr}"
        );
    }
    Ok(())
}

#[test]
fn slingshots_drop_targets_and_rollovers_compile_with_handlers() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut machine: Value = serde_json::from_slice(&design_bytes("blank", 1080))?;
    let mut devices = strip_devices(0);
    devices.extend([
        json!({"kind": "slingshot", "id": "slingshot.left", "points": [[160.0, 1480.0], [240.0, 1410.0], [260.0, 1550.0]], "height": 22.0, "points_awarded": 50}),
        json!({"kind": "drop_target", "id": "drop_target.bank", "x": 120.0, "y": 700.0, "width": 25.0, "height": 60.0, "points": 500}),
        json!({"kind": "rollover", "id": "rollover.lane", "x": 300.0, "y": 100.0, "radius": 25.0, "points": 250})
    ]);
    machine["devices"] = json!(devices);
    let design = write_design(dir.path(), &serde_json::to_vec_pretty(&machine)?)?;
    let root = dir.path().join("runs/job/attempt-1");
    let (code, report, stderr) = run(&design, &root, None)?;
    assert_eq!(code, 0, "{stderr}\n{report}");
    assert_eq!(report["status"], "compiled");
    assert_eq!(report["candidate"]["reopened_game_items"], 13);
    let script = &vpx::read(&root.join("candidate.vpx"))?.gamedata.code.string;
    assert!(script.contains("Sub SlingshotLeft_Slingshot()"));
    assert!(script.contains("Sub DropTargetBank_Hit()"));
    assert!(script.contains("Sub RolloverLane_Hit()"));
    let table = vpx::read(&root.join("candidate.vpx"))?;
    match table
        .gameitems
        .iter()
        .find(|item| item.name() == "RolloverLane")
        .expect("rollover item")
    {
        vpx::gameitem::GameItemEnum::Trigger(trigger) => {
            assert_eq!(trigger.drag_points.len(), 12);
            let min_x = trigger
                .drag_points
                .iter()
                .map(|point| point.x)
                .fold(f32::INFINITY, f32::min);
            let max_x = trigger
                .drag_points
                .iter()
                .map(|point| point.x)
                .fold(f32::NEG_INFINITY, f32::max);
            assert!((max_x - min_x - 50.0).abs() < 0.01);
        }
        other => panic!("RolloverLane is {other:?}"),
    }
    assert_eq!(report["strip"]["audit"]["missing_handlers"], json!([]));
    assert_eq!(
        report["strip"]["audit"]["unknown_object_handlers"],
        json!([])
    );
    Ok(())
}

#[test]
fn lights_and_troughs_compile_as_native_items() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut machine: Value = serde_json::from_slice(&design_bytes("blank", 1080))?;
    let mut devices: Vec<Value> = strip_devices(0)
        .into_iter()
        .filter(|device| device["id"] != "kicker.drain")
        .collect();
    devices.extend([
        json!({"kind": "light", "id": "light.bumper_insert", "x": 485.0, "y": 380.0, "radius": 60.0, "intensity": 1.5}),
        json!({"kind": "trough", "id": "trough.main", "x": 475.0, "y": 1900.0, "radius": 20.0})
    ]);
    machine["devices"] = json!(devices);
    let design = write_design(dir.path(), &serde_json::to_vec_pretty(&machine)?)?;
    let root = dir.path().join("runs/job/attempt-1");
    let (code, report, stderr) = run(&design, &root, None)?;
    assert_eq!(code, 0, "{stderr}\n{report}");
    assert_eq!(report["candidate"]["reopened_game_items"], 11);
    let table = vpx::read(&root.join("candidate.vpx"))?;
    match table
        .gameitems
        .iter()
        .find(|item| item.name() == "LightBumperInsert")
        .expect("light item")
    {
        vpx::gameitem::GameItemEnum::Light(light) => {
            assert_eq!(light.falloff_radius, 60.0);
            assert_eq!(light.intensity, 1.5);
            assert_eq!(light.state_u32, 1);
            assert_eq!(light.drag_points.len(), 12);
            assert!(
                report["strip"]["collections"]
                    .as_array()
                    .is_some_and(|c| c.iter().any(|x| x == "Lamps"))
            );
        }
        other => panic!("LightBumperInsert is {other:?}"),
    }
    match table
        .gameitems
        .iter()
        .find(|item| item.name() == "TroughMain")
        .expect("trough item")
    {
        vpx::gameitem::GameItemEnum::Kicker(kicker) => {
            assert_eq!(kicker.radius, 20.0);
            assert!(kicker.is_enabled);
            assert!(matches!(
                kicker.kicker_type,
                vpx::gameitem::kicker::KickerType::Hole
            ));
        }
        other => panic!("TroughMain is {other:?}"),
    }
    assert!(report["strip"]["audit"]["duplicate_handlers"] == json!([]));
    Ok(())
}

#[test]
fn target_bank_emits_individually_handled_drop_targets() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut machine: Value = serde_json::from_slice(&design_bytes("blank", 1080))?;
    let mut devices = strip_devices(0);
    devices.push(json!({
        "kind": "target_bank",
        "id": "target_bank.left",
        "x": 120.0,
        "y": 700.0,
        "width": 25.0,
        "height": 60.0,
        "count": 3,
        "spacing": 40.0,
        "points": 500
    }));
    machine["devices"] = json!(devices);
    let design = write_design(dir.path(), &serde_json::to_vec_pretty(&machine)?)?;
    let root = dir.path().join("runs/job/attempt-1");
    let (code, report, stderr) = run(&design, &root, None)?;
    assert_eq!(code, 0, "{stderr}\n{report}");
    // 10 base items + 3 targets.
    assert_eq!(report["candidate"]["reopened_game_items"], 13);
    let table = vpx::read(&root.join("candidate.vpx"))?;
    for name in ["TargetBankLeft1", "TargetBankLeft2", "TargetBankLeft3"] {
        let item = table
            .gameitems
            .iter()
            .find(|item| item.name() == name)
            .unwrap_or_else(|| panic!("missing {name}"));
        match item {
            vpx::gameitem::GameItemEnum::HitTarget(target) => {
                assert!(matches!(
                    target.target_type,
                    vpx::gameitem::hittarget::TargetType::DropTargetSimple
                ));
            }
            other => panic!("{name} is {other:?}"),
        }
    }
    let script = &table.gamedata.code.string;
    assert!(script.contains("Sub TargetBankLeft1_Hit()"));
    assert!(script.contains("Sub TargetBankLeft3_Hit()"));
    assert!(script.contains("StripScore = StripScore + 500"));
    assert_eq!(report["strip"]["audit"]["missing_handlers"], json!([]));
    assert_eq!(
        report["strip"]["audit"]["unknown_object_handlers"],
        json!([])
    );

    // Idempotent recompile reports the first emitted target with its real index.
    let (code, again, stderr) = run(&design, &root, None)?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(again["status"], "already_compiled");
    let bank = again["strip"]["devices"]
        .as_array()
        .expect("devices")
        .iter()
        .find(|device| device["id"] == "target_bank.left")
        .expect("target bank report");
    assert_eq!(bank["native_name"], "TargetBankLeft1");
    assert_eq!(bank["native_index"], 10);
    assert_eq!(bank["handlers"].as_array().map(Vec::len), Some(3));
    Ok(())
}

#[test]
fn target_bank_validation_rejects_bad_counts_points_spacing_and_name_collisions() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let cases = [
        (
            "huge count",
            json!({"kind": "target_bank", "id": "bank.huge", "x": 100.0, "y": 700.0, "width": 25.0, "height": 60.0, "count": 4000000000u32, "spacing": 40.0, "points": 100}),
        ),
        (
            "zero points",
            json!({"kind": "target_bank", "id": "bank.points", "x": 100.0, "y": 700.0, "width": 25.0, "height": 60.0, "count": 2, "spacing": 40.0, "points": 0}),
        ),
        (
            "narrow spacing",
            json!({"kind": "target_bank", "id": "bank.spacing", "x": 100.0, "y": 700.0, "width": 60.0, "height": 60.0, "count": 2, "spacing": 25.0, "points": 100}),
        ),
    ];
    for (label, bank) in cases {
        let mut machine: Value = serde_json::from_slice(&design_bytes("blank", 1080))?;
        let mut devices = strip_devices(0);
        devices.push(bank);
        machine["devices"] = json!(devices);
        let design = write_design(dir.path(), &serde_json::to_vec_pretty(&machine)?)?;
        let (code, _, stderr) = run(&design, &dir.path().join("runs/job/bad"), None)?;
        assert_eq!(code, 2, "{label}: {stderr}");
    }
    let mut machine: Value = serde_json::from_slice(&design_bytes("blank", 1080))?;
    let mut devices = strip_devices(0);
    devices.push(json!({"kind": "target_bank", "id": "target_bank.left", "x": 100.0, "y": 700.0, "width": 25.0, "height": 60.0, "count": 2, "spacing": 40.0, "points": 100}));
    devices.push(json!({"kind": "wall", "id": "target_bank_left1", "points": [[10.0, 10.0], [20.0, 10.0], [20.0, 20.0]], "height": 40.0}));
    machine["devices"] = json!(devices);
    let design = write_design(dir.path(), &serde_json::to_vec_pretty(&machine)?)?;
    let (code, _, stderr) = run(&design, &dir.path().join("runs/job/collision"), None)?;
    assert_eq!(code, 2);
    assert!(
        stderr.contains("collides with another native object name"),
        "{stderr}"
    );
    Ok(())
}

#[test]
fn lane_insert_and_slingshot_sensitivity_compile() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut machine: Value = serde_json::from_slice(&design_bytes("blank", 1080))?;
    let mut devices = strip_devices(0);
    devices.extend([
        json!({"kind": "slingshot", "id": "slingshot.left", "points": [[160.0, 1480.0], [240.0, 1410.0], [260.0, 1550.0]], "height": 22.0, "points_awarded": 50, "elasticity": 1.1, "friction": 0.2, "force": 110.0, "threshold": 3.5}),
        json!({"kind": "lane_insert", "id": "lane_insert.left", "x": 300.0, "y": 100.0, "radius": 12.0, "intensity": 1.2}),
    ]);
    machine["devices"] = json!(devices);
    let design = write_design(dir.path(), &serde_json::to_vec_pretty(&machine)?)?;
    let root = dir.path().join("runs/job/attempt-1");
    let (code, report, stderr) = run(&design, &root, None)?;
    assert_eq!(code, 0, "{stderr}\n{report}");
    assert_eq!(report["candidate"]["reopened_game_items"], 12);
    let table = vpx::read(&root.join("candidate.vpx"))?;
    match table
        .gameitems
        .iter()
        .find(|item| item.name() == "SlingshotLeft")
        .expect("slingshot item")
    {
        vpx::gameitem::GameItemEnum::Wall(wall) => {
            assert_eq!(wall.elasticity, 1.1);
            assert_eq!(wall.friction, 0.2);
            assert!(
                wall.drag_points
                    .iter()
                    .all(|p| p.is_slingshot == Some(true))
            );
        }
        other => panic!("SlingshotLeft is {other:?}"),
    }
    match table
        .gameitems
        .iter()
        .find(|item| item.name() == "LaneInsertLeft")
        .expect("lane insert item")
    {
        vpx::gameitem::GameItemEnum::Light(light) => {
            assert_eq!(light.falloff_radius, 12.0);
            assert_eq!(light.intensity, 1.2);
            assert_eq!(light.state_u32, 1);
            assert_eq!(light.drag_points.len(), 12);
        }
        other => panic!("LaneInsertLeft is {other:?}"),
    }
    assert!(
        report["strip"]["collections"]
            .as_array()
            .is_some_and(|c| c.iter().any(|x| x == "Lamps"))
    );

    // Omitted sensitivity fields fall back to the documented defaults.
    let mut defaults = machine.clone();
    defaults["devices"][10]
        .as_object_mut()
        .expect("slingshot")
        .remove("elasticity");
    defaults["devices"][10]
        .as_object_mut()
        .expect("slingshot")
        .remove("friction");
    let defaults_design = write_design(dir.path(), &serde_json::to_vec_pretty(&defaults)?)?;
    let (code, _, stderr) = run(
        &defaults_design,
        &dir.path().join("runs/job/defaults"),
        None,
    )?;
    assert_eq!(code, 0, "{stderr}");
    let default_table = vpx::read(&dir.path().join("runs/job/defaults/candidate.vpx"))?;
    match default_table
        .gameitems
        .iter()
        .find(|item| item.name() == "SlingshotLeft")
        .expect("slingshot item")
    {
        vpx::gameitem::GameItemEnum::Wall(wall) => {
            assert_eq!(wall.elasticity, 0.8);
            assert_eq!(wall.friction, 0.3);
        }
        other => panic!("SlingshotLeft is {other:?}"),
    }

    // Out-of-range sensitivity and lane insert fields are invalid input.
    let invalid_cases = [
        ("slingshot elasticity", 10, "elasticity", json!(5.0)),
        ("slingshot friction", 10, "friction", json!(2.0)),
        ("lane insert radius", 11, "radius", json!(0.0)),
        ("lane insert intensity", 11, "intensity", json!(25.0)),
    ];
    for (label, index, field, value) in invalid_cases {
        let mut bad = machine.clone();
        bad["devices"][index][field] = value;
        let bad_design = write_design(dir.path(), &serde_json::to_vec_pretty(&bad)?)?;
        let (code, _, stderr) = run(&bad_design, &dir.path().join("runs/job/bad"), None)?;
        assert_eq!(code, 2, "{label}: {stderr}");
        assert!(stderr.contains(label), "{label}: {stderr}");
    }
    // Slingshot force/threshold ranges are validated too.
    for (field, value) in [("force", json!(500.0)), ("threshold", json!(150.0))] {
        let mut bad = machine.clone();
        bad["devices"][10][field] = value;
        let bad_design = write_design(dir.path(), &serde_json::to_vec_pretty(&bad)?)?;
        let (code, _, stderr) = run(&bad_design, &dir.path().join("runs/job/bad"), None)?;
        assert_eq!(code, 2, "{field}: {stderr}");
        assert!(stderr.contains(field), "{field}: {stderr}");
    }
    Ok(())
}

#[test]
fn rubber_slingshot_emits_slingshot_wall_with_force_and_handler() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut machine: Value = serde_json::from_slice(&design_bytes("blank", 1080))?;
    let mut devices = strip_devices(0);
    devices.push(json!({
        "kind": "rubber",
        "id": "rubber.sling",
        "points": [[160.0, 1480.0], [240.0, 1410.0], [260.0, 1550.0]],
        "height": 22.0,
        "slingshot": true,
        "kick_force": 120.0,
        "threshold": 2.5,
        "points_awarded": 75
    }));
    machine["devices"] = json!(devices);
    let design = write_design(dir.path(), &serde_json::to_vec_pretty(&machine)?)?;
    let root = dir.path().join("runs/job/attempt-1");
    let (code, report, stderr) = run(&design, &root, None)?;
    assert_eq!(code, 0, "{stderr}\n{report}");
    let table = vpx::read(&root.join("candidate.vpx"))?;
    match table
        .gameitems
        .iter()
        .find(|item| item.name() == "RubberSling")
        .expect("rubber slingshot item")
    {
        vpx::gameitem::GameItemEnum::Wall(wall) => {
            assert_eq!(wall.slingshot_force, 120.0);
            assert_eq!(wall.slingshot_threshold, 2.5);
            assert!(
                wall.drag_points
                    .iter()
                    .all(|p| p.is_slingshot == Some(true))
            );
        }
        other => panic!("RubberSling is {other:?}"),
    }
    let script = &table.gamedata.code.string;
    assert!(script.contains("Sub RubberSling_Slingshot()"));
    assert!(script.contains("StripScore = StripScore + 75"));
    assert_eq!(report["strip"]["audit"]["missing_handlers"], json!([]));

    // Omitted force/threshold use documented defaults.
    let mut defaults = machine.clone();
    for field in ["kick_force", "threshold"] {
        defaults["devices"][10]
            .as_object_mut()
            .expect("rubber")
            .remove(field);
    }
    let defaults_design = write_design(dir.path(), &serde_json::to_vec_pretty(&defaults)?)?;
    let (code, _, stderr) = run(
        &defaults_design,
        &dir.path().join("runs/job/defaults"),
        None,
    )?;
    assert_eq!(code, 0, "{stderr}");
    let default_table = vpx::read(&dir.path().join("runs/job/defaults/candidate.vpx"))?;
    match default_table
        .gameitems
        .iter()
        .find(|item| item.name() == "RubberSling")
        .expect("rubber slingshot item")
    {
        vpx::gameitem::GameItemEnum::Wall(wall) => {
            assert_eq!(wall.slingshot_force, 80.0);
            assert_eq!(wall.slingshot_threshold, 0.0);
        }
        other => panic!("RubberSling is {other:?}"),
    }

    let invalid = [
        ("kick_force", json!(500.0)),
        ("threshold", json!(150.0)),
        ("points_awarded", json!(0)),
    ];
    for (field, value) in invalid {
        let mut bad = machine.clone();
        bad["devices"][10][field] = value;
        let bad_design = write_design(dir.path(), &serde_json::to_vec_pretty(&bad)?)?;
        let (code, _, stderr) = run(&bad_design, &dir.path().join("runs/job/bad"), None)?;
        assert_eq!(code, 2, "{field}: {stderr}");
        assert!(stderr.contains(field), "{field}: {stderr}");
    }

    // Passive rubbers reject slingshot-only fields instead of ignoring them.
    let mut passive = machine.clone();
    let mut devices = strip_devices(0);
    devices.push(json!({"kind": "rubber", "id": "rubber.passive", "points": [[100.0, 1000.0], [120.0, 1000.0], [120.0, 1100.0]], "height": 22.0, "kick_force": 120.0}));
    passive["devices"] = json!(devices);
    let passive_design = write_design(dir.path(), &serde_json::to_vec_pretty(&passive)?)?;
    let (code, _, stderr) = run(&passive_design, &dir.path().join("runs/job/passive"), None)?;
    assert_eq!(code, 2);
    assert!(stderr.contains("require slingshot: true"), "{stderr}");
    Ok(())
}

#[test]
fn flasher_compiles_into_native_item_and_collection() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut machine: Value = serde_json::from_slice(&design_bytes("blank", 1080))?;
    let mut devices = strip_devices(0);
    devices.push(json!({"kind": "flasher", "id": "flasher.left", "x": 200.0, "y": 300.0, "radius": 40.0, "height": 55.0}));
    machine["devices"] = json!(devices);
    let design = write_design(dir.path(), &serde_json::to_vec_pretty(&machine)?)?;
    let root = dir.path().join("runs/job/attempt-1");
    let (code, report, stderr) = run(&design, &root, None)?;
    assert_eq!(code, 0, "{stderr}\n{report}");
    assert_eq!(report["candidate"]["reopened_game_items"], 11);
    assert!(
        report["strip"]["collections"]
            .as_array()
            .is_some_and(|c| c.iter().any(|x| x == "Flashers"))
    );
    let table = vpx::read(&root.join("candidate.vpx"))?;
    match table
        .gameitems
        .iter()
        .find(|item| item.name() == "FlasherLeft")
        .expect("flasher item")
    {
        vpx::gameitem::GameItemEnum::Flasher(flasher) => {
            assert_eq!(flasher.height, 55.0);
            assert_eq!(flasher.drag_points.len(), 12);
            assert!(flasher.is_visible);
        }
        other => panic!("FlasherLeft is {other:?}"),
    }

    for (field, value) in [("radius", json!(0.0)), ("height", json!(2000.0))] {
        let mut bad = machine.clone();
        bad["devices"][10][field] = value;
        let bad_design = write_design(dir.path(), &serde_json::to_vec_pretty(&bad)?)?;
        let (code, _, stderr) = run(&bad_design, &dir.path().join("runs/job/bad"), None)?;
        assert_eq!(code, 2, "{field}: {stderr}");
    }
    Ok(())
}

#[test]
fn gi_group_emits_individual_lights_in_lamps_collection() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut machine: Value = serde_json::from_slice(&design_bytes("blank", 1080))?;
    let mut devices = strip_devices(0);
    devices.push(json!({"kind": "gi_group", "id": "gi.backbox", "x": 200.0, "y": 100.0, "count": 3, "spacing": 60.0, "radius": 20.0, "intensity": 1.3}));
    machine["devices"] = json!(devices);
    let design = write_design(dir.path(), &serde_json::to_vec_pretty(&machine)?)?;
    let root = dir.path().join("runs/job/attempt-1");
    let (code, report, stderr) = run(&design, &root, None)?;
    assert_eq!(code, 0, "{stderr}\n{report}");
    assert_eq!(report["candidate"]["reopened_game_items"], 13);
    let table = vpx::read(&root.join("candidate.vpx"))?;
    for index in 1..=3 {
        let name = format!("GiBackbox{index}");
        match table
            .gameitems
            .iter()
            .find(|item| item.name() == name)
            .unwrap_or_else(|| panic!("missing {name}"))
        {
            vpx::gameitem::GameItemEnum::Light(light) => {
                assert_eq!(light.falloff_radius, 20.0);
                assert_eq!(light.intensity, 1.3);
                assert_eq!(light.state_u32, 1);
                assert_eq!(light.drag_points.len(), 12);
            }
            other => panic!("{name} is {other:?}"),
        }
    }
    assert!(report["strip"]["audit"]["duplicate_handlers"] == json!([]));
    let table = vpx::read(&root.join("candidate.vpx"))?;
    let collection = |name: &str| -> Vec<String> {
        table
            .collections
            .iter()
            .find(|c| c.name == name)
            .map(|c| c.items.clone())
            .unwrap_or_default()
    };
    let lamps = collection("Lamps");
    for index in 1..=3 {
        assert!(
            lamps
                .iter()
                .any(|item| item.contains(&format!("GiBackbox{index}"))),
            "{lamps:?}"
        );
    }
    let mechanisms = collection("Mechanisms");
    assert!(
        !mechanisms.iter().any(|item| item.contains("GiBackbox")),
        "{mechanisms:?}"
    );

    // Idempotent recompile resolves the first emitted light and index.
    let (code, again, stderr) = run(&design, &root, None)?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(again["status"], "already_compiled");
    let group = again["strip"]["devices"]
        .as_array()
        .expect("devices")
        .iter()
        .find(|device| device["id"] == "gi.backbox")
        .expect("gi group report");
    assert_eq!(group["native_name"], "GiBackbox1");
    assert_eq!(group["native_index"], 10);

    let invalid = [
        ("count", json!(0), "gi group count"),
        ("spacing", json!(0.5), "gi group spacing"),
        ("radius", json!(0.5), "gi group radius"),
        ("intensity", json!(21.0), "gi group intensity"),
    ];
    for (field, value, message) in invalid {
        let mut bad = machine.clone();
        bad["devices"][10][field] = value;
        let bad_design = write_design(dir.path(), &serde_json::to_vec_pretty(&bad)?)?;
        let (code, _, stderr) = run(&bad_design, &dir.path().join("runs/job/bad"), None)?;
        assert_eq!(code, 2, "{field}: {stderr}");
        assert!(stderr.contains(message), "{field}: {stderr}");
    }

    let mut collision = machine.clone();
    let mut devices = strip_devices(0);
    devices.push(json!({"kind": "gi_group", "id": "gi.backbox", "x": 200.0, "y": 100.0, "count": 2, "spacing": 60.0, "radius": 20.0, "intensity": 1.0}));
    devices.push(json!({"kind": "light", "id": "gi.backbox2", "x": 400.0, "y": 100.0, "radius": 10.0, "intensity": 1.0}));
    collision["devices"] = json!(devices);
    let collision_design = write_design(dir.path(), &serde_json::to_vec_pretty(&collision)?)?;
    let (code, _, stderr) = run(
        &collision_design,
        &dir.path().join("runs/job/collision"),
        None,
    )?;
    assert_eq!(code, 2);
    assert!(
        stderr.contains("collides with another native object name"),
        "{stderr}"
    );
    Ok(())
}

#[test]
fn design_compile_appends_rules_module_and_audits_conflicts() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let design = write_design(dir.path(), &strip_design(0))?;
    let rules = dir.path().join("rules.json");
    let mut rules_value: Value =
        serde_json::from_slice(include_bytes!("../examples/design/rules.json"))?;
    // Keep only events that this fixture emits, plus one matching target handler.
    rules_value["events"] = json!([
        {"event": "TriggerShooterLane_Hit", "rules": [{"id": "lane_award", "award": 10}]},
        {"event": "TargetScore_Hit", "rules": [{"id": "target_award", "award": 100}]}
    ]);
    fs::write(&rules, serde_json::to_vec_pretty(&rules_value)?)?;
    let root = dir.path().join("runs/job/attempt-1");
    let output = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"))
        .args([
            "--design-compile",
            "--design",
            design.to_str().unwrap(),
            "--run-root",
            root.to_str().unwrap(),
            "--rules",
            rules.to_str().unwrap(),
        ])
        .output()?;
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(report["status"], "compiled");
    let table = vpx::read(&root.join("candidate.vpx"))?;
    let script = &table.gamedata.code.string;
    assert!(script.contains("Sub RulesInit()"));
    assert!(script.contains("Sub RulesOnEvent(ByVal eventName)"));
    assert!(script.contains("StripInit") || script.contains("Table1_Init"));
    assert_eq!(
        script
            .lines()
            .filter(|line| line.trim().eq_ignore_ascii_case("Option Explicit"))
            .count(),
        1,
        "Option Explicit must appear once at the top"
    );
    let init_start = script.find("Sub Table1_Init()").expect("init handler");
    let init_end = script[init_start..].find("End Sub").expect("init end") + init_start;
    assert!(
        script[init_start..init_end].contains("RulesInit"),
        "RulesInit must be called from the table init handler"
    );
    let score_start = script.find("Sub TargetScore_Hit()").expect("score handler");
    let score_end = script[score_start..].find("End Sub").expect("score end") + score_start;
    assert!(
        script[score_start..score_end].contains("RulesOnEvent \"TargetScore_Hit\""),
        "rules event must be dispatched from the object handler"
    );
    let release_start = script.find("Sub ReleaseBall()").expect("release handler");
    let release_end = script[release_start..]
        .find("End Sub")
        .expect("release end")
        + release_start;
    let release_body = &script[release_start..release_end];
    let active_start = release_body
        .find("StripBallActive = True")
        .expect("active guard target");
    let new_ball_pos = release_body.find("RulesNewBall").expect("RulesNewBall");
    let served_pos = release_body
        .find("RulesBallServed")
        .expect("RulesBallServed");
    assert!(active_start < new_ball_pos, "{release_body}");
    assert!(new_ball_pos < served_pos, "{release_body}");
    let drain_start = script.find("Sub KickerDrain_Hit()").expect("drain handler");
    let drain_end = script[drain_start..].find("End Sub").expect("drain end") + drain_start;
    let drain_body = &script[drain_start..drain_end];
    let inactive_pos = drain_body
        .find("StripBallActive = False")
        .expect("drain guard target");
    let drained_pos = drain_body
        .find("RulesBallDrained")
        .expect("RulesBallDrained");
    assert!(inactive_pos < drained_pos, "{drain_body}");
    let timer_script = script
        .find("Sub RulesTimer_Timer()")
        .expect("rules timer handler");
    let timer_end = script[timer_script..].find("End Sub").expect("timer end") + timer_script;
    assert!(script[timer_script..timer_end].contains("RulesTick 100"));
    let timer_item = table
        .gameitems
        .iter()
        .find(|item| item.name() == "RulesTimer")
        .expect("RulesTimer item");
    match timer_item {
        vpx::gameitem::GameItemEnum::Timer(timer) => {
            assert_eq!(timer.timer.interval, 100);
            assert!(timer.timer.is_enabled);
        }
        other => panic!("RulesTimer is {other:?}"),
    }
    let manifest: Value = serde_json::from_slice(&fs::read(root.join("ownership.json"))?)?;
    assert_eq!(manifest["producer"], "vpx-mcp design-compile 2");
    assert!(
        manifest["rules_sha256"]
            .as_str()
            .is_some_and(|s| s.len() == 64)
    );

    // Re-running the same rules is idempotent.
    let output = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"))
        .args([
            "--design-compile",
            "--design",
            design.to_str().unwrap(),
            "--run-root",
            root.to_str().unwrap(),
            "--rules",
            rules.to_str().unwrap(),
        ])
        .output()?;
    assert_eq!(output.status.code(), Some(0));
    let again: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(again["status"], "already_compiled");

    // A device named RulesTimer collides with the generated timer object.
    let mut collision = serde_json::from_slice::<Value>(&strip_design(0))?;
    let mut devices = strip_devices(0);
    devices.push(json!({"kind": "wall", "id": "rules_timer", "points": [[10.0, 10.0], [20.0, 10.0], [20.0, 20.0]], "height": 40.0}));
    collision["devices"] = json!(devices);
    let collision_design = write_design(dir.path(), &serde_json::to_vec_pretty(&collision)?)?;
    let output = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"))
        .args([
            "--design-compile",
            "--design",
            collision_design.to_str().unwrap(),
            "--run-root",
            dir.path()
                .join("runs/job/timer-collision")
                .to_str()
                .unwrap(),
            "--rules",
            rules.to_str().unwrap(),
        ])
        .output()?;
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("RulesTimer"));

    // Re-running with changed rules requires a fresh attempt directory.
    let rules2 = dir.path().join("rules2.json");
    let mut changed: Value =
        serde_json::from_slice(include_bytes!("../examples/design/rules.json"))?;
    changed["skill_shot_award"] = json!(2000);
    fs::write(&rules2, serde_json::to_vec_pretty(&changed)?)?;
    let output = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"))
        .args([
            "--design-compile",
            "--design",
            design.to_str().unwrap(),
            "--run-root",
            root.to_str().unwrap(),
            "--rules",
            rules2.to_str().unwrap(),
        ])
        .output()?;
    assert_eq!(output.status.code(), Some(3));
    let changed_report: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(
        changed_report["issues"][0]["code"],
        "design_changed_needs_fresh_run"
    );

    // Rules ball count must match the machine ball count.
    let mismatch = dir.path().join("rules-mismatch.json");
    let mut bad: Value = serde_json::from_slice(include_bytes!("../examples/design/rules.json"))?;
    bad["balls"] = json!(5);
    fs::write(&mismatch, serde_json::to_vec_pretty(&bad)?)?;
    let output = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"))
        .args([
            "--design-compile",
            "--design",
            design.to_str().unwrap(),
            "--run-root",
            dir.path().join("runs/job/mismatch").to_str().unwrap(),
            "--rules",
            mismatch.to_str().unwrap(),
        ])
        .output()?;
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("rules balls"));

    // Missing rules file is invalid input.
    let output = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"))
        .args([
            "--design-compile",
            "--design",
            design.to_str().unwrap(),
            "--run-root",
            dir.path().join("runs/job/missing").to_str().unwrap(),
            "--rules",
            dir.path().join("no-rules.json").to_str().unwrap(),
        ])
        .output()?;
    assert_eq!(output.status.code(), Some(2));
    Ok(())
}

#[test]
fn state_groups_create_named_lamp_collections() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut machine: Value = serde_json::from_slice(&design_bytes("blank", 1080))?;
    let mut devices = strip_devices(0);
    devices.extend([
        json!({"kind": "light", "id": "light.left", "x": 200.0, "y": 300.0, "radius": 20.0, "intensity": 1.0, "state_group": "gi_left"}),
        json!({"kind": "gi_group", "id": "gi.right", "x": 400.0, "y": 300.0, "count": 2, "spacing": 50.0, "radius": 20.0, "intensity": 1.0, "state_group": "gi_left"}),
    ]);
    machine["devices"] = json!(devices);
    let design = write_design(dir.path(), &serde_json::to_vec_pretty(&machine)?)?;
    let root = dir.path().join("runs/job/attempt-1");
    let (code, report, stderr) = run(&design, &root, None)?;
    assert_eq!(code, 0, "{stderr}\n{report}");
    let table = vpx::read(&root.join("candidate.vpx"))?;
    let collection = table
        .collections
        .iter()
        .find(|c| c.name == "State_gi_left")
        .expect("state group collection");
    assert!(
        collection
            .items
            .iter()
            .any(|item| item.contains("LightLeft"))
    );
    assert!(
        collection
            .items
            .iter()
            .any(|item| item.contains("GiRight1"))
    );
    assert!(
        collection
            .items
            .iter()
            .any(|item| item.contains("GiRight2"))
    );
    assert!(
        report["strip"]["collections"]
            .as_array()
            .is_some_and(|c| c.iter().any(|x| x == "State_gi_left"))
    );

    // All four light-bearing devices join the same state group.
    let mut all_devices = strip_devices(0);
    all_devices.extend([
        json!({"kind": "lane_insert", "id": "lane_insert.grp", "x": 200.0, "y": 400.0, "radius": 12.0, "intensity": 1.0, "state_group": "grp"}),
        json!({"kind": "flasher", "id": "flasher.grp", "x": 250.0, "y": 400.0, "radius": 30.0, "height": 40.0, "state_group": "grp"}),
        json!({"kind": "light", "id": "light.grp", "x": 300.0, "y": 400.0, "radius": 20.0, "intensity": 1.0, "state_group": "grp"}),
        json!({"kind": "gi_group", "id": "gi.grp", "x": 350.0, "y": 400.0, "count": 2, "spacing": 40.0, "radius": 15.0, "intensity": 1.0, "state_group": "grp"}),
    ]);
    let mut all_machine: Value = serde_json::from_slice(&design_bytes("blank", 1080))?;
    all_machine["devices"] = json!(all_devices);
    let all_design = write_design(dir.path(), &serde_json::to_vec_pretty(&all_machine)?)?;
    let all_root = dir.path().join("runs/job/all");
    let (code, _, stderr) = run(&all_design, &all_root, None)?;
    assert_eq!(code, 0, "{stderr}");
    let all_table = vpx::read(&all_root.join("candidate.vpx"))?;
    let grp = all_table
        .collections
        .iter()
        .find(|c| c.name == "State_grp")
        .expect("State_grp collection");
    for expected in [
        "LaneInsertGrp",
        "FlasherGrp",
        "LightGrp",
        "GiGrp1",
        "GiGrp2",
    ] {
        assert!(
            grp.items.iter().any(|item| item.contains(expected)),
            "{expected}"
        );
    }

    let index = machine["devices"]
        .as_array()
        .expect("devices")
        .iter()
        .position(|device| device["id"] == "light.left")
        .expect("light.left");
    for (label, group, expect_error) in [
        ("slash", "bad/group", true),
        ("hyphen", "bad-group", true),
        ("long", &"a".repeat(26), true),
    ] {
        let mut bad = machine.clone();
        bad["devices"][index]["state_group"] = json!(group);
        let bad_design = write_design(dir.path(), &serde_json::to_vec_pretty(&bad)?)?;
        let (code, _, stderr) = run(&bad_design, &dir.path().join("runs/job/bad"), None)?;
        assert_eq!(code, 2, "{label}: {stderr}");
        assert!(stderr.contains("state_group"), "{label}: {stderr}");
        assert!(expect_error);
    }
    let mut dup = machine.clone();
    dup["devices"][index]["state_group"] = json!("GI");
    let gi_index = dup["devices"]
        .as_array()
        .expect("devices")
        .iter()
        .position(|device| device["id"] == "gi.right")
        .expect("gi.right");
    dup["devices"][gi_index]["state_group"] = json!("gi");
    let dup_design = write_design(dir.path(), &serde_json::to_vec_pretty(&dup)?)?;
    let (code, _, stderr) = run(&dup_design, &dir.path().join("runs/job/dup"), None)?;
    assert_eq!(code, 2);
    assert!(stderr.contains("conflicts case-insensitively"), "{stderr}");
    Ok(())
}

#[test]
fn rules_only_blank_design_gets_synthetic_init_handler() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let design = write_design(dir.path(), &design_bytes("blank", 1080))?;
    let root = dir.path().join("runs/job/rules-only");
    let output = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"))
        .args([
            "--design-compile",
            "--design",
            design.to_str().unwrap(),
            "--run-root",
            root.to_str().unwrap(),
            "--rules",
            dir.path().join("missing.json").to_str().unwrap(),
        ])
        .output()?;
    // Missing rules is invalid; then use the real example rules file.
    assert_eq!(output.status.code(), Some(2));
    let rules = dir.path().join("rules.json");
    let empty_rules = json!({"schema_version": 1, "balls": 3, "events": []});
    fs::write(&rules, serde_json::to_vec_pretty(&empty_rules)?)?;
    let output = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"))
        .args([
            "--design-compile",
            "--design",
            design.to_str().unwrap(),
            "--run-root",
            root.to_str().unwrap(),
            "--rules",
            rules.to_str().unwrap(),
        ])
        .output()?;
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let table = vpx::read(&root.join("candidate.vpx"))?;
    let script = &table.gamedata.code.string;
    let init = script.find("Sub Table1_Init()").expect("synthetic init");
    let end = script[init..].find("End Sub").expect("end") + init;
    assert!(script[init..end].contains("RulesInit"));

    // Unmatched events are reported as blocked rather than silently dropped.
    let mut unmatched: Value =
        serde_json::from_slice(include_bytes!("../examples/design/rules.json"))?;
    unmatched["events"] =
        json!([{"event": "NoSuchObject_Hit", "rules": [{"id": "ghost", "award": 10}]}]);
    let unmatched_path = dir.path().join("unmatched.json");
    fs::write(&unmatched_path, serde_json::to_vec_pretty(&unmatched)?)?;
    let output = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"))
        .args([
            "--design-compile",
            "--design",
            design.to_str().unwrap(),
            "--run-root",
            dir.path().join("runs/job/unmatched").to_str().unwrap(),
            "--rules",
            unmatched_path.to_str().unwrap(),
        ])
        .output()?;
    assert_eq!(output.status.code(), Some(3));
    let report: Value = serde_json::from_slice(&output.stdout)?;
    assert!(report["issues"].as_array().is_some_and(|issues| {
        issues
            .iter()
            .any(|issue| issue["code"] == "unwired_rules_event")
    }));
    Ok(())
}

#[test]
fn light_flasher_and_gi_color_defaults_are_applied() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut machine: Value = serde_json::from_slice(&design_bytes("blank", 1080))?;
    let mut devices = strip_devices(0);
    devices.extend([
        json!({"kind": "light", "id": "light.red", "x": 200.0, "y": 300.0, "radius": 20.0, "intensity": 1.0, "color": [255, 0, 0]}),
        json!({"kind": "flasher", "id": "flasher.blue", "x": 250.0, "y": 300.0, "radius": 30.0, "height": 40.0, "color": [0, 0, 255]}),
        json!({"kind": "gi_group", "id": "gi.tri", "x": 300.0, "y": 300.0, "count": 2, "spacing": 40.0, "radius": 15.0, "intensity": 1.0, "color": [1, 2, 3]}),
        json!({"kind": "lane_insert", "id": "lane_insert.color", "x": 350.0, "y": 300.0, "radius": 12.0, "intensity": 1.0, "color": [10, 20, 30]}),
        json!({"kind": "light", "id": "light.default", "x": 400.0, "y": 300.0, "radius": 20.0, "intensity": 1.0}),
        json!({"kind": "lane_insert", "id": "lane_insert.default", "x": 450.0, "y": 300.0, "radius": 12.0, "intensity": 1.0}),
        json!({"kind": "flasher", "id": "flasher.default", "x": 500.0, "y": 300.0, "radius": 30.0, "height": 40.0}),
        json!({"kind": "gi_group", "id": "gi.default", "x": 550.0, "y": 300.0, "count": 1, "spacing": 40.0, "radius": 15.0, "intensity": 1.0}),
    ]);
    machine["devices"] = json!(devices);
    let design = write_design(dir.path(), &serde_json::to_vec_pretty(&machine)?)?;
    let root = dir.path().join("runs/job/attempt-1");
    let (code, _, stderr) = run(&design, &root, None)?;
    assert_eq!(code, 0, "{stderr}");
    let table = vpx::read(&root.join("candidate.vpx"))?;
    match table
        .gameitems
        .iter()
        .find(|item| item.name() == "LightRed")
        .expect("light")
    {
        vpx::gameitem::GameItemEnum::Light(light) => {
            assert_eq!((light.color.r, light.color.g, light.color.b), (255, 0, 0));
            assert_eq!(
                (light.color2.r, light.color2.g, light.color2.b),
                (255, 0, 0)
            );
        }
        other => panic!("LightRed is {other:?}"),
    }
    match table
        .gameitems
        .iter()
        .find(|item| item.name() == "FlasherBlue")
        .expect("flasher")
    {
        vpx::gameitem::GameItemEnum::Flasher(flasher) => {
            assert_eq!(
                (flasher.color.r, flasher.color.g, flasher.color.b),
                (0, 0, 255)
            );
        }
        other => panic!("FlasherBlue is {other:?}"),
    }
    match table
        .gameitems
        .iter()
        .find(|item| item.name() == "GiTri1")
        .expect("gi")
    {
        vpx::gameitem::GameItemEnum::Light(light) => {
            assert_eq!((light.color.r, light.color.g, light.color.b), (1, 2, 3));
            assert_eq!((light.color2.r, light.color2.g, light.color2.b), (1, 2, 3));
        }
        other => panic!("GiTri1 is {other:?}"),
    }
    match table
        .gameitems
        .iter()
        .find(|item| item.name() == "LaneInsertColor")
        .expect("lane insert color")
    {
        vpx::gameitem::GameItemEnum::Light(light) => {
            assert_eq!((light.color.r, light.color.g, light.color.b), (10, 20, 30));
        }
        other => panic!("LaneInsertColor is {other:?}"),
    }
    for (name, expected) in [
        ("LightDefault", (255, 169, 87)),
        ("LaneInsertDefault", (255, 169, 87)),
        ("FlasherDefault", (255, 255, 255)),
        ("GiDefault1", (255, 169, 87)),
    ] {
        match table
            .gameitems
            .iter()
            .find(|item| item.name() == name)
            .unwrap_or_else(|| panic!("missing {name}"))
        {
            vpx::gameitem::GameItemEnum::Light(light) => {
                assert_eq!(
                    (light.color.r, light.color.g, light.color.b),
                    expected,
                    "{name}"
                );
            }
            vpx::gameitem::GameItemEnum::Flasher(flasher) => {
                assert_eq!(
                    (flasher.color.r, flasher.color.g, flasher.color.b),
                    expected,
                    "{name}"
                );
            }
            other => panic!("{name} is {other:?}"),
        }
    }
    Ok(())
}

#[test]
fn trough_acts_as_drain_collector_in_ball_lifecycle() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut machine: Value = serde_json::from_slice(&design_bytes("blank", 1080))?;
    let mut devices: Vec<Value> = strip_devices(0)
        .into_iter()
        .filter(|device| device["id"] != "kicker.drain")
        .collect();
    devices.push(
        json!({"kind": "trough", "id": "trough.main", "x": 475.0, "y": 1900.0, "radius": 25.0}),
    );
    machine["devices"] = json!(devices);
    let design = write_design(dir.path(), &serde_json::to_vec_pretty(&machine)?)?;
    let root = dir.path().join("runs/job/attempt-1");
    let (code, report, stderr) = run(&design, &root, None)?;
    assert_eq!(code, 0, "{stderr}\n{report}");
    let table = vpx::read(&root.join("candidate.vpx"))?;
    match table
        .gameitems
        .iter()
        .find(|item| item.name() == "TroughMain")
        .expect("trough item")
    {
        vpx::gameitem::GameItemEnum::Kicker(kicker) => {
            assert!(kicker.is_enabled);
            assert!(matches!(
                kicker.kicker_type,
                vpx::gameitem::kicker::KickerType::Hole
            ));
        }
        other => panic!("TroughMain is {other:?}"),
    }
    let script = &table.gamedata.code.string;
    let drain_start = script
        .find("Sub TroughMain_Hit()")
        .expect("trough drain handler");
    let drain_end = script[drain_start..].find("End Sub").expect("end") + drain_start;
    let body = &script[drain_start..drain_end];
    assert!(body.contains("TroughMain.DestroyBall"), "{body}");
    assert!(body.contains("ReleaseBall"), "{body}");
    assert!(
        report["strip"]["collections"]
            .as_array()
            .is_some_and(|c| c.iter().any(|x| x == "Switches"))
    );

    // Layout shot graph accepts trough as the drain stage.
    let layout = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"))
        .args(["--layout-check", "--design", design.to_str().unwrap()])
        .output()?;
    let layout_report: Value = serde_json::from_slice(&layout.stdout)?;
    assert_eq!(
        layout_report["shot_graph"]["complete"], true,
        "{layout_report}"
    );
    assert!(
        !layout_report["issues"]
            .as_array()
            .expect("issues")
            .iter()
            .any(|issue| issue["code"] == "disconnected_shot_path")
    );
    Ok(())
}

#[test]
fn trough_and_drain_kicker_both_collect_balls_and_notify_rules() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut machine: Value = serde_json::from_slice(&design_bytes("blank", 1080))?;
    let mut devices = strip_devices(0);
    devices.push(
        json!({"kind": "trough", "id": "trough.main", "x": 600.0, "y": 1900.0, "radius": 20.0}),
    );
    machine["devices"] = json!(devices);
    let design = write_design(dir.path(), &serde_json::to_vec_pretty(&machine)?)?;
    let rules = dir.path().join("rules.json");
    let mut rules_value: Value =
        serde_json::from_slice(include_bytes!("../examples/design/rules.json"))?;
    rules_value["events"] = json!([
        {"event": "TargetScore_Hit", "rules": [{"id": "target_award", "award": 100}]}
    ]);
    fs::write(&rules, serde_json::to_vec_pretty(&rules_value)?)?;
    let root = dir.path().join("runs/job/attempt-1");
    let output = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"))
        .args([
            "--design-compile",
            "--design",
            design.to_str().unwrap(),
            "--run-root",
            root.to_str().unwrap(),
            "--rules",
            rules.to_str().unwrap(),
        ])
        .output()?;
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let table = vpx::read(&root.join("candidate.vpx"))?;
    let script = &table.gamedata.code.string;
    for handler in ["KickerDrain_Hit", "TroughMain_Hit"] {
        let start = script
            .find(&format!("Sub {handler}()"))
            .unwrap_or_else(|| panic!("missing {handler}"));
        let end = script[start..].find("End Sub").expect("end") + start;
        let body = &script[start..end];
        assert!(body.contains("DestroyBall"), "{body}");
        assert!(body.contains("RulesBallDrained"), "{body}");
    }
    Ok(())
}
