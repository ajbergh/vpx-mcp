//! C11 (FR-13) coverage: script renumbering plan from a device map and the
//! `--script-edit plan|apply` fragment CLI.
//!
//! Every fixture is a generated table; no proprietary asset or script is used.
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_vpx-mcp")
}

const SCRIPT: &str = "Option Explicit\r\nConst cGameName = \"acd_170h\"\r\n\
Sub Init()\r\n  Set Controller = CreateObject(\"VPinMAME.Controller\")\r\n\
  Controller.Switch(21) = True\r\n  PulseSw 22\r\n\
  SolCallback(19) = \"SolLFlipper\"\r\n  Lampz.MassAssign(41) = \"l41\"\r\n\
  Lampz.OnLamp(41) = \"l41\"\r\n  SetLamp 41, 1\r\n\
  Controller.GI(1) = True\r\nEnd Sub\r\n\
Sub SolLFlipper(Enabled)\r\n  If Enabled Then PulseSw 22 Else PulseSw 22\r\nEnd Sub\r\n";

fn table_at(tables: &Path, name: &str, script: &str) -> anyhow::Result<PathBuf> {
    std::fs::create_dir_all(tables)?;
    let path = tables.join(name);
    vpin::vpx::new_minimal_vpx(&path)?;
    let mut table = vpin::vpx::read(&path)?;
    table.set_script(script.to_string());
    for object in ["Sw21", "Sw22"] {
        let mut trigger = vpin::vpx::gameitem::trigger::Trigger::default();
        trigger.name = object.to_string();
        table.add_game_item(vpin::vpx::gameitem::GameItemEnum::Trigger(trigger));
    }
    for object in ["l41", "CoinLamp"] {
        let mut light = vpin::vpx::gameitem::light::Light::default();
        light.name = object.to_string();
        table.add_game_item(vpin::vpx::gameitem::GameItemEnum::Light(light));
    }
    let mut flipper = vpin::vpx::gameitem::flipper::Flipper::default();
    flipper.name = "LeftFlipper".to_string();
    table.add_game_item(vpin::vpx::gameitem::GameItemEnum::Flipper(flipper));
    vpin::vpx::write(&path, &table)?;
    Ok(path)
}

fn table(name: &str, script: &str) -> anyhow::Result<PathBuf> {
    let dir = tempfile::tempdir()?;
    table_at(&dir.keep(), name, script)
}

fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn script_of(path: &Path) -> anyhow::Result<String> {
    Ok(vpin::vpx::read(path)?.gamedata.code.string.clone())
}

fn run(args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut command = Command::new(binary());
    command.args(args);
    for key in [
        "VPX_TABLES_ROOT",
        "VPX_ASSETS_ROOT",
        "VPX_OUTPUT_ROOT",
        "VPX_ENABLE_WRITES",
        "VPX_ENABLE_MCP_WRITES",
        "VPX_ENABLE_SOURCE_WRITES",
    ] {
        command.env_remove(key);
    }
    for (key, value) in env {
        command.env(key, value);
    }
    command.output().expect("run vpx-mcp")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn json(output: &Output) -> serde_json::Value {
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|error| panic!("stdout is not JSON: {error}\n{}", text(&output.stdout)))
}

fn map_rows() -> Vec<serde_json::Value> {
    vec![
        serde_json::json!({ "kind": "switch", "number": 9, "object": "Sw21",
                            "match": "explicit", "confidence": "high" }),
        serde_json::json!({ "kind": "switch", "number": 8, "object": "Sw22",
                            "match": "explicit", "confidence": "high" }),
        serde_json::json!({ "kind": "driver", "number": 3, "old_number": 19,
                            "object": "LeftFlipper", "match": "manual", "confidence": "high" }),
        serde_json::json!({ "kind": "lamp", "number": 7, "object": "l41",
                            "match": "explicit", "confidence": "high" }),
    ]
}

fn map_file(
    path: &Path,
    table: &Path,
    script: &str,
    rows: Vec<serde_json::Value>,
) -> anyhow::Result<()> {
    let map = serde_json::json!({
        "schema_version": 1,
        "table": {
            "path": table.file_name().unwrap().to_string_lossy(),
            "sha256": sha256(&std::fs::read(table)?)
        },
        "script_sha256": sha256(script.as_bytes()),
        "controller": "pinmame",
        "inventory_sha256": null,
        "system": "spike3",
        "rom": "acdr_087h",
        "transform": null,
        "rows": rows,
        "accepted_by": "human: generated fixture",
        "generated_by": "test"
    });
    std::fs::write(path, serde_json::to_vec_pretty(&map)?)?;
    Ok(())
}

