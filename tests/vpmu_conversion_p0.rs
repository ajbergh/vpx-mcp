//! P0 defect coverage for the emulator-system conversion workflow
//! (`docs/VPMU_CONVERSION_WORKFLOW.md`, D1–D6).
//!
//! Every fixture is a generated table; no proprietary asset is used. The tests
//! run the built `vpx-mcp` executable, so they cover the embedded VPXTool
//! surface an agent reaches by default.
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_vpx-mcp")
}

const VPMU_SCRIPT: &str = "Option Explicit\r\n\
Dim Controller\r\n\
Const cGameName = \"acdr_087h\"\r\n\
Sub Main()\r\n\
  Set Controller = CreateObject(\"VPMU.Controller\")\r\n\
  Controller.GameName = cGameName\r\n\
End Sub\r\n";

const SAM_SCRIPT: &str = "Option Explicit\r\n\
Dim Controller\r\n\
Const cGameName = \"t1_170h\"\r\n\
Sub Main()\r\n\
  LoadVPM \"01560000\", \"SAMDMD.VBS\", \"33.13\"\r\n\
End Sub\r\n";

const NO_ROM_SCRIPT: &str = "Option Explicit\r\nSub Main()\r\nEnd Sub\r\n";

/// Rewrites the `CODE` length field of a generated table. A `delta` of -1 leaves
/// the last script byte after the string, the anomaly Visual Pinball still
/// opens.
fn rewrite_code_length(path: &Path, delta: i64) -> anyhow::Result<()> {
    let mut compound = cfb::open_rw(path)?;
    let mut stream = compound.open_stream("GameStg/GameData")?;
    let mut data = Vec::new();
    std::io::Read::read_to_end(&mut stream, &mut data)?;
    let mut offset = 0usize;
    let mut patched = false;
    while offset + 8 <= data.len() {
        let size = u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap()) as usize;
        if &data[offset + 4..offset + 8] == b"CODE" {
            let start = offset + 8;
            let declared = u32::from_le_bytes(data[start..start + 4].try_into().unwrap());
            let updated = (declared as i64 + delta) as u32;
            data[start..start + 4].copy_from_slice(&updated.to_le_bytes());
            patched = true;
            break;
        }
        offset += 4 + size;
    }
    anyhow::ensure!(patched, "generated table has no CODE record");
    std::io::Seek::seek(&mut stream, std::io::SeekFrom::Start(0))?;
    std::io::Write::write_all(&mut stream, &data)?;
    std::io::Write::flush(&mut stream)?;
    drop(stream);
    compound.flush()?;
    Ok(())
}

/// A generated table with the given script. `delta` != 0 rewrites the CODE
/// length field, which is how the D1 anomaly is produced.
fn table(name: &str, script: &str, delta: i64) -> anyhow::Result<PathBuf> {
    let dir = tempfile::tempdir()?;
    let path = dir.keep().join(name);
    vpin::vpx::new_minimal_vpx(&path)?;
    let mut vpx = vpin::vpx::read(&path)?;
    vpx.set_script(script.to_owned());
    vpin::vpx::write(&path, &vpx)?;
    if delta != 0 {
        rewrite_code_length(&path, delta)?;
    }
    Ok(path)
}

