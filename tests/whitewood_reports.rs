//! White-wood roadmap coverage for structured reports:
//! WW-10 `--list-game-items` filtering/pagination/JSON stability and
//! WW-13 deterministic extract/assemble round-trip classification.
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_vpx-mcp")
}

fn run(args: &[&str]) -> Output {
    Command::new(binary())
        .args(args)
        .output()
        .expect("run vpx-mcp")
}

fn run_in(cwd: &Path, args: &[&str], env: &[(&str, &str)]) -> Output {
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

const GAME_SCRIPT: &str = "Option Explicit\r\n\
Sub LeftFlipper_Hit()\r\n\
End Sub\r\n\
Sub Sw1_Hit()\r\n\
End Sub\r\n\
Sub Deep_Target_Hit()\r\n\
End Sub\r\n";

fn items_table(dir: &Path) -> anyhow::Result<PathBuf> {
    let path = dir.join("Fixture.vpx");
    vpin::vpx::new_minimal_vpx(&path)?;
    let mut table = vpin::vpx::read(&path)?;
    table.set_script(GAME_SCRIPT.to_string());
    let mut light = vpin::vpx::gameitem::light::Light::default();
    light.name = "L1".to_string();
    table.add_game_item(vpin::vpx::gameitem::GameItemEnum::Light(light));
    let mut flipper = vpin::vpx::gameitem::flipper::Flipper::default();
    flipper.name = "LeftFlipper".to_string();
    table.add_game_item(vpin::vpx::gameitem::GameItemEnum::Flipper(flipper));
    let mut trigger = vpin::vpx::gameitem::trigger::Trigger::default();
    trigger.name = "Sw1".to_string();
    table.add_game_item(vpin::vpx::gameitem::GameItemEnum::Trigger(trigger));
    let mut deep = vpin::vpx::gameitem::trigger::Trigger::default();
    deep.name = "Deep_Target".to_string();
    table.add_game_item(vpin::vpx::gameitem::GameItemEnum::Trigger(deep));
    let mut no_handler = vpin::vpx::gameitem::trigger::Trigger::default();
    no_handler.name = "NoHandler".to_string();
    table.add_game_item(vpin::vpx::gameitem::GameItemEnum::Trigger(no_handler));
    vpin::vpx::write(&path, &table)?;
    Ok(path)
}

fn rows(report: &serde_json::Value) -> Vec<&serde_json::Value> {
    report["items"]
        .as_array()
        .expect("items array")
        .iter()
        .collect()
}

fn names(report: &serde_json::Value) -> Vec<&str> {
    rows(report)
        .into_iter()
        .map(|row| row["name"].as_str().expect("row name"))
        .collect()
}

/// WW-10: type/name/with/without handler filters, pagination, stable JSON
/// fields, fresh output no-clobber and the shared relative path rule.
#[test]
fn list_game_items_filters_handlers_pagination_and_json_output() -> anyhow::Result<()> {
    let workspace = tempfile::tempdir()?;
    let tables = workspace.path().join("tables");
    let elsewhere = workspace.path().join("elsewhere");
    std::fs::create_dir_all(&tables)?;
    std::fs::create_dir_all(&elsewhere)?;
    let table = items_table(&tables)?;
    let table_arg = table.to_str().unwrap();

    let output = run(&["--list-game-items", table_arg]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&output.stdout),
        text(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["table"], "Fixture.vpx");
    assert_eq!(report["table_sha256"].as_str().unwrap().len(), 64);
    assert_eq!(report["filters"]["offset"], 0);
    assert_eq!(report["filters"]["limit"], 2000);
    assert_eq!(report["total_items"], 5);
    assert_eq!(report["matched_items"], 5);
    assert_eq!(report["returned_items"], 5);
    assert_eq!(report["script_handler_count"], 3);
    assert_eq!(report["items_without_handlers"], 2);
    assert_eq!(report["runtime_tested"], false);
    let first = rows(&report)[0];
    assert_eq!(first["index"], 0);
    assert_eq!(first["name"], "L1");
    assert_eq!(first["type"], "Light");
    assert!(first.get("visible").is_some());
    assert!(first.get("locked").is_some());
    assert_eq!(first["has_script_handler"], false);

    let deep = rows(&report)
        .into_iter()
        .find(|row| row["name"] == "Deep_Target")
        .expect("underscored object row");
    assert_eq!(
        deep["script_handlers"],
        serde_json::json!(["Deep_Target_Hit"])
    );
    assert_eq!(deep["has_script_handler"], true);

    let by_type = run(&["--list-game-items", table_arg, "--type", "light"]);
    assert_eq!(by_type.status.code(), Some(0), "{}", text(&by_type.stderr));
    let by_type: serde_json::Value = serde_json::from_slice(&by_type.stdout)?;
    assert_eq!(names(&by_type), vec!["L1"]);
    assert_eq!(by_type["filters"]["item_type"], "light");

    let by_name = run(&["--list-game-items", table_arg, "--name", "FLIP"]);
    assert_eq!(by_name.status.code(), Some(0), "{}", text(&by_name.stderr));
    let by_name: serde_json::Value = serde_json::from_slice(&by_name.stdout)?;
    assert_eq!(names(&by_name), vec!["LeftFlipper"]);

    let with = run(&["--list-game-items", table_arg, "--with-handlers"]);
    assert_eq!(with.status.code(), Some(0), "{}", text(&with.stderr));
    let with: serde_json::Value = serde_json::from_slice(&with.stdout)?;
    let mut with_names = names(&with);
    with_names.sort_unstable();
    assert_eq!(with_names, vec!["Deep_Target", "LeftFlipper", "Sw1"]);
    assert!(
        rows(&with)
            .iter()
            .all(|row| row["has_script_handler"] == true)
    );

    let without = run(&["--list-game-items", table_arg, "--without-handlers"]);
    assert_eq!(without.status.code(), Some(0), "{}", text(&without.stderr));
    let without: serde_json::Value = serde_json::from_slice(&without.stdout)?;
    let mut without_names = names(&without);
    without_names.sort_unstable();
    assert_eq!(without_names, vec!["L1", "NoHandler"]);
    assert!(
        rows(&without)
            .iter()
            .all(|row| row["has_script_handler"] == false)
    );
    assert_eq!(without["items_without_handlers"], 2);

    let page = run(&[
        "--list-game-items",
        table_arg,
        "--limit",
        "2",
        "--offset",
        "1",
    ]);
    assert_eq!(page.status.code(), Some(0), "{}", text(&page.stderr));
    let page: serde_json::Value = serde_json::from_slice(&page.stdout)?;
    assert_eq!(page["matched_items"], 5);
    assert_eq!(page["returned_items"], 2);
    assert_eq!(page["next_offset"], 3);
    assert_eq!(page["filters"]["offset"], 1);
    assert_eq!(page["filters"]["limit"], 2);
    assert_eq!(names(&page), vec!["LeftFlipper", "Sw1"]);

    // `--json <fresh file>` mirrors the stdout report and never clobbers.
    let report_path = workspace.path().join("items.json");
    let written = run(&[
        "--list-game-items",
        table_arg,
        "--without-handlers",
        "--json",
        report_path.to_str().unwrap(),
    ]);
    assert_eq!(written.status.code(), Some(0), "{}", text(&written.stderr));
    let stdout_report: serde_json::Value = serde_json::from_slice(&written.stdout)?;
    let file_report: serde_json::Value = serde_json::from_slice(&std::fs::read(&report_path)?)?;
    assert_eq!(stdout_report, file_report);
    let preserved = std::fs::read(&report_path)?;
    let clobber = run(&[
        "--list-game-items",
        table_arg,
        "--json",
        report_path.to_str().unwrap(),
    ]);
    assert_eq!(clobber.status.code(), Some(4), "{}", text(&clobber.stderr));
    assert!(text(&clobber.stderr).contains("VPX_GAME_ITEMS_OUTPUT_ERROR"));
    assert_eq!(std::fs::read(&report_path)?, preserved);

    // Relative table paths follow VPX_TABLES_ROOT from another working dir.
    let env = [("VPX_TABLES_ROOT", tables.to_str().unwrap())];
    let relative = run_in(&elsewhere, &["--list-game-items", "Fixture.vpx"], &env);
    assert_eq!(
        relative.status.code(),
        Some(0),
        "{}",
        text(&relative.stderr)
    );
    let relative: serde_json::Value = serde_json::from_slice(&relative.stdout)?;
    assert_eq!(relative["table"], "Fixture.vpx");
    assert_eq!(relative["matched_items"], 5);

    // Invalid input exits 2; unreadable tables exit 4.
    for args in [
        vec!["--list-game-items"],
        vec!["--list-game-items", "Missing.vpx"],
        vec!["--list-game-items", table_arg, "--limit", "0"],
        vec!["--list-game-items", table_arg, "--offset", "20001"],
        vec!["--list-game-items", table_arg, "--type", " "],
        vec![
            "--list-game-items",
            table_arg,
            "--without-handlers",
            "--with-handlers",
        ],
        vec!["--list-game-items", table_arg, "--bogus"],
    ] {
        let output = run(&args);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?}: stdout={} stderr={}",
            text(&output.stdout),
            text(&output.stderr)
        );
        assert!(text(&output.stderr).contains("VPX_GAME_ITEMS_INVALID_INPUT"));
    }
    let corrupt = workspace.path().join("Corrupt.vpx");
    std::fs::write(&corrupt, b"not a compound file")?;
    let corrupt = run(&["--list-game-items", corrupt.to_str().unwrap()]);
    assert_eq!(corrupt.status.code(), Some(4), "{}", text(&corrupt.stderr));
    assert!(text(&corrupt.stderr).contains("VPX_GAME_ITEMS_EXECUTION_ERROR"));
    Ok(())
}

