//! C4 coverage for the emulator-system conversion workflow
//! (`docs/VPMU_CONVERSION_WORKFLOW.md`, §3 C4 and §6.1–6.2): the
//! `--device-map plan|audit` CLI, the affine fit and the inventory contract.
//!
//! Every fixture is generated; no proprietary asset, ROM or script is used.
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_vpx-mcp")
}

const SCRIPT: &str = "Option Explicit\r\nConst cGameName = \"acdr_087h\"\r\n\
Sub Init()\r\n  Set Controller = CreateObject(\"VPMU.Controller\")\r\n\
  Controller.Switch(9) = True\r\n  Controller.Switch(30) = True\r\n\
  SolCallback(3) = \"SolLFlipper\"\r\n  Lampz.MassAssign(1) = \"l41\"\r\nEnd Sub\r\n\
Sub SolLFlipper(Enabled)\r\nEnd Sub\r\n";

/// A generated table with the conversion fixture: two triggers, one flipper
/// and one light, positioned so the screen coordinates map exactly.
fn table() -> anyhow::Result<PathBuf> {
    let dir = tempfile::tempdir()?;
    let path = dir.keep().join("DeviceMap.vpx");
    vpin::vpx::new_minimal_vpx(&path)?;
    let mut vpx = vpin::vpx::read(&path)?;
    vpx.set_script(SCRIPT.to_string());
    for (name, x, y) in [("Sw9", 271.0, 1330.0), ("Sw30", 260.0, 1400.0)] {
        let mut trigger = vpin::vpx::gameitem::trigger::Trigger::default();
        trigger.name = name.to_string();
        trigger.center.x = x;
        trigger.center.y = y;
        vpx.add_game_item(vpin::vpx::gameitem::GameItemEnum::Trigger(trigger));
    }
    let mut flipper = vpin::vpx::gameitem::flipper::Flipper::default();
    flipper.name = "LeftFlipper".to_string();
    flipper.center.x = 300.0;
    flipper.center.y = 1480.0;
    vpx.add_game_item(vpin::vpx::gameitem::GameItemEnum::Flipper(flipper));
    let mut light = vpin::vpx::gameitem::light::Light::default();
    light.name = "l41".to_string();
    light.center.x = 100.0;
    light.center.y = 200.0;
    vpx.add_game_item(vpin::vpx::gameitem::GameItemEnum::Light(light));
    vpin::vpx::write(&path, &vpx)?;
    Ok(path)
}

/// A device inventory that follows §6.1, including the fields vpx-mcp only
/// carries (`source`, `screens`, `node`, `index`, `wired`, `gi`, `sounds`).
fn inventory(next_to: &Path) -> anyhow::Result<PathBuf> {
    let path = next_to.with_extension("inventory.json");
    std::fs::write(
        &path,
        serde_json::to_vec_pretty(&serde_json::json!({
            "schema_version": 1,
            "system": "spike3",
            "rom": "acdr_087h",
            "source": { "project": "kiki", "generator": "build_inventory.py",
                        "profile": "AC_DC_REMASTERED/0.87.0", "generated": "2026-12-20T00:00:00Z" },
            "screens": [ { "id": "device-test", "width": 1024, "height": 1024,
                           "note": "normalised 0..1, origin top-left" } ],
            "complete": true,
            "switches": [
                { "number": 9, "manual": "8-SW-25", "name": "Left Flipper Button",
                  "node": 8, "index": 23, "role": "flipper_lower_left", "wired": true,
                  "position": { "screen": "device-test", "x": 0.271, "y": 0.665 } },
                { "number": 30, "manual": "8-SW-31", "name": "Right Slingshot",
                  "position": { "screen": "device-test", "x": 0.26, "y": 0.70 } }
            ],
            "drivers": [
                { "number": 3, "manual": "8-DR-5", "name": "Left Flipper", "role": "coil",
                  "position": { "screen": "device-test", "x": 0.30, "y": 0.74 } }
            ],
            "lamps": [
                { "number": 1, "manual": "1-LP-0", "name": "Coin Enable", "kind": "digital",
                  "position": null }
            ],
            "gi": [], "sounds": []
        }))?,
    )?;
    Ok(path)
}