fn run(args: &[&str]) -> Output {
    Command::new(binary())
        .args(args)
        .output()
        .expect("run vpx-mcp")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// D1: a table whose CODE length is one byte short still extracts its script,
/// reports the anomaly and leaves the table untouched.
#[test]
fn extractvbs_reads_a_short_code_length_with_a_warning() -> anyhow::Result<()> {
    let path = table("Anomaly.vpx", VPMU_SCRIPT, -1)?;
    let before = std::fs::read(&path)?;
    let vbs = path.with_extension("vbs");
    let output = run(&[
        "extractvbs",
        "-f",
        path.to_str().unwrap(),
        vbs.to_str().unwrap(),
    ]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert!(text(&output.stderr).contains("VPX_GAMEDATA_WARNING: gamedata.code-length-residual"));
    assert_eq!(std::fs::read_to_string(&vbs)?, VPMU_SCRIPT);
    assert_eq!(std::fs::read(&path)?, before, "the table is not modified");
    Ok(())
}

/// D1: the strict reader still fails a table whose string is really truncated.
#[test]
fn a_truncated_code_string_is_still_an_error() -> anyhow::Result<()> {
    let path = table("Truncated.vpx", VPMU_SCRIPT, 99)?;
    let output = run(&["script", "show", path.to_str().unwrap()]);
    assert!(!output.status.success());
    assert!(!text(&output.stderr).contains("VPX_GAMEDATA_WARNING"));
    Ok(())
}

/// D1: `ls` and `script show` open the anomalous table.
#[test]
fn the_container_and_script_are_readable_for_the_anomaly() -> anyhow::Result<()> {
    let path = table("Anomaly.vpx", VPMU_SCRIPT, -1)?;
    let listed = run(&["ls", path.to_str().unwrap()]);
    assert!(listed.status.success(), "{}", text(&listed.stderr));
    assert!(
        text(&listed.stdout).contains("gamedata.json"),
        "{}",
        text(&listed.stdout)
    );
    let shown = run(&["script", "show", path.to_str().unwrap()]);
    assert!(shown.status.success(), "{}", text(&shown.stderr));
    // `script show` prints the script followed by one newline.
    assert_eq!(text(&shown.stdout), format!("{VPMU_SCRIPT}\n"));
    assert!(text(&shown.stderr).contains("gamedata.code-length-residual"));
    Ok(())
}

/// D3: `verify` prints one verdict line and exits 0 for a good table.
#[test]
fn verify_prints_a_verdict_line_for_a_valid_table() -> anyhow::Result<()> {
    let path = table("Canonical.vpx", VPMU_SCRIPT, 0)?;
    let output = run(&["verify", path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(
        text(&output.stdout).trim(),
        format!("[verify] {} ok mac=valid", path.display())
    );
    Ok(())
}

/// D1 + D3: the anomalous table verifies with the residual named as the basis.
#[test]
fn verify_accepts_the_anomalous_table_with_one_warning() -> anyhow::Result<()> {
    let path = table("Anomaly.vpx", VPMU_SCRIPT, -1)?;
    let output = run(&["--verify-table", path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let stdout = text(&output.stdout);
    assert!(stdout.contains("ok mac=valid"), "{stdout}");
    assert!(
        stdout.contains("basis=code-length-residual-included"),
        "{stdout}"
    );
    assert_eq!(
        text(&output.stderr)
            .lines()
            .filter(|line| line.starts_with("VPX_GAMEDATA_WARNING"))
            .count(),
        1
    );
    let json = run(&["verify", "--json", path.to_str().unwrap()]);
    let report: serde_json::Value = serde_json::from_slice(&json.stdout)?;
    assert_eq!(report[0]["valid"], true);
    assert_eq!(
        report[0]["warnings"][0]["code"],
        "gamedata.code-length-residual"
    );
    assert_eq!(report[0]["warnings"][0]["residual"], 1);
    Ok(())
}

/// FR-07: verify reports a sidecar script beside the table in JSON and warns
/// in its text output without changing the MAC exit code.
#[test]
fn verify_reports_a_sidecar_script_beside_the_table() -> anyhow::Result<()> {
    let path = table("Shadowed.vpx", VPMU_SCRIPT, 0)?;
    let sidecar = path.with_extension("vbs");
    std::fs::write(&sidecar, b"Option Explicit\r\n")?;

    let json = run(&["verify", "--json", path.to_str().unwrap()]);
    assert_eq!(json.status.code(), Some(0), "{}", text(&json.stderr));
    let report: serde_json::Value = serde_json::from_slice(&json.stdout)?;
    assert_eq!(report[0]["valid"], true);
    assert_eq!(report[0]["sidecar_script"]["file"], "Shadowed.vbs");
    assert_eq!(report[0]["sidecar_script"]["bytes"], 17);
    let digest = report[0]["sidecar_script"]["sha256"]
        .as_str()
        .expect("sidecar digest");
    assert_eq!(digest.len(), 64);

    let wrapper_json = run(&["--verify-table", "--json", path.to_str().unwrap()]);
    assert_eq!(
        wrapper_json.status.code(),
        Some(0),
        "{}",
        text(&wrapper_json.stderr)
    );
    let wrapper_report: serde_json::Value = serde_json::from_slice(&wrapper_json.stdout)?;
    assert_eq!(wrapper_report[0]["sidecar_script"]["file"], "Shadowed.vbs");

    let text_run = run(&["--verify-table", path.to_str().unwrap()]);
    assert_eq!(
        text_run.status.code(),
        Some(0),
        "{}",
        text(&text_run.stderr)
    );
    assert!(text(&text_run.stdout).contains("ok mac=valid"));
    let stderr = text(&text_run.stderr);
    assert!(stderr.contains("VPX_SIDECAR_SCRIPT_WARNING"), "{stderr}");
    assert!(stderr.contains("Shadowed.vbs"), "{stderr}");

    std::fs::remove_file(&sidecar)?;
    let clean = run(&["verify", "--json", path.to_str().unwrap()]);
    let clean: serde_json::Value = serde_json::from_slice(&clean.stdout)?;
    assert!(clean[0].get("sidecar_script").is_none(), "{clean}");
    Ok(())
}

/// FR-07: importvbs warns when the sidecar it read from remains beside the table.
#[test]
fn importvbs_warns_when_the_sidecar_remains_beside_the_table() -> anyhow::Result<()> {
    let path = table("Imported.vpx", NO_ROM_SCRIPT, 0)?;
    let sidecar = path.with_extension("vbs");
    let script = "Option Explicit\r\nSub Imported()\r\nEnd Sub\r\n";
    std::fs::write(&sidecar, script)?;
    let output = run(&["importvbs", path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert!(text(&output.stdout).contains("IMPORTED"));
    let stderr = text(&output.stderr);
    assert!(stderr.contains("VPX_IMPORTVBS_WARNING"), "{stderr}");
    assert!(stderr.contains("VPX_SIDECAR_SCRIPT_WARNING"), "{stderr}");
    assert!(stderr.contains("Imported.vbs"), "{stderr}");
    Ok(())
}

/// FR-07: `--script-replace apply` reports the remaining sidecar in its JSON
/// receipt and on stderr, without changing the exit code.
#[test]
fn script_replace_apply_reports_a_remaining_sidecar_script() -> anyhow::Result<()> {
    let workspace = tempfile::tempdir()?;
    let tables = workspace.path().join("tables");
    let output = workspace.path().join("output");
    let assets = workspace.path().join("assets");
    std::fs::create_dir_all(&tables)?;
    std::fs::create_dir_all(&output)?;
    std::fs::create_dir_all(&assets)?;
    let table = tables.join("Replace.vpx");
    vpin::vpx::new_minimal_vpx(&table)?;
    let mut vpx = vpin::vpx::read(&table)?;
    vpx.set_script(NO_ROM_SCRIPT.to_string());
    vpin::vpx::write(&table, &vpx)?;
    let script = "Option Explicit\r\nSub Replaced()\r\nEnd Sub\r\n";
    std::fs::write(assets.join("new.vbs"), script)?;
    std::fs::write(tables.join("Replace.vbs"), b"Option Explicit\r\n")?;

    let plan_path = workspace.path().join("plan.json");
    let plan = Command::new(binary())
        .args([
            "--script-replace",
            "plan",
            "--table",
            table.to_str().unwrap(),
            "--vbs",
            "new.vbs",
            "--json",
            plan_path.to_str().unwrap(),
        ])
        .env("VPX_TABLES_ROOT", &tables)
        .env("VPX_ASSETS_ROOT", &assets)
        .output()?;
    assert_eq!(plan.status.code(), Some(0), "{}", text(&plan.stderr));

    let applied = Command::new(binary())
        .args([
            "--script-replace",
            "apply",
            "--table",
            table.to_str().unwrap(),
            "--plan",
            plan_path.to_str().unwrap(),
            "--approve",
        ])
        .env("VPX_TABLES_ROOT", &tables)
        .env("VPX_OUTPUT_ROOT", &output)
        .env("VPX_ASSETS_ROOT", &assets)
        .env("VPX_ENABLE_WRITES", "1")
        .output()?;
    assert_eq!(
        applied.status.code(),
        Some(4),
        "the legacy VPX_ENABLE_WRITES gate alone must not authorise source writes: {}",
        text(&applied.stderr)
    );
    assert!(
        text(&applied.stderr).contains("Source writes disabled"),
        "{}",
        text(&applied.stderr)
    );

    let applied = Command::new(binary())
        .args([
            "--script-replace",
            "apply",
            "--table",
            table.to_str().unwrap(),
            "--plan",
            plan_path.to_str().unwrap(),
            "--approve",
        ])
        .env("VPX_TABLES_ROOT", &tables)
        .env("VPX_OUTPUT_ROOT", &output)
        .env("VPX_ASSETS_ROOT", &assets)
        .env("VPX_ENABLE_MCP_WRITES", "1")
        .env("VPX_ENABLE_SOURCE_WRITES", "1")
        .output()?;
    assert_eq!(applied.status.code(), Some(0), "{}", text(&applied.stderr));
    let report: serde_json::Value = serde_json::from_slice(&applied.stdout)?;
    assert_eq!(report["source_replaced"], true, "{report}");
    assert_eq!(report["sidecar_script"]["file"], "Replace.vbs", "{report}");
    assert_eq!(report["sidecar_script"]["bytes"], 17, "{report}");
    let stderr = text(&applied.stderr);
    assert!(stderr.contains("VPX_SIDECAR_SCRIPT_WARNING"), "{stderr}");
    assert!(stderr.contains("Replace.vbs"), "{stderr}");
    Ok(())
}

/// Overwrites one script byte inside the container without refreshing the MAC.
fn tamper_with_script(path: &Path) -> anyhow::Result<()> {
    let mut compound = cfb::open_rw(path)?;
    let mut stream = compound.open_stream("GameStg/GameData")?;
    let mut data = Vec::new();
    std::io::Read::read_to_end(&mut stream, &mut data)?;
    let mut offset = 0usize;
    while offset + 8 <= data.len() {
        let size = u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap()) as usize;
        if &data[offset + 4..offset + 8] == b"CODE" {
            let start = offset + 8;
            let declared = u32::from_le_bytes(data[start..start + 4].try_into().unwrap()) as usize;
            data[start + 4 + declared - 2] = b'X';
            break;
        }
        offset += 4 + size;
    }
    std::io::Seek::seek(&mut stream, std::io::SeekFrom::Start(0))?;
    std::io::Write::write_all(&mut stream, &data)?;
    std::io::Write::flush(&mut stream)?;
    drop(stream);
    compound.flush()?;
    Ok(())
}

/// D3: an unreadable table exits 4, a table with a MAC finding exits 3.
#[test]
fn verify_exit_codes_distinguish_findings_from_unreadable() -> anyhow::Result<()> {
    let missing = run(&["verify", "Missing.vpx"]);
    assert_eq!(missing.status.code(), Some(4));
    assert!(text(&missing.stderr).contains("Missing.vpx"));

    let path = table("Stale.vpx", VPMU_SCRIPT, 0)?;
    tamper_with_script(&path)?;
    let stale = run(&["verify", path.to_str().unwrap()]);
    assert_eq!(stale.status.code(), Some(3), "{}", text(&stale.stderr));
    assert!(text(&stale.stderr).contains("invalid mac=invalid"));
    Ok(())
}

/// D2: the ROM name is reported for a VPMU table and names its controller.
#[test]
fn romname_reports_the_rom_and_controller_for_every_controller() -> anyhow::Result<()> {
    let vpmu = table("Vpmu.vpx", VPMU_SCRIPT, 0)?;
    let output = run(&["romname", vpmu.to_str().unwrap()]);
    assert_eq!(text(&output.stdout).trim(), "acdr_087h");
    let json = run(&["romname", "--json", vpmu.to_str().unwrap()]);
    let info: serde_json::Value = serde_json::from_slice(&json.stdout)?;
    assert_eq!(info["rom"], "acdr_087h");
    assert_eq!(info["source"], "cGameName");
    assert_eq!(info["controller"], "vpmu");
    assert_eq!(info["pinmame"], false);

    let sam = table("Sam.vpx", SAM_SCRIPT, 0)?;
    let json = run(&["romname", "--json", sam.to_str().unwrap()]);
    let info: serde_json::Value = serde_json::from_slice(&json.stdout)?;
    assert_eq!(info["rom"], "t1_170h");
    assert_eq!(info["controller"], "pinmame");
    assert_eq!(info["pinmame"], true);

    let none = table("NoRom.vpx", NO_ROM_SCRIPT, 0)?;
    let output = run(&["romname", none.to_str().unwrap()]);
    assert!(output.status.success());
    assert!(text(&output.stdout).trim().is_empty());
    let json = run(&["romname", "--json", none.to_str().unwrap()]);
    let info: serde_json::Value = serde_json::from_slice(&json.stdout)?;
    assert!(info["rom"].is_null());
    Ok(())
}

/// D1 + D2 together: the anomalous table still answers `romname`.
#[test]
fn romname_reads_the_anomalous_table() -> anyhow::Result<()> {
    let path = table("Anomaly.vpx", VPMU_SCRIPT, -1)?;
    let output = run(&["romname", path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout).trim(), "acdr_087h");
    Ok(())
}

/// D4: without a terminal `extract` refuses an existing output folder with
/// exit 2 instead of waiting for an answer.
#[test]
fn extract_refuses_an_existing_output_folder_without_a_terminal() -> anyhow::Result<()> {
    let path = table("Anomaly.vpx", VPMU_SCRIPT, 0)?;
    let out = path.with_extension("extracted");
    std::fs::create_dir_all(&out)?;
    let output = Command::new(binary())
        .args([
            "extract",
            "-o",
            out.to_str().unwrap(),
            path.to_str().unwrap(),
        ])
        .output()?;
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
    assert!(text(&output.stderr).contains("output directory exists; pass --force to overwrite"));
    let forced = Command::new(binary())
        .args([
            "extract",
            "-f",
            "-o",
            out.to_str().unwrap(),
            path.to_str().unwrap(),
        ])
        .output()?;
    assert!(forced.status.success(), "{}", text(&forced.stderr));
    Ok(())
}

/// D6: `--help` and `help` start with the vpx-mcp header and still list the
/// embedded VPXTool commands; `help <command>` stays upstream.
#[test]
fn help_names_the_three_surfaces_before_the_vpxtool_commands() {
    for flag in ["--help", "help"] {
        let output = run(&[flag]);
        let stdout = text(&output.stdout);
        assert!(stdout.starts_with("vpx-mcp "), "{flag}: {stdout}");
        assert!(stdout.contains("three surfaces"), "{flag}");
        assert!(stdout.contains("--capabilities"), "{flag}");
        assert!(stdout.contains("docs/CLI_REFERENCE.md"), "{flag}: {stdout}");
        assert!(stdout.contains("--capabilities --json"), "{flag}: {stdout}");
        assert!(
            stdout.contains("https://github.com/ajbergh/vpx-mcp"),
            "{flag}: {stdout}"
        );
        for variable in [
            "VPX_ENABLE_MCP_WRITES",
            "VPX_ENABLE_SOURCE_WRITES",
            "VPX_ENABLE_WRITES",
            "VPX_ENABLE_PROJECT_WRITES",
        ] {
            assert!(
                stdout.contains(variable),
                "{flag} lacks {variable}: {stdout}"
            );
        }
        assert!(stdout.contains("ungated"), "{flag}: {stdout}");
        assert!(stdout.contains("importvbs"), "{flag}: {stdout}");
        assert!(stdout.contains("Usage:"), "{flag}");
    }
    let command = run(&["help", "verify"]);
    let stdout = text(&command.stdout);
    assert!(stdout.contains("Usage:"), "{stdout}");
    assert!(!stdout.starts_with("vpx-mcp "), "{stdout}");
}

/// C8 groundwork: `--capabilities` lists the surfaces and the task table.
#[test]
fn capabilities_lists_surfaces_tasks_and_write_gates() -> anyhow::Result<()> {
    let output = run(&["--capabilities"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    let stdout = text(&output.stdout);
    assert!(stdout.contains("Surfaces of this executable"));
    assert!(stdout.contains("Task -> surface"));
    assert!(stdout.contains("VPX_ENABLE_MCP_WRITES"));
    assert!(stdout.contains("VPX_ENABLE_SOURCE_WRITES"));
    assert!(stdout.contains("VPX_ENABLE_WRITES"));
    assert!(stdout.contains("VPX_ENABLE_PROJECT_WRITES"));
    assert!(stdout.contains("ungated"));
    assert!(stdout.contains("importvbs"));
    let json = run(&["--capabilities", "--json"]);
    let data: serde_json::Value = serde_json::from_slice(&json.stdout)?;
    assert_eq!(data["surfaces"].as_array().map(|a| a.len()), Some(3));
    let gates = data["write_gates"].as_array().expect("write gates");
    assert_eq!(gates.len(), 4, "{gates:?}");
    let variables: Vec<&str> = gates
        .iter()
        .map(|gate| gate["variable"].as_str().expect("gate variable"))
        .collect();
    assert_eq!(
        variables,
        [
            "VPX_ENABLE_MCP_WRITES",
            "VPX_ENABLE_SOURCE_WRITES",
            "VPX_ENABLE_WRITES",
            "VPX_ENABLE_PROJECT_WRITES",
        ]
    );
    for gate in gates {
        assert!(!gate["surface"].as_str().unwrap_or_default().is_empty());
        assert!(!gate["scope"].as_str().unwrap_or_default().is_empty());
        assert!(gate["invocation"].is_string());
        assert!(gate["meaning"].is_string());
    }
    let mcp_gate = gates
        .iter()
        .find(|gate| gate["variable"] == "VPX_ENABLE_MCP_WRITES")
        .expect("MCP write gate");
    assert!(
        mcp_gate["pairs_with"]
            .as_array()
            .expect("pairing")
            .iter()
            .any(|value| value == "VPX_ENABLE_SOURCE_WRITES")
    );
    assert_eq!(data["embedded_vpxtool_ungated"], true);
    assert!(
        data["embedded_vpxtool_note"]
            .as_str()
            .unwrap_or_default()
            .contains("ungated")
    );
    let tools = data["mcp_tools"].as_array().expect("tool list");
    assert!(tools.iter().any(|name| name == "vpx_get_script"));
    for task in data["tasks"].as_array().expect("tasks") {
        assert_eq!(
            task["missing_mcp_tools"].as_array().map(|a| a.len()),
            Some(0),
            "{task}"
        );
    }
    Ok(())
}

/// FR-08: `importvbs` prints the script byte count and SHA-256 read back from
/// the table after writing, keeps the warning, and `--dry-run` reports the
/// same values for the script it would import without touching the table.
#[test]
fn importvbs_reports_the_readback_script_size_and_sha256() -> anyhow::Result<()> {
    let path = table("Import.vpx", NO_ROM_SCRIPT, 0)?;
    let vbs = path.with_extension("vbs");
    let script = "Option Explicit\r\n' imported script\r\nSub Main()\r\nEnd Sub\r\n";
    std::fs::write(&vbs, script)?;
    let expected_sha = format!("{:x}", Sha256::digest(script.as_bytes()));
    let expected = format!(
        "IMPORTED {} script_bytes={} script_sha256={}",
        vbs.display(),
        script.len(),
        expected_sha
    );

    let before = std::fs::read(&path)?;
    let dry = run(&["importvbs", "--dry-run", path.to_str().unwrap()]);
    assert!(dry.status.success(), "{}", text(&dry.stderr));
    assert_eq!(std::fs::read(&path)?, before, "dry-run changes nothing");
    let dry_stdout = text(&dry.stdout);
    assert!(
        dry_stdout.contains(&format!(
            "({} bytes, sha256={})",
            script.len(),
            expected_sha
        )),
        "{dry_stdout}"
    );
    assert!(dry_stdout.contains("nothing written"), "{dry_stdout}");

    let imported = run(&["importvbs", path.to_str().unwrap()]);
    assert!(imported.status.success(), "{}", text(&imported.stderr));
    assert!(
        text(&imported.stderr).contains("VPX_IMPORTVBS_WARNING"),
        "{}",
        text(&imported.stderr)
    );
    assert!(
        text(&imported.stdout).contains(&expected),
        "{}",
        text(&imported.stdout)
    );

    // An explicit second script file is imported instead of the sidecar.
    let explicit_table = table("ExplicitImport.vpx", NO_ROM_SCRIPT, 0)?;
    let sidecar = explicit_table.with_extension("vbs");
    std::fs::write(&sidecar, "' sidecar content\r\n")?;
    let other = explicit_table.with_file_name("other-script.vbs");
    let other_script = "Option Explicit\r\n' explicit content\r\nSub Main()\r\nEnd Sub\r\n";
    std::fs::write(&other, other_script)?;
    let before_explicit = std::fs::read(&explicit_table)?;
    let dry_explicit = run(&[
        "importvbs",
        "--dry-run",
        explicit_table.to_str().unwrap(),
        other.to_str().unwrap(),
    ]);
    assert!(
        dry_explicit.status.success(),
        "{}",
        text(&dry_explicit.stderr)
    );
    assert!(
        text(&dry_explicit.stdout).contains(&format!(
            "({} bytes, sha256={:x})",
            other_script.len(),
            Sha256::digest(other_script.as_bytes())
        )),
        "{}",
        text(&dry_explicit.stdout)
    );
    assert_eq!(std::fs::read(&explicit_table)?, before_explicit);
    let imported_explicit = run(&[
        "importvbs",
        explicit_table.to_str().unwrap(),
        other.to_str().unwrap(),
    ]);
    assert!(
        imported_explicit.status.success(),
        "{}",
        text(&imported_explicit.stderr)
    );
    let imported_script = vpin::vpx::read(&explicit_table)?.gamedata.code.string;
    assert_eq!(imported_script, other_script);
    Ok(())
}

/// FR-10: without `-o`, `extract` warns with the resolved next-to-table
/// directory and mentions `-o`; an explicit `-o` does not emit that warning.
#[test]
fn extract_warns_with_the_resolved_default_directory() -> anyhow::Result<()> {
    let path = table("DefaultDir.vpx", VPMU_SCRIPT, 0)?;
    let default_dir = path.with_extension("");
    let output = run(&["extract", path.to_str().unwrap()]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    let stderr = text(&output.stderr);
    assert!(stderr.contains("VPX_EXTRACT_DEFAULT_DIR"), "{stderr}");
    assert!(
        stderr.contains(&default_dir.display().to_string()),
        "{stderr}"
    );
    assert!(stderr.contains("-o"), "{stderr}");
    assert!(default_dir.join("gamedata.json").exists());

    let custom = path.parent().unwrap().join("custom-out");
    let explicit = run(&[
        "extract",
        "-o",
        custom.to_str().unwrap(),
        path.to_str().unwrap(),
    ]);
    assert!(explicit.status.success(), "{}", text(&explicit.stderr));
    assert!(
        !text(&explicit.stderr).contains("VPX_EXTRACT_DEFAULT_DIR"),
        "{}",
        text(&explicit.stderr)
    );
    assert!(custom.join("gamedata.json").exists());
    Ok(())
}

/// FR-15: `ls` help explains that it lists the container layout, not a dump.
#[test]
fn ls_help_lists_the_container_layout_not_a_dump() {
    for args in [["help", "ls"], ["ls", "--help"]] {
        let output = run(&args);
        let stdout = text(&output.stdout);
        assert!(output.status.success(), "{}", text(&output.stderr));
        assert!(stdout.contains("container layout"), "{stdout}");
        assert!(stdout.contains("not a dump"), "{stdout}");
        assert!(stdout.contains("extract --only"), "{stdout}");
        assert!(stdout.contains("table file stem"), "{stdout}");
        assert!(stdout.contains("without the table-stem prefix"), "{stdout}");
    }
}

/// NU-11: extractvbs refuses a non-interactive default sidecar write unless
/// --allow-sidecar or an explicit output path is given, and warns when writing
/// the sidecar.
#[test]
fn extractvbs_requires_explicit_output_or_allow_sidecar_non_interactively() -> anyhow::Result<()> {
    let path = table("Sidecar.vpx", VPMU_SCRIPT, 0)?;
    let sidecar = path.with_extension("vbs");
    let refused = run(&["extractvbs", path.to_str().unwrap()]);
    assert_eq!(refused.status.code(), Some(2), "{}", text(&refused.stderr));
    assert!(
        text(&refused.stderr).contains("VPX_EXTRACTVBS_SIDECAR_REFUSED"),
        "{}",
        text(&refused.stderr)
    );
    assert!(!sidecar.exists(), "refusal must not create the sidecar");

    let allowed = run(&["extractvbs", "--allow-sidecar", path.to_str().unwrap()]);
    assert_eq!(allowed.status.code(), Some(0), "{}", text(&allowed.stderr));
    assert_eq!(std::fs::read_to_string(&sidecar)?, VPMU_SCRIPT);
    assert!(
        text(&allowed.stderr).contains("VPX_EXTRACTVBS_SIDECAR_WARNING"),
        "{}",
        text(&allowed.stderr)
    );
    std::fs::remove_file(&sidecar)?;

    let outdir = path.parent().unwrap().join("extracted");
    std::fs::create_dir_all(&outdir)?;
    let explicit = run(&[
        "extractvbs",
        "-o",
        outdir.to_str().unwrap(),
        path.to_str().unwrap(),
    ]);
    assert_eq!(
        explicit.status.code(),
        Some(0),
        "{}",
        text(&explicit.stderr)
    );
    assert!(outdir.join("Sidecar.vbs").is_file());
    assert!(!text(&explicit.stderr).contains("VPX_EXTRACTVBS_SIDECAR_REFUSED"));
    Ok(())
}
