//! Coverage for `--tasks` and `--doctor-table` discoverability commands.
use serde_json::Value;
use std::process::Command;

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_vpx-mcp")
}

#[test]
fn tasks_lists_cli_and_mcp_recipes() {
    let output = Command::new(binary())
        .arg("--tasks")
        .env_remove("VPX_TABLES_ROOT")
        .output()
        .expect("run --tasks");
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("verify structure and MAC"), "{stdout}");
    assert!(stdout.contains("CLI:"), "{stdout}");

    let json = Command::new(binary())
        .args(["--tasks", "--json"])
        .env_remove("VPX_TABLES_ROOT")
        .output()
        .expect("run --tasks --json");
    assert_eq!(json.status.code(), Some(0));
    let value: Value = serde_json::from_slice(&json.stdout).expect("tasks JSON");
    assert!(
        value["tasks"]
            .as_array()
            .is_some_and(|tasks| !tasks.is_empty())
    );
}

#[test]
fn doctor_table_reports_sidecars_and_controller() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("Doctor.vpx");
    vpin::vpx::new_minimal_vpx(&path)?;
    let mut vpx = vpin::vpx::read(&path)?;
    vpx.set_script(
        "Option Explicit\r\nConst cGameName = \"acdr_087h\"\r\nSub Main()\r\n  Controller.GameName = cGameName\r\nEnd Sub\r\n"
            .to_string(),
    );
    vpin::vpx::write(&path, &vpx)?;

    let output = Command::new(binary())
        .args(["--doctor-table", path.to_str().unwrap()])
        .output()?;
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["table"], path.to_string_lossy().as_ref());
    assert_eq!(report["runtime_tested"], false);
    assert_eq!(report["controller"]["rom"]["name"], "acdr_087h");
    assert!(report["sidecars"].is_object());
    let findings = report["findings"].as_array().expect("findings");
    assert!(
        findings
            .iter()
            .any(|finding| finding["code"] == "nix-sidecar-missing"),
        "{report}"
    );

    let missing = Command::new(binary())
        .args(["--doctor-table", "Missing.vpx"])
        .env_remove("VPX_TABLES_ROOT")
        .output()?;
    assert_eq!(missing.status.code(), Some(2));
    Ok(())
}