fn extract_and_assemble(
    dir: &Path,
    original: &Path,
    candidate_name: &str,
) -> anyhow::Result<PathBuf> {
    let extracted = dir.join("extracted");
    let extract = run(&[
        "extract",
        "-o",
        extracted.to_str().unwrap(),
        original.to_str().unwrap(),
    ]);
    assert_eq!(
        extract.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&extract.stdout),
        text(&extract.stderr)
    );
    let candidate = dir.join(candidate_name);
    let assemble = run(&[
        "assemble",
        extracted.to_str().unwrap(),
        candidate.to_str().unwrap(),
    ]);
    assert_eq!(
        assemble.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&assemble.stdout),
        text(&assemble.stderr)
    );
    Ok(candidate)
}

/// WW-13: extract -> assemble reports the expected writer normalization
/// (empty CustomInfoTags plus recomputed MAC) as stream-equivalent, with the
/// size delta and no-clobber JSON output.
#[test]
fn roundtrip_extract_assemble_classifies_writer_normalization() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let original = dir.path().join("Original.vpx");
    // A minimal writer output has no GameStg/CustomInfoTags stream, matching
    // the real VPX tables the report characterized.
    vpin::vpx::new_minimal_vpx(&original)?;
    let candidate = extract_and_assemble(dir.path(), &original, "Candidate.vpx")?;

    let report_path = dir.path().join("roundtrip.json");
    let output = run(&[
        "--verify-roundtrip",
        original.to_str().unwrap(),
        candidate.to_str().unwrap(),
        "--json",
        report_path.to_str().unwrap(),
    ]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&output.stdout),
        text(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    let file_report: serde_json::Value = serde_json::from_slice(&std::fs::read(&report_path)?)?;
    assert_eq!(report, file_report);
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["stream_equivalent"], true, "{report}");
    assert_eq!(report["exact_file_match"], false, "{report}");
    let expected_delta =
        std::fs::metadata(&candidate)?.len() as i64 - std::fs::metadata(&original)?.len() as i64;
    assert_eq!(report["size_delta_bytes"], expected_delta);
    assert_eq!(report["mac_stream_changed"], true, "{report}");
    let classifications = report["classifications"].as_array().unwrap();
    assert!(
        classifications
            .iter()
            .any(|value| value == "empty_custom_info_tags_added"),
        "{report}"
    );
    assert!(
        classifications
            .iter()
            .any(|value| value == "mac_recomputed"),
        "{report}"
    );
    let differences = report["differences"].as_array().unwrap();
    let custom = differences
        .iter()
        .find(|difference| difference["path"] == "/GameStg/CustomInfoTags")
        .expect("CustomInfoTags difference");
    assert_eq!(custom["change"], "added");
    assert_eq!(custom["classification"], "empty_custom_info_tags_added");
    assert!(custom["before"].is_null());
    assert!(custom["after"]["bytes"].as_u64().unwrap() >= 4);
    assert_eq!(report["runtime_tested"], false);

    // The alias and no-clobber behavior.
    let alias = run(&[
        "--verify-identical",
        original.to_str().unwrap(),
        candidate.to_str().unwrap(),
    ]);
    assert_eq!(alias.status.code(), Some(0), "{}", text(&alias.stderr));
    let produced: serde_json::Value = serde_json::from_slice(&alias.stdout)?;
    assert_eq!(produced["stream_equivalent"], true);

    let preserved = std::fs::read(&report_path)?;
    let clobber = run(&[
        "--verify-roundtrip",
        original.to_str().unwrap(),
        candidate.to_str().unwrap(),
        "--json",
        report_path.to_str().unwrap(),
    ]);
    assert_eq!(clobber.status.code(), Some(4), "{}", text(&clobber.stderr));
    assert!(text(&clobber.stderr).contains("VPX_ROUNDTRIP_OUTPUT_ERROR"));
    assert_eq!(std::fs::read(&report_path)?, preserved);
    Ok(())
}

