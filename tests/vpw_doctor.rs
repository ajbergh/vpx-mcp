//! Phase 01: the read-only VPW doctor must identify variants by contents as
//! well as filename and must never modify a configured root. All fixtures are
//! synthetic and carry no VPW or donor content.
use anyhow::{Context, Result};
use serde_json::Value;
use std::{fs, path::Path, process::Command};
use vpin::vpx;

const PHYSICS: &str = "Sub UpdatePhysics()\r\n' nFozzy physics era settings\r\nEnd Sub\r\n";
const SOUND: &str = "Sub PlaySound()\r\n' Fleep mechanical sounds\r\nEnd Sub\r\n";

fn table(path: &Path, name: &str, script: &str) -> Result<()> {
    vpx::new_minimal_vpx(path)?;
    let mut table = vpx::read(path)?;
    table.info.table_name = Some(name.to_owned());
    table.set_script(script.to_owned());
    vpx::write(path, &table)?;
    Ok(())
}

fn doctor(resources: Option<&Path>, tables: Option<&Path>) -> Result<Value> {
    doctor_with_player(resources, tables, None)
}

fn doctor_with_player(
    resources: Option<&Path>,
    tables: Option<&Path>,
    player: Option<&Path>,
) -> Result<Value> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"));
    command.arg("--vpw-resources-doctor");
    command.env_remove("VPX_VPW_RESOURCES_ROOT");
    command.env_remove("VPX_VPW_TABLES_ROOT");
    command.env_remove("VPX_PLAYER_EXE");
    if let Some(path) = resources {
        command.env("VPX_VPW_RESOURCES_ROOT", path);
    }
    if let Some(path) = tables {
        command.env("VPX_VPW_TABLES_ROOT", path);
    }
    if let Some(path) = player {
        command.env("VPX_PLAYER_EXE", path);
    }
    let output = command.output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(serde_json::from_slice(&output.stdout)?)
}

fn find<'a>(report: &'a Value, relative_path: &str) -> &'a Value {
    report["variants"]
        .as_array()
        .expect("variants")
        .iter()
        .find(|variant| variant["relative_path"] == relative_path)
        .unwrap_or_else(|| panic!("missing variant {relative_path}: {report}"))
}

fn root_contents(root: &Path) -> Result<Vec<(String, Vec<u8>)>> {
    let mut contents = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        contents.push((
            entry.file_name().to_string_lossy().into_owned(),
            fs::read(entry.path())?,
        ));
    }
    contents.sort();
    Ok(contents)
}

#[test]
fn absent_roots_are_reported_without_failing() -> Result<()> {
    let report = doctor(None, None)?;
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["read_only"], true);
    let roots = report["roots"].as_array().context("roots")?;
    assert_eq!(roots.len(), 2);
    assert!(roots.iter().all(|root| root["status"] == "absent"
        && root["configured"] == false
        && root["code"] == "VPW_ROOT_UNSET"));
    assert_eq!(report["summary"]["tables_scanned"], 0);
    assert!(
        report["pending"]
            .as_array()
            .context("pending")?
            .iter()
            .any(|line| line.as_str().is_some_and(|l| l.contains("VPW Basic"))),
        "{report}"
    );
    Ok(())
}

#[test]
fn the_published_package_naming_classifies_the_basic_variant_as_basic() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let resources = dir.path().join("resources");
    fs::create_dir_all(&resources)?;
    let both = format!("{PHYSICS}{SOUND}");
    // The published package names its Basic starter "Basic Example Table VPW".
    table(
        &resources.join("Basic Example Table VPW 1.7.1.vpx"),
        "Basic VPW Example Table",
        &both,
    )?;
    table(
        &resources.join("Example Table VPW 1.7.vpx"),
        "VPW Example Table",
        &both,
    )?;
    table(
        &resources.join("ROM Example Table VPW 1.7.vpx"),
        "Rom Example Table VPW (Original, 2023)",
        &both,
    )?;
    let report = doctor(Some(&resources), None)?;
    let summary = &report["summary"];
    assert_eq!(summary["tables_scanned"], 3);
    assert_eq!(summary["basic"], 1, "{report}");
    assert_eq!(summary["reference"], 2, "{report}");
    let basic = find(&report, "Basic Example Table VPW 1.7.1.vpx");
    assert_eq!(basic["classification"], "basic");
    assert_eq!(basic["classified_by"], "filename_and_contents");
    assert!(
        !report["pending"]
            .as_array()
            .context("pending")?
            .iter()
            .any(|line| line.as_str().is_some_and(|l| l.contains("No VPW Basic"))),
        "{report}"
    );
    Ok(())
}