fn run(args: &[&str]) -> Output {
    Command::new(binary())
        .args(args)
        .env_remove("VPX_ASSETS_ROOT")
        .output()
        .expect("run vpx-mcp")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn json(output: &Output) -> serde_json::Value {
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|error| panic!("stdout is not JSON: {error}\n{}", text(&output.stdout)))
}

fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The plan's rows as a device map (§6.2). A reviewer accepts a plan by keeping
/// the rows; `unresolved`/`ambiguous` are not carried into the map.
fn map_from_plan(plan: &serde_json::Value, table: &Path, accepted: &str) -> serde_json::Value {
    let rows: Vec<serde_json::Value> = plan["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| {
            serde_json::json!({
                "kind": row["kind"],
                "number": row["number"],
                "manual": row["manual"],
                "name": row["name"],
                "object": row["object"],
                "object_type": row["object_type"],
                "match": row["match"],
                "confidence": row["confidence"],
                "distance_units": row["distance_units"],
                "note": ""
            })
        })
        .collect();
    let table_sha = sha256(&std::fs::read(table).expect("read table"));
    serde_json::json!({
        "schema_version": 1,
        "table": { "path": table.file_name().unwrap().to_string_lossy(), "sha256": table_sha },
        "script_sha256": sha256(SCRIPT.as_bytes()),
        "controller": "vpmu",
        "inventory_sha256": plan["inventory_sha256"],
        "system": plan["system"],
        "rom": plan["rom"],
        "transform": plan["transform"],
        "rows": rows,
        "accepted_by": accepted,
        "generated_by": "test"
    })
}