#[test]
fn script_renumber_plan_writes_a_fresh_script_and_reports_diff_and_delta() -> anyhow::Result<()> {
    let table = table("Renumber.vpx", SCRIPT)?;
    let table_before = std::fs::read(&table)?;
    let assets = tempfile::tempdir()?;
    // Resolve the map below VPX_ASSETS_ROOT like --device-map does.
    map_file(&assets.path().join("map.json"), &table, SCRIPT, map_rows())?;
    let out_dir = tempfile::tempdir()?;
    let out = out_dir.path().join("renumbered.vbs");
    let report_path = out_dir.path().join("report.json");
    let output = run(
        &[
            "--script-renumber",
            "plan",
            "--table",
            table.to_str().unwrap(),
            "--map",
            "map.json",
            "--out",
            out.to_str().unwrap(),
            "--json",
            report_path.to_str().unwrap(),
        ],
        &[("VPX_ASSETS_ROOT", assets.path().to_str().unwrap())],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let report = json(&output);
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["operation"], "script_device_renumber_plan");
    assert_eq!(report["applied"], false);
    assert_eq!(report["runtime_tested"], false);
    assert_eq!(report["changed_sites"], 8, "{report}");
    assert_eq!(report["unchanged_sites"], 0);
    assert_eq!(report["changes"].as_array().unwrap().len(), 8);
    assert_eq!(report["output_file"], out.to_str().unwrap());
    assert_eq!(report["structure"]["counts"]["changed"], 2, "{report}");
    assert!(
        report["structure"]["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|block| block["name"] == "SolLFlipper" && block["status"] == "changed"),
        "{report}"
    );
    let switch_delta = report["symbol_delta"]
        .as_array()
        .unwrap()
        .iter()
        .find(|delta| delta["kind"] == "switch")
        .expect("switch delta");
    assert_eq!(switch_delta["added"], serde_json::json!([9]));
    assert_eq!(switch_delta["removed"], serde_json::json!([21]));
    let pulse_delta = report["symbol_delta"]
        .as_array()
        .unwrap()
        .iter()
        .find(|delta| delta["kind"] == "pulse")
        .expect("pulse delta");
    assert_eq!(pulse_delta["added"], serde_json::json!([8]));
    assert_eq!(pulse_delta["removed"], serde_json::json!([22]));
    let switch_mapping = report["mappings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|mapping| mapping["kind"] == "switch" && mapping["old"] == 21)
        .expect("switch mapping");
    assert_eq!(switch_mapping["new"], 9);
    assert_eq!(switch_mapping["basis"], "object-suffix");
    let driver_mapping = report["mappings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|mapping| mapping["kind"] == "driver")
        .expect("driver mapping");
    assert_eq!(driver_mapping["new"], 3);
    assert_eq!(driver_mapping["basis"], "explicit");
    // The written script is the fresh file; the table is untouched.
    let written = std::fs::read_to_string(&out)?;
    assert!(written.contains("Controller.Switch(9) = True"), "{written}");
    assert!(written.contains("PulseSw 8"), "{written}");
    assert!(
        written.contains("SolCallback(3) = \"SolLFlipper\""),
        "{written}"
    );
    assert!(
        written.contains("Lampz.MassAssign(7) = \"l41\""),
        "{written}"
    );
    assert!(written.contains("Lampz.OnLamp(7) = \"l41\""), "{written}");
    assert!(written.contains("SetLamp 7, 1"), "{written}");
    assert!(written.contains("Controller.GI(1) = True"), "{written}");
    assert_eq!(std::fs::read(&table)?, table_before);
    assert_eq!(
        std::fs::read_to_string(&report_path)?,
        format!("{}\n", serde_json::to_string_pretty(&report)?)
    );

    // The output script and report paths never clobber.
    let clobber = run(
        &[
            "--script-renumber",
            "plan",
            table.to_str().unwrap(),
            "--map",
            "map.json",
            "--out",
            out.to_str().unwrap(),
        ],
        &[("VPX_ASSETS_ROOT", assets.path().to_str().unwrap())],
    );
    assert_eq!(clobber.status.code(), Some(4), "{}", text(&clobber.stderr));
    assert!(text(&clobber.stderr).contains("VPX_SCRIPT_RENUMBER_OUTPUT_ERROR"));
    assert_eq!(std::fs::read_to_string(&out)?, written);
    let clobber_report = run(
        &[
            "--script-renumber",
            "plan",
            "--table",
            table.to_str().unwrap(),
            "--map",
            "map.json",
            "--out",
            out_dir.path().join("other.vbs").to_str().unwrap(),
            "--json",
            report_path.to_str().unwrap(),
        ],
        &[("VPX_ASSETS_ROOT", assets.path().to_str().unwrap())],
    );
    assert_eq!(clobber_report.status.code(), Some(4));
    assert!(text(&clobber_report.stderr).contains("VPX_SCRIPT_RENUMBER_OUTPUT_ERROR"));
    assert_eq!(
        std::fs::read_to_string(&report_path)?,
        format!("{}\n", serde_json::to_string_pretty(&report)?)
    );
    // This command never applies.
    let apply = run(&["--script-renumber", "apply"], &[]);
    assert_eq!(apply.status.code(), Some(2));
    assert!(text(&apply.stderr).contains("never applies"));
    Ok(())
}

#[test]
fn script_renumber_refuses_unresolved_unmapped_zero_change_and_stale_maps() -> anyhow::Result<()> {
    let out_dir = tempfile::tempdir()?;
    let out = out_dir.path().join("refused.vbs");

    // Unresolved expression site -> exit 3, no output.
    let unresolved_script = SCRIPT.replace("PulseSw 22", "PulseSw sw");
    let unresolved_table = table("Unresolved.vpx", &unresolved_script)?;
    let map_path = unresolved_table.with_extension("map.json");
    map_file(&map_path, &unresolved_table, &unresolved_script, map_rows())?;
    let output = run(
        &[
            "--script-renumber",
            "plan",
            "--table",
            unresolved_table.to_str().unwrap(),
            "--map",
            map_path.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(output.status.code(), Some(3), "{}", text(&output.stderr));
    assert!(text(&output.stderr).contains("VPX_SCRIPT_RENUMBER_REFUSED"));
    assert!(text(&output.stderr).contains("unresolved script site"));
    assert!(!out.exists());

    // Unmapped site -> exit 3.
    let unmapped_table = table("Unmapped.vpx", SCRIPT)?;
    let map_path = unmapped_table.with_extension("map.json");
    let rows = vec![serde_json::json!({
        "kind": "switch", "number": 9, "object": "Missing", "match": "explicit"
    })];
    map_file(&map_path, &unmapped_table, SCRIPT, rows)?;
    let output = run(
        &[
            "--script-renumber",
            "plan",
            unmapped_table.to_str().unwrap(),
            "--map",
            map_path.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(output.status.code(), Some(3), "{}", text(&output.stderr));
    assert!(text(&output.stderr).contains("unmapped script site"));
    assert!(!out.exists());

    // Zero changes -> exit 3.
    let identity = vec![
        serde_json::json!({ "kind": "switch", "number": 21, "old_number": 21,
                            "object": "Sw21", "match": "explicit" }),
        serde_json::json!({ "kind": "switch", "number": 22, "old_number": 22,
                            "object": "Sw22", "match": "explicit" }),
        serde_json::json!({ "kind": "driver", "number": 19, "old_number": 19,
                            "object": "LeftFlipper", "match": "manual" }),
        serde_json::json!({ "kind": "lamp", "number": 41, "old_number": 41,
                            "object": "l41", "match": "explicit" }),
    ];
    map_file(&map_path, &unmapped_table, SCRIPT, identity)?;
    let output = run(
        &[
            "--script-renumber",
            "plan",
            unmapped_table.to_str().unwrap(),
            "--map",
            map_path.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(output.status.code(), Some(3), "{}", text(&output.stderr));
    assert!(text(&output.stderr).contains("zero changes"));
    assert!(!out.exists());

    // Stale table digest -> exit 3.
    map_file(&map_path, &unmapped_table, SCRIPT, map_rows())?;
    let mut map: serde_json::Value = serde_json::from_slice(&std::fs::read(&map_path)?)?;
    map["table"]["sha256"] = serde_json::json!("0".repeat(64));
    std::fs::write(&map_path, serde_json::to_vec_pretty(&map)?)?;
    let output = run(
        &[
            "--script-renumber",
            "plan",
            unmapped_table.to_str().unwrap(),
            "--map",
            map_path.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(output.status.code(), Some(3), "{}", text(&output.stderr));
    assert!(text(&output.stderr).contains("bound to table"));
    assert!(!out.exists());

    // Missing required flags -> exit 2.
    let missing = run(&["--script-renumber", "plan", "--map", "x"], &[]);
    assert_eq!(missing.status.code(), Some(2));
    assert!(text(&missing.stderr).contains("VPX_SCRIPT_RENUMBER_INVALID_INPUT"));
    Ok(())
}

#[test]
fn script_edit_plan_and_apply_round_trip_through_the_reviewed_write_path() -> anyhow::Result<()> {
    let tables = tempfile::tempdir()?;
    let outputs = tempfile::tempdir()?;
    let work = tempfile::tempdir()?;
    let table_path = table_at(
        tables.path(),
        "Edit.vpx",
        "Option Explicit\r\nConst Value = 1\r\n",
    )?;
    let plan_path = work.path().join("edit.plan.json");
    let tables_env = tables.path().to_str().unwrap().to_string();
    let output_env = outputs.path().to_str().unwrap().to_string();

    let planned = run(
        &[
            "--script-edit",
            "plan",
            "--table",
            table_path.to_str().unwrap(),
            "--old-text",
            "Value = 1",
            "--new-text",
            "Value = 2",
            "--json",
            plan_path.to_str().unwrap(),
        ],
        &[("VPX_TABLES_ROOT", &tables_env)],
    );
    assert_eq!(planned.status.code(), Some(0), "{}", text(&planned.stderr));
    let plan = json(&planned);
    assert_eq!(plan["operation"], "exact_script_fragment_replace");
    assert_eq!(plan["match_line"], 2);
    assert_eq!(plan["old_text"], "Value = 1");
    assert_eq!(plan["new_text"], "Value = 2");
    assert_eq!(plan["plan_id"].as_str().unwrap().len(), 64);
    assert_eq!(
        std::fs::read_to_string(&plan_path)?,
        format!("{}\n", serde_json::to_string_pretty(&plan)?)
    );
    // A stale expected digest is an execution error (exit 4).
    let stale = run(
        &[
            "--script-edit",
            "plan",
            "--table",
            table_path.to_str().unwrap(),
            "--old-text",
            "Value = 1",
            "--new-text",
            "Value = 2",
            "--expected-source-sha256",
            &"0".repeat(64),
        ],
        &[("VPX_TABLES_ROOT", &tables_env)],
    );
    assert_eq!(stale.status.code(), Some(4), "{}", text(&stale.stderr));
    assert!(text(&stale.stderr).contains("VPX_SCRIPT_EDIT_EXECUTION_ERROR"));

    // Applying requires --approve.
    let no_approve = run(
        &[
            "--script-edit",
            "apply",
            "--table",
            table_path.to_str().unwrap(),
            "--plan",
            plan_path.to_str().unwrap(),
        ],
        &[
            ("VPX_TABLES_ROOT", &tables_env),
            ("VPX_OUTPUT_ROOT", &output_env),
            ("VPX_ENABLE_MCP_WRITES", "1"),
            ("VPX_ENABLE_SOURCE_WRITES", "1"),
        ],
    );
    assert_eq!(
        no_approve.status.code(),
        Some(2),
        "{}",
        text(&no_approve.stderr)
    );
    assert!(text(&no_approve.stderr).contains("--approve"));

    // Applying without the write gates is refused.
    let ungated = run(
        &[
            "--script-edit",
            "apply",
            "--table",
            table_path.to_str().unwrap(),
            "--plan",
            plan_path.to_str().unwrap(),
            "--approve",
        ],
        &[
            ("VPX_TABLES_ROOT", &tables_env),
            ("VPX_OUTPUT_ROOT", &output_env),
        ],
    );
    assert_eq!(ungated.status.code(), Some(4), "{}", text(&ungated.stderr));
    assert_eq!(
        script_of(&table_path)?,
        "Option Explicit\r\nConst Value = 1\r\n"
    );

    let applied = run(
        &[
            "--script-edit",
            "apply",
            "--table",
            table_path.to_str().unwrap(),
            "--plan",
            plan_path.to_str().unwrap(),
            "--approve",
        ],
        &[
            ("VPX_TABLES_ROOT", &tables_env),
            ("VPX_OUTPUT_ROOT", &output_env),
            ("VPX_ENABLE_MCP_WRITES", "1"),
            ("VPX_ENABLE_SOURCE_WRITES", "1"),
        ],
    );
    assert_eq!(applied.status.code(), Some(0), "{}", text(&applied.stderr));
    let receipt = json(&applied);
    assert_eq!(receipt["schema_version"], 1);
    assert_eq!(receipt["source_replaced"], true);
    assert_eq!(receipt["script_sha256"], plan["proposed_script_sha256"]);
    assert_eq!(
        script_of(&table_path)?,
        "Option Explicit\r\nConst Value = 2\r\n"
    );
    let backup = outputs
        .path()
        .join(receipt["backup_directory"].as_str().unwrap());
    assert!(backup.join("original.vpx").is_file(), "backup retained");
    // Replay fails without changing the source again.
    let replay = run(
        &[
            "--script-edit",
            "apply",
            "--table",
            table_path.to_str().unwrap(),
            "--plan",
            plan_path.to_str().unwrap(),
            "--approve",
        ],
        &[
            ("VPX_TABLES_ROOT", &tables_env),
            ("VPX_OUTPUT_ROOT", &output_env),
            ("VPX_ENABLE_MCP_WRITES", "1"),
            ("VPX_ENABLE_SOURCE_WRITES", "1"),
        ],
    );
    assert_eq!(replay.status.code(), Some(4), "{}", text(&replay.stderr));
    assert_eq!(
        script_of(&table_path)?,
        "Option Explicit\r\nConst Value = 2\r\n"
    );
    Ok(())
}

#[test]
fn script_renumber_refuses_sidecar_output_early_preflight_and_compound_or_expression_sites()
-> anyhow::Result<()> {
    let safety_table = table("Safety.vpx", SCRIPT)?;
    let assets = tempfile::tempdir()?;
    map_file(
        &assets.path().join("map.json"),
        &safety_table,
        SCRIPT,
        map_rows(),
    )?;
    let work = tempfile::tempdir()?;

    // The output may not be the table's own sidecar script.
    let sidecar = safety_table.with_extension("vbs");
    let output = run(
        &[
            "--script-renumber",
            "plan",
            safety_table.to_str().unwrap(),
            "--map",
            "map.json",
            "--out",
            sidecar.to_str().unwrap(),
        ],
        &[("VPX_ASSETS_ROOT", assets.path().to_str().unwrap())],
    );
    assert_eq!(output.status.code(), Some(3), "{}", text(&output.stderr));
    assert!(
        text(&output.stderr).contains("sidecar script"),
        "{}",
        text(&output.stderr)
    );
    assert!(!sidecar.exists());

    // An existing --json report refuses before writing the script file.
    let existing_report = work.path().join("existing.json");
    std::fs::write(&existing_report, b"{}")?;
    let fresh_out = work.path().join("fresh.vbs");
    let output = run(
        &[
            "--script-renumber",
            "plan",
            safety_table.to_str().unwrap(),
            "--map",
            "map.json",
            "--out",
            fresh_out.to_str().unwrap(),
            "--json",
            existing_report.to_str().unwrap(),
        ],
        &[("VPX_ASSETS_ROOT", assets.path().to_str().unwrap())],
    );
    assert_eq!(output.status.code(), Some(4), "{}", text(&output.stderr));
    assert!(
        !fresh_out.exists(),
        "no script file on a refused report path"
    );
    assert_eq!(std::fs::read(&existing_report)?, b"{}");

    // --out and --json may not name the same file.
    let same = work.path().join("same.out");
    let output = run(
        &[
            "--script-renumber",
            "plan",
            safety_table.to_str().unwrap(),
            "--map",
            "map.json",
            "--out",
            same.to_str().unwrap(),
            "--json",
            same.to_str().unwrap(),
        ],
        &[("VPX_ASSETS_ROOT", assets.path().to_str().unwrap())],
    );
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
    assert!(!same.exists());

    // Malformed map JSON is invalid input (exit 2), not an execution error.
    let bad_map = work.path().join("bad.json");
    std::fs::write(&bad_map, b"not json")?;
    let output = run(
        &[
            "--script-renumber",
            "plan",
            safety_table.to_str().unwrap(),
            "--map",
            bad_map.to_str().unwrap(),
            "--out",
            work.path().join("bad.vbs").to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
    assert!(text(&output.stderr).contains("VPX_SCRIPT_RENUMBER_INVALID_INPUT"));

    // An after-verb expression is refused, not rewritten in part.
    let expression_script = "Option Explicit\r\nSub A()\r\n  PulseSw 22 + 1\r\nEnd Sub\r\n";
    let expression_table = table("Expression.vpx", expression_script)?;
    let expression_map = work.path().join("expression.map.json");
    map_file(
        &expression_map,
        &expression_table,
        expression_script,
        vec![
            serde_json::json!({ "kind": "switch", "number": 8, "object": "Sw22", "match": "explicit" }),
        ],
    )?;
    let expression_out = work.path().join("expression.vbs");
    let output = run(
        &[
            "--script-renumber",
            "plan",
            expression_table.to_str().unwrap(),
            "--map",
            expression_map.to_str().unwrap(),
            "--out",
            expression_out.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(output.status.code(), Some(3), "{}", text(&output.stderr));
    assert!(
        text(&output.stderr).contains("unresolved script site"),
        "{}",
        text(&output.stderr)
    );
    assert!(!expression_out.exists());

    // A compound line keeps both API sites, so a missing lamp row refuses the plan.
    let compound_script = "Option Explicit\r\nSub A()\r\n  If Enabled Then PulseSw 22 Else SetLamp 41, 1\r\nEnd Sub\r\n";
    let compound_table = table("Compound.vpx", compound_script)?;
    let compound_map = work.path().join("compound.map.json");
    map_file(
        &compound_map,
        &compound_table,
        compound_script,
        vec![
            serde_json::json!({ "kind": "switch", "number": 8, "object": "Sw22", "match": "explicit" }),
        ],
    )?;
    let compound_out = work.path().join("compound.vbs");
    let output = run(
        &[
            "--script-renumber",
            "plan",
            compound_table.to_str().unwrap(),
            "--map",
            compound_map.to_str().unwrap(),
            "--out",
            compound_out.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(output.status.code(), Some(3), "{}", text(&output.stderr));
    assert!(
        text(&output.stderr).contains("unmapped script site")
            && text(&output.stderr).contains("setlamp 41"),
        "{}",
        text(&output.stderr)
    );
    assert!(!compound_out.exists());
    Ok(())
}

#[test]
fn script_edit_plan_report_errors_are_output_errors() -> anyhow::Result<()> {
    let tables = tempfile::tempdir()?;
    let work = tempfile::tempdir()?;
    let table = table_at(
        tables.path(),
        "EditJson.vpx",
        "Option Explicit\r\nConst Value = 1\r\n",
    )?;
    let tables_env = tables.path().to_str().unwrap().to_string();

    // An existing report file is refused with exit 4 and stays unchanged.
    let existing = work.path().join("existing.json");
    std::fs::write(&existing, b"{}")?;
    let output = run(
        &[
            "--script-edit",
            "plan",
            "--table",
            table.to_str().unwrap(),
            "--old-text",
            "Value = 1",
            "--new-text",
            "Value = 2",
            "--json",
            existing.to_str().unwrap(),
        ],
        &[("VPX_TABLES_ROOT", &tables_env)],
    );
    assert_eq!(output.status.code(), Some(4), "{}", text(&output.stderr));
    assert!(text(&output.stderr).contains("VPX_SCRIPT_EDIT_OUTPUT_ERROR"));
    assert_eq!(std::fs::read(&existing)?, b"{}");

    // A report path whose parent does not exist is an output error (exit 4), not invalid input.
    let missing_parent = work.path().join("missing").join("plan.json");
    let output = run(
        &[
            "--script-edit",
            "plan",
            "--table",
            table.to_str().unwrap(),
            "--old-text",
            "Value = 1",
            "--new-text",
            "Value = 2",
            "--json",
            missing_parent.to_str().unwrap(),
        ],
        &[("VPX_TABLES_ROOT", &tables_env)],
    );
    assert_eq!(output.status.code(), Some(4), "{}", text(&output.stderr));
    assert!(text(&output.stderr).contains("VPX_SCRIPT_EDIT_OUTPUT_ERROR"));
    assert!(!missing_parent.exists());
    Ok(())
}