/// WW-13: exact same file is byte-identical, a modified script is unexplained
/// drift (exit 3), and path/input rules follow the shared table helper.
#[test]
fn roundtrip_identical_modified_and_invalid_inputs() -> anyhow::Result<()> {
    let workspace = tempfile::tempdir()?;
    let tables = workspace.path().join("tables");
    let elsewhere = workspace.path().join("elsewhere");
    std::fs::create_dir_all(&tables)?;
    std::fs::create_dir_all(&elsewhere)?;
    let original = tables.join("Original.vpx");
    vpin::vpx::new_minimal_vpx(&original)?;

    let same = run(&[
        "--verify-roundtrip",
        original.to_str().unwrap(),
        original.to_str().unwrap(),
    ]);
    assert_eq!(same.status.code(), Some(0), "{}", text(&same.stderr));
    let same_report: serde_json::Value = serde_json::from_slice(&same.stdout)?;
    assert_eq!(same_report["exact_file_match"], true);
    assert_eq!(same_report["stream_equivalent"], true);
    assert_eq!(same_report["size_delta_bytes"], 0);
    assert_eq!(same_report["mac_stream_changed"], false);
    assert_eq!(
        same_report["classifications"],
        serde_json::json!(["exact_byte_match"])
    );
    assert!(same_report["differences"].as_array().unwrap().is_empty());

    let modified = tables.join("Modified.vpx");
    std::fs::copy(&original, &modified)?;
    let mut table = vpin::vpx::read(&modified)?;
    table.set_script("Option Explicit\r\nSub Changed()\r\nEnd Sub\r\n".to_string());
    vpin::vpx::write(&modified, &table)?;

    let changed = run(&[
        "--verify-roundtrip",
        original.to_str().unwrap(),
        modified.to_str().unwrap(),
    ]);
    assert_eq!(changed.status.code(), Some(3), "{}", text(&changed.stderr));
    let changed_report: serde_json::Value = serde_json::from_slice(&changed.stdout)?;
    assert_eq!(
        changed_report["stream_equivalent"], false,
        "{changed_report}"
    );
    let data_diff = changed_report["differences"]
        .as_array()
        .unwrap()
        .iter()
        .find(|difference| difference["path"] == "/GameStg/GameData")
        .expect("GameData difference");
    assert_eq!(data_diff["change"], "modified");
    assert_eq!(data_diff["classification"], "unexplained");
    assert!(
        changed_report["classifications"]
            .as_array()
            .unwrap()
            .iter()
            .any(|value| value == "unexplained")
    );

    let required = run(&[
        "--verify-roundtrip",
        original.to_str().unwrap(),
        modified.to_str().unwrap(),
        "--require-equivalent",
    ]);
    assert_eq!(
        required.status.code(),
        Some(3),
        "{}",
        text(&required.stderr)
    );

    // Relative paths resolve against VPX_TABLES_ROOT from another directory.
    let env = [("VPX_TABLES_ROOT", tables.to_str().unwrap())];
    let relative = run_in(
        &elsewhere,
        &["--verify-roundtrip", "Original.vpx", "Original.vpx"],
        &env,
    );
    assert_eq!(
        relative.status.code(),
        Some(0),
        "{}",
        text(&relative.stderr)
    );

    for args in [
        vec!["--verify-roundtrip"],
        vec!["--verify-roundtrip", "Missing.vpx", "AlsoMissing.vpx"],
        vec![
            "--verify-roundtrip",
            original.to_str().unwrap(),
            modified.to_str().unwrap(),
            "--bogus",
        ],
    ] {
        let output = run(&args);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?}: stdout={} stderr={}",
            text(&output.stdout),
            text(&output.stderr)
        );
        assert!(text(&output.stderr).contains("VPX_ROUNDTRIP_INVALID_INPUT"));
    }
    let not_vpx = workspace.path().join("notes.txt");
    std::fs::write(&not_vpx, b"text")?;
    let wrong_extension = run(&[
        "--verify-roundtrip",
        original.to_str().unwrap(),
        not_vpx.to_str().unwrap(),
    ]);
    assert_eq!(
        wrong_extension.status.code(),
        Some(2),
        "{}",
        text(&wrong_extension.stderr)
    );

    let corrupt = workspace.path().join("Corrupt.vpx");
    std::fs::write(&corrupt, b"not a compound file")?;
    let corrupt = run(&[
        "--verify-roundtrip",
        original.to_str().unwrap(),
        corrupt.to_str().unwrap(),
    ]);
    assert_eq!(corrupt.status.code(), Some(4), "{}", text(&corrupt.stderr));
    assert!(text(&corrupt.stderr).contains("VPX_ROUNDTRIP_EXECUTION_ERROR"));
    Ok(())
}