#[test]
fn device_map_plan_fits_the_transform_and_audit_accepts_the_map() -> anyhow::Result<()> {
    let table = table()?;
    let inventory = inventory(&table)?;
    let plan_path = table.with_extension("plan.json");
    let output = run(&[
        "--device-map",
        "plan",
        "--table",
        table.to_str().unwrap(),
        "--inventory",
        inventory.to_str().unwrap(),
        "--sample",
        "switch.9=Sw9",
        "--sample",
        "switch.30=Sw30",
        "--hint",
        "lamp.1=l41",
        "--json",
        plan_path.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let plan = json(&output);
    assert_eq!(plan["transform"]["basis"], "fitted");
    assert_eq!(plan["transform"]["samples"], 2);
    assert!(
        plan["transform"]["rms_units"].as_f64().unwrap() < 0.01,
        "{}",
        plan["transform"]
    );
    assert_eq!(plan["rows"].as_array().unwrap().len(), 4, "{plan}");
    assert!(
        plan["rows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["match"] == "explicit" && row["object"] == "l41"),
        "{plan}"
    );
    assert!(plan["unresolved"].as_array().unwrap().is_empty(), "{plan}");
    assert!(plan["ambiguous"].as_array().unwrap().is_empty());
    assert!(plan_path.is_file(), "the plan was written to --json");

    // The accepted map audits clean against the table, the script and the
    // bundled spike3 profile that the map's ROM matches.
    let map_path = table.with_extension("map.json");
    let map = map_from_plan(&plan, &table, "human: reviewed the three rows");
    std::fs::write(&map_path, serde_json::to_vec_pretty(&map)?)?;
    let output = run(&[
        "--device-map",
        "audit",
        "--table",
        table.to_str().unwrap(),
        "--map",
        map_path.to_str().unwrap(),
        "--inventory",
        inventory.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let audit = json(&output);
    assert_eq!(audit["status"], "clean", "{audit}");
    assert_eq!(audit["rows_checked"], 4);
    assert!(audit["notes"].as_array().unwrap().is_empty(), "{audit}");
    Ok(())
}

#[test]
fn device_map_audit_exits_3_with_findings() -> anyhow::Result<()> {
    let table = table()?;
    let inventory = inventory(&table)?;
    let plan_output = run(&[
        "--device-map",
        "plan",
        "--table",
        table.to_str().unwrap(),
        "--inventory",
        inventory.to_str().unwrap(),
        "--transform",
        "1000,2000,0,0",
    ]);
    assert_eq!(
        plan_output.status.code(),
        Some(0),
        "{}",
        text(&plan_output.stderr)
    );
    let plan = json(&plan_output);
    assert_eq!(plan["transform"]["basis"], "supplied");
    let mut map = map_from_plan(&plan, &table, "");
    // Drop the row for switch 30, add a lamp row outside the profile range and
    // a row onto an object that does not exist.
    let rows = map["rows"].as_array_mut().unwrap();
    rows.retain(|row| row["number"] != 30);
    rows.push(serde_json::json!({
        "kind": "lamp", "number": 961, "object": "l41", "match": "explicit"
    }));
    rows.push(serde_json::json!({
        "kind": "switch", "number": 40, "object": "Missing", "match": "explicit"
    }));
    map["table"]["sha256"] = serde_json::json!("0".repeat(64));
    let map_path = table.with_extension("bad-map.json");
    std::fs::write(&map_path, serde_json::to_vec_pretty(&map)?)?;
    let output = run(&[
        "--device-map",
        "audit",
        "--table",
        table.to_str().unwrap(),
        "--map",
        map_path.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(3), "{}", text(&output.stderr));
    let audit = json(&output);
    let codes: Vec<&str> = audit["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|finding| finding["code"].as_str().unwrap())
        .collect();
    for expected in [
        "stale-table",
        "object-missing",
        "number-unmapped",
        "device-range",
    ] {
        assert!(
            codes.contains(&expected),
            "{expected} missing from {codes:?}"
        );
    }
    Ok(())
}

#[test]
fn device_map_reports_invalid_input_and_refuses_to_clobber() -> anyhow::Result<()> {
    let table = table()?;
    let inventory = inventory(&table)?;
    let bad_mode = run(&["--device-map", "guess"]);
    assert_eq!(bad_mode.status.code(), Some(2));
    assert!(text(&bad_mode.stderr).contains("VPX_DEVICE_MAP_INVALID_INPUT"));

    let missing = run(&["--device-map", "plan", "--table", table.to_str().unwrap()]);
    assert_eq!(missing.status.code(), Some(2), "{}", text(&missing.stderr));
    assert!(text(&missing.stderr).contains("--inventory is required"));

    let bad_hint = run(&[
        "--device-map",
        "plan",
        "--table",
        table.to_str().unwrap(),
        "--inventory",
        inventory.to_str().unwrap(),
        "--hint",
        "9=Sw9",
    ]);
    assert_eq!(bad_hint.status.code(), Some(2));
    assert!(text(&bad_hint.stderr).contains("kind.number=Object"));

    let bad_transform = run(&[
        "--device-map",
        "plan",
        "--table",
        table.to_str().unwrap(),
        "--inventory",
        inventory.to_str().unwrap(),
        "--transform",
        "1,2,3",
    ]);
    assert_eq!(bad_transform.status.code(), Some(2));
    assert!(text(&bad_transform.stderr).contains("a,b,tx,ty"));

    // --json never overwrites an existing path.
    let existing = table.with_extension("existing.json");
    std::fs::write(&existing, b"{}\n")?;
    let clobber = run(&[
        "--device-map",
        "plan",
        "--table",
        table.to_str().unwrap(),
        "--inventory",
        inventory.to_str().unwrap(),
        "--json",
        existing.to_str().unwrap(),
    ]);
    assert_eq!(clobber.status.code(), Some(4), "{}", text(&clobber.stderr));
    assert!(text(&clobber.stderr).contains("VPX_DEVICE_MAP_OUTPUT_ERROR"));
    assert_eq!(std::fs::read(&existing)?, b"{}\n");
    Ok(())
}

#[test]
fn a_fit_without_enough_correspondences_is_an_execution_error() -> anyhow::Result<()> {
    let table = table()?;
    let inventory = inventory(&table)?;
    let output = run(&[
        "--device-map",
        "plan",
        "--table",
        table.to_str().unwrap(),
        "--inventory",
        inventory.to_str().unwrap(),
        "--sample",
        "switch.9=Sw9",
    ]);
    assert_eq!(output.status.code(), Some(4), "{}", text(&output.stderr));
    assert!(text(&output.stderr).contains("VPX_DEVICE_MAP_EXECUTION_ERROR"));
    assert!(text(&output.stderr).contains("at least two samples"));
    Ok(())
}

#[test]
fn device_map_takes_the_table_positionally_and_expect_converted_excuses_a_new_script()
-> anyhow::Result<()> {
    let table = table()?;
    let inventory = inventory(&table)?;
    // The positional table form docs/VPMU_CONVERSION_WORKFLOW.md §5 uses.
    let plan_output = run(&[
        "--device-map",
        "plan",
        table.to_str().unwrap(),
        "--inventory",
        inventory.to_str().unwrap(),
        "--transform",
        "1000,2000,0,0",
        "--hint",
        "lamp.1=l41",
    ]);
    assert_eq!(
        plan_output.status.code(),
        Some(0),
        "{}",
        text(&plan_output.stderr)
    );
    let plan = json(&plan_output);
    assert_eq!(plan["rows"].as_array().unwrap().len(), 4, "{plan}");

    // A map accepted against the *source* script: the table now carries the
    // converted one, so the script digest no longer matches.
    let mut map = map_from_plan(&plan, &table, "human: accepted for the source script");
    map["script_sha256"] = serde_json::json!("f".repeat(64));
    let map_path = table.with_extension("converted-map.json");
    std::fs::write(&map_path, serde_json::to_vec_pretty(&map)?)?;

    let stale = run(&[
        "--device-map",
        "audit",
        table.to_str().unwrap(),
        "--map",
        map_path.to_str().unwrap(),
    ]);
    assert_eq!(stale.status.code(), Some(3), "{}", text(&stale.stderr));
    let stale = json(&stale);
    assert_eq!(stale["status"], "findings", "{stale}");
    assert!(
        stale["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|finding| finding["code"] == "stale-script"),
        "{stale}"
    );

    // `--expect-converted` says the difference is the conversion: no finding,
    // a note instead, and the symbol cross-check still runs.
    let converted = run(&[
        "--device-map",
        "audit",
        table.to_str().unwrap(),
        "--map",
        map_path.to_str().unwrap(),
        "--expect-converted",
    ]);
    assert_eq!(
        converted.status.code(),
        Some(0),
        "{}",
        text(&converted.stderr)
    );
    let converted = json(&converted);
    assert_eq!(converted["status"], "clean", "{converted}");
    assert_eq!(converted["rows_checked"], 4, "{converted}");
    assert!(
        converted["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|note| note
                .as_str()
                .unwrap_or_default()
                .contains("--expect-converted")),
        "{converted}"
    );
    Ok(())
}

/// A generated table with a script that uses a rest-state switch (11).
fn table_with_script(script: &str, objects: &[&str]) -> anyhow::Result<PathBuf> {
    let dir = tempfile::tempdir()?;
    let path = dir.keep().join("RestSwitch.vpx");
    vpin::vpx::new_minimal_vpx(&path)?;
    let mut vpx = vpin::vpx::read(&path)?;
    vpx.set_script(script.to_string());
    for name in objects {
        let mut trigger = vpin::vpx::gameitem::trigger::Trigger::default();
        trigger.name = (*name).to_string();
        trigger.center.x = 100.0;
        trigger.center.y = 100.0;
        vpx.add_game_item(vpin::vpx::gameitem::GameItemEnum::Trigger(trigger));
    }
    vpin::vpx::write(&path, &vpx)?;
    Ok(path)
}

#[test]
fn controller_profile_list_includes_emulator_fact_fields() -> anyhow::Result<()> {
    let output = run(&["--list-controller-profiles"]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let data = json(&output);
    let profile = &data["profiles"][0];
    assert_eq!(profile["id"], "spike3-acdc-087");
    assert_eq!(profile["switch_matrix"]["system"], "spike3");
    assert!(
        profile["switch_matrix"]["notes"]
            .as_str()
            .unwrap_or_default()
            .contains("spike2.vbs"),
        "{profile}"
    );
    let rest: Vec<u64> = profile["rest_switches"]
        .as_array()
        .expect("rest_switches")
        .iter()
        .map(|entry| entry["number"].as_u64().unwrap())
        .collect();
    for expected in [11, 12, 15, 16, 17, 18, 19, 20, 24, 1024] {
        assert!(rest.contains(&expected), "{expected} missing from {rest:?}");
    }
    assert!(profile["signature_notes"].is_array(), "{profile}");
    Ok(())
}

#[test]
fn conversion_audit_reports_rest_switches_as_info() -> anyhow::Result<()> {
    let script = "Option Explicit\r\nConst cGameName = \"acdr_087h\"\r\n\
Sub Init()\r\n  Set Controller = CreateObject(\"VPMU.Controller\")\r\n\
  Controller.Switch(11) = True\r\nEnd Sub\r\n";
    let path = table_with_script(script, &[])?;
    let output = run(&["--conversion-audit", path.to_str().unwrap()]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "info-only findings do not fail the audit: {}",
        text(&output.stderr)
    );
    let report = json(&output);
    let rest: Vec<&serde_json::Value> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|finding| finding["rule"] == "rest-switch")
        .collect();
    assert_eq!(rest.len(), 1, "{report}");
    assert_eq!(rest[0]["severity"], "info");
    assert_eq!(rest[0]["line"], 5);
    assert!(
        rest[0]["message"]
            .as_str()
            .unwrap()
            .contains("rest-state switch (eos)")
    );
    assert!(
        report["rules_run"]
            .as_array()
            .unwrap()
            .iter()
            .any(|rule| rule == "rest-switch")
    );

    // A warning finding still fails the audit with exit 3.
    let warning_script = "Option Explicit\r\nConst cGameName = \"acdr_087h\"\r\n\
Sub Init()\r\n  Set Controller = CreateObject(\"VPMU.Controller\")\r\n\
  SolCallback(19) = \"MissingHandler\"\r\nEnd Sub\r\n";
    let path = table_with_script(warning_script, &[])?;
    let output = run(&["--conversion-audit", path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(3), "{}", text(&output.stderr));
    Ok(())
}

#[test]
fn device_map_audit_reports_rest_switches_as_info() -> anyhow::Result<()> {
    let script = "Option Explicit\r\nConst cGameName = \"acdr_087h\"\r\n\
Sub Init()\r\n  Set Controller = CreateObject(\"VPMU.Controller\")\r\n\
  Controller.Switch(9) = True\r\n  Controller.Switch(11) = True\r\nEnd Sub\r\n";
    let table = table_with_script(script, &["Sw9"])?;
    let table_sha = sha256(&std::fs::read(&table)?);
    let map = serde_json::json!({
        "schema_version": 1,
        "table": { "path": "RestSwitch.vpx", "sha256": table_sha },
        "script_sha256": sha256(script.as_bytes()),
        "controller": "vpmu",
        "system": "spike3",
        "rom": "acdr_087h",
        "rows": [
            { "kind": "switch", "number": 9, "object": "Sw9", "match": "explicit", "note": "" }
        ],
        "accepted_by": "test",
        "generated_by": "test"
    });
    let map_path = table.with_extension("rest-map.json");
    std::fs::write(&map_path, serde_json::to_vec_pretty(&map)?)?;
    let output = run(&[
        "--device-map",
        "audit",
        "--table",
        table.to_str().unwrap(),
        "--map",
        map_path.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(3), "{}", text(&output.stderr));
    let audit = json(&output);
    let rest: Vec<&serde_json::Value> = audit["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|finding| finding["code"] == "rest-switch")
        .collect();
    assert_eq!(rest.len(), 1, "{audit}");
    assert_eq!(rest[0]["severity"], "info");
    assert_eq!(rest[0]["number"], 11);
    assert!(
        rest[0]["message"]
            .as_str()
            .unwrap()
            .contains("rest-state switch (eos)")
    );
    Ok(())
}