#[test]
fn controller_vbs_is_resolved_from_the_player_scripts_folder() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let resources = dir.path().join("resources");
    fs::create_dir_all(&resources)?;
    let script = format!(
        "{PHYSICS}{SOUND}Sub Table1_Init()\r\n    ExecuteGlobal GetTextFile(\"controller.vbs\")\r\nEnd Sub\r\n"
    );
    table(
        &resources.join("Basic Example Table VPW 1.7.1.vpx"),
        "Basic VPW Example Table",
        &script,
    )?;

    // Without the player the dependency stays unresolved and the doctor says
    // where controller.vbs comes from.
    let report = doctor(Some(&resources), None)?;
    assert_eq!(report["player"]["configured"], false);
    let basic = find(&report, "Basic Example Table VPW 1.7.1.vpx");
    let controller = basic["dependencies"]
        .as_array()
        .context("dependencies")?
        .iter()
        .find(|dependency| dependency["name"] == "controller.vbs")
        .context("controller.vbs dependency")?;
    assert_eq!(controller["resolved"], false);
    assert_eq!(controller["source"], "unresolved");
    assert_eq!(report["summary"]["unresolved_dependencies"], 1);
    assert!(
        report["pending"]
            .as_array()
            .context("pending")?
            .iter()
            .any(|line| line
                .as_str()
                .is_some_and(|l| l.contains("controller.vbs") && l.contains("VPX_PLAYER_EXE"))),
        "{report}"
    );

    // A configured player resolves it through <exe dir>/scripts.
    let player = dir.path().join("VPinball 10.9");
    fs::create_dir_all(player.join("scripts"))?;
    let exe = player.join("VPinballX_BGFX64.exe");
    fs::write(&exe, b"synthetic player placeholder")?;
    fs::write(
        player.join("scripts/controller.vbs"),
        b"' synthetic controller placeholder\r\n",
    )?;
    let report = doctor_with_player(Some(&resources), None, Some(&exe))?;
    assert_eq!(report["player"]["configured"], true);
    assert_eq!(report["player"]["controller_vbs_present"], true);
    assert!(
        report["player"]["controller_vbs_sha256"].is_string(),
        "{report}"
    );
    assert!(
        report["player"]["scripts_dir"]
            .as_str()
            .is_some_and(|path| path.ends_with("scripts")),
        "{report}"
    );
    let basic = find(&report, "Basic Example Table VPW 1.7.1.vpx");
    let controller = basic["dependencies"]
        .as_array()
        .context("dependencies")?
        .iter()
        .find(|dependency| dependency["name"] == "controller.vbs")
        .context("controller.vbs dependency")?;
    assert_eq!(controller["resolved"], true);
    assert_eq!(controller["source"], "player_scripts");
    assert_eq!(report["summary"]["unresolved_dependencies"], 0);
    assert!(
        !report["pending"]
            .as_array()
            .context("pending")?
            .iter()
            .any(|line| line.as_str().is_some_and(|l| l.contains("controller.vbs"))),
        "{report}"
    );

    // A player without its bundled scripts leaves the dependency unresolved but
    // the pending line names the scripts folder instead of the env variable.
    let bare = dir.path().join("bare player");
    fs::create_dir_all(&bare)?;
    let bare_exe = bare.join("VPinballX_BGFX64.exe");
    fs::write(&bare_exe, b"synthetic player placeholder")?;
    let report = doctor_with_player(Some(&resources), None, Some(&bare_exe))?;
    assert_eq!(report["player"]["configured"], true);
    assert_eq!(report["player"]["controller_vbs_present"], false);
    assert!(
        report["pending"]
            .as_array()
            .context("pending")?
            .iter()
            .any(|line| line
                .as_str()
                .is_some_and(|l| l.contains("controller.vbs") && l.contains("scripts folder"))),
        "{report}"
    );
    Ok(())
}

#[test]
fn missing_directory_is_unavailable_not_empty() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let report = doctor(Some(&dir.path().join("absent")), None)?;
    let root = &report["roots"][0];
    assert_eq!(root["status"], "absent");
    assert_eq!(root["configured"], true);
    assert_eq!(root["code"], "VPW_ROOT_UNAVAILABLE");
    Ok(())
}

#[test]
fn variants_are_classified_by_content_and_filename() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let resources = dir.path().join("resources");
    let tables = dir.path().join("tables");
    fs::create_dir_all(&resources)?;
    fs::create_dir_all(&tables)?;
    let both = format!("{PHYSICS}{SOUND}ExecuteGlobal GetTextFile(\"absent.vbs\")\r\n");
    table(&resources.join("VPW Basic.vpx"), "VPW Basic", &both)?;
    // Same content, no filename hint: contents must still identify it.
    table(
        &tables.join("vendor_renamed_starter.vpx"),
        "Vendor Starter",
        &both,
    )?;
    table(
        &resources.join("VPW Example & Resource Table.vpx"),
        "VPW Example & Resource Table",
        &both,
    )?;
    // Basic named but the Fleep module is absent.
    table(
        &resources.join("VPW Basic incomplete.vpx"),
        "VPW Basic Incomplete",
        PHYSICS,
    )?;
    table(
        &resources.join("Unrelated.vpx"),
        "Unrelated",
        "Sub A()\r\nEnd Sub\r\n",
    )?;

    let before = root_contents(&resources)?;
    let report = doctor(Some(&resources), Some(&tables))?;

    let basic = find(&report, "VPW Basic.vpx");
    assert_eq!(basic["classification"], "basic");
    assert_eq!(basic["classified_by"], "filename_and_contents");
    assert_eq!(basic["markers"]["physics"], true);
    assert_eq!(basic["markers"]["mechanical_sound"], true);
    assert_eq!(basic["readable"], true);
    assert_eq!(basic["format_version"], 1072);
    assert!(basic["sha256"].as_str().is_some_and(|h| h.len() == 64));
    assert_eq!(basic["dependencies"][0]["name"], "absent.vbs");
    assert_eq!(basic["dependencies"][0]["resolved"], false);

    let renamed = find(&report, "vendor_renamed_starter.vpx");
    assert_eq!(renamed["classification"], "basic");
    assert_eq!(renamed["classified_by"], "contents");
    assert_eq!(renamed["table_name"], "Vendor Starter");

    let reference = find(&report, "VPW Example & Resource Table.vpx");
    assert_eq!(reference["classification"], "reference");
    assert_eq!(reference["classified_by"], "filename_and_contents");

    let incomplete = find(&report, "VPW Basic incomplete.vpx");
    assert_eq!(incomplete["classification"], "incompatible");
    assert!(
        incomplete["reasons"][0]
            .as_str()
            .is_some_and(|reason| reason.contains("Fleep")),
        "{incomplete}"
    );

    assert_eq!(find(&report, "Unrelated.vpx")["classification"], "unknown");

    let summary = &report["summary"];
    assert_eq!(summary["tables_scanned"], 5);
    assert_eq!(summary["basic"], 2);
    assert_eq!(summary["reference"], 1);
    assert_eq!(summary["incompatible"], 1);
    assert_eq!(summary["unknown"], 1);
    assert_eq!(summary["unresolved_dependencies"], 3);

    for root in report["roots"].as_array().context("roots")? {
        assert_eq!(root["status"], "ok");
        assert_eq!(root["code"], "OK");
    }
    assert_eq!(before, root_contents(&resources)?, "doctor modified a root");
    Ok(())
}
