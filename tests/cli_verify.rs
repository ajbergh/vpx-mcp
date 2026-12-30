//! Regression coverage for the root `verify` / `--verify-table` CLI (OI-05).
//!
//! `verify` must not fall back to the embedded MAC-only command: structured
//! script-lint and geometry preflight findings are reported in JSON and make a
//! valid-MAC table exit 3.
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use vpin::vpx::gameitem::{GameItemEnum, dragpoint::DragPoint, wall::Wall};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_vpx-mcp")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn run(args: &[&str]) -> Output {
    Command::new(binary())
        .args(args)
        .env_remove("VPX_SCRIPT_ROOTS")
        .env_remove("VPX_TABLES_ROOT")
        .output()
        .expect("run vpx-mcp")
}

fn run_in(cwd: &Path, args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut command = Command::new(binary());
    command
        .args(args)
        .current_dir(cwd)
        .env_remove("VPX_SCRIPT_ROOTS");
    for key in ["VPX_TABLES_ROOT", "VPX_ASSETS_ROOT", "VPX_OUTPUT_ROOT"] {
        command.env_remove(key);
    }
    for (key, value) in env {
        command.env(key, value);
    }
    command.output().expect("run vpx-mcp")
}

fn json(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "stdout is not JSON: {error}\nstdout={}\nstderr={}",
            text(&output.stdout),
            text(&output.stderr)
        )
    })
}

fn table(root: &Path, name: &str, script: &str) -> anyhow::Result<PathBuf> {
    let path = root.join(name);
    vpin::vpx::new_minimal_vpx(&path)?;
    let mut vpx = vpin::vpx::read(&path)?;
    vpx.set_script(script.to_string());
    vpin::vpx::write(&path, &vpx)?;
    Ok(path)
}

const CLEAN_SCRIPT: &str = "Option Explicit\r\nSub Main()\r\nEnd Sub\r\n";
const DUPLICATE_DIM_SCRIPT: &str =
    "Option Explicit\r\nSub Main()\r\n  Dim count\r\n  Dim count\r\nEnd Sub\r\n";

#[test]
fn verify_clean_table_reports_structured_fields_and_exits_zero() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = table(dir.path(), "Clean.vpx", CLEAN_SCRIPT)?;
    let expected_sha = format!(
        "{:x}",
        <sha2::Sha256 as sha2::Digest>::digest(std::fs::read(&path)?)
    );

    for command in ["verify", "--verify-table"] {
        let output = run(&[command, "--json", path.to_str().unwrap()]);
        assert_eq!(
            output.status.code(),
            Some(0),
            "{command}: stdout={} stderr={}",
            text(&output.stdout),
            text(&output.stderr)
        );
        let report = json(&output);
        let checks = report.as_array().expect("verify JSON array");
        assert_eq!(checks.len(), 1, "{report}");
        let check = &checks[0];
        assert_eq!(check["schema_version"], 1, "{check}");
        assert_eq!(check["path"], path.to_string_lossy().as_ref(), "{check}");
        assert_eq!(check["valid"], true, "{check}");
        assert_eq!(check["mac_state"], "valid", "{check}");
        assert_eq!(check["mac_basis"], "as-stored", "{check}");
        assert_eq!(check["runtime_tested"], false, "{check}");
        assert_eq!(check["file_sha256"], expected_sha, "{check}");
        // Legacy embedded `verify --json` field remains present.
        assert_eq!(check["sha256"], check["file_sha256"], "{check}");
        assert!(check["file_bytes"].as_u64().unwrap_or(0) > 0, "{check}");
        assert!(check["mac"].is_string(), "{check}");
        assert_eq!(check["mac"], check["computed_mac"], "{check}");
        assert!(check.get("sidecar_script").is_none(), "{check}");
        assert_eq!(check["script_lint"]["available"], true, "{check}");
        assert_eq!(check["script_lint"]["findings_count"], 0, "{check}");
        assert_eq!(check["geometry_preflight"]["available"], true, "{check}");
        assert_eq!(check["geometry_preflight"]["findings_count"], 0, "{check}");
    }

    let human = run(&["verify", path.to_str().unwrap()]);
    assert_eq!(
        human.status.code(),
        Some(0),
        "stderr={}",
        text(&human.stderr)
    );
    assert_eq!(
        text(&human.stdout).trim(),
        format!("[verify] {} ok mac=valid", path.display())
    );

    // Relative paths resolve against VPX_TABLES_ROOT and keep the display path.
    let elsewhere = tempfile::tempdir()?;
    let relative = run_in(
        elsewhere.path(),
        &["--verify-table", "--json", "Clean.vpx"],
        &[("VPX_TABLES_ROOT", dir.path().to_str().unwrap())],
    );
    assert_eq!(
        relative.status.code(),
        Some(0),
        "stderr={}",
        text(&relative.stderr)
    );
    let relative_report = json(&relative);
    assert_eq!(relative_report[0]["path"], "Clean.vpx", "{relative_report}");
    assert_eq!(relative_report[0]["valid"], true, "{relative_report}");
    Ok(())
}

#[test]
fn verify_duplicate_dim_findings_exit_three_with_compile_location() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = table(dir.path(), "DuplicateDim.vpx", DUPLICATE_DIM_SCRIPT)?;

    for command in ["verify", "--verify-table"] {
        let output = run(&[command, "--json", path.to_str().unwrap()]);
        assert_eq!(
            output.status.code(),
            Some(3),
            "{command}: stdout={} stderr={}",
            text(&output.stdout),
            text(&output.stderr)
        );
        let report = json(&output);
        let check = &report[0];
        assert_eq!(check["valid"], true, "{check}");
        assert_eq!(check["mac_state"], "valid", "{check}");
        assert_eq!(check["script_lint"]["available"], true, "{check}");
        assert!(
            check["script_lint"]["findings_count"].as_u64().unwrap_or(0) >= 1,
            "{check}"
        );
        let findings = check["script_lint"]["findings"]
            .as_array()
            .expect("lint findings");
        let duplicate = findings
            .iter()
            .find(|finding| finding["rule"] == "script.duplicate-declaration")
            .unwrap_or_else(|| panic!("duplicate Dim finding missing: {check}"));
        assert_eq!(duplicate["line"], 4, "{duplicate}");
        assert_eq!(duplicate["column"], 7, "{duplicate}");
        assert_eq!(duplicate["severity"], "warning", "{duplicate}");
        assert!(
            !duplicate["message"].as_str().unwrap_or_default().is_empty(),
            "{duplicate}"
        );
    }

    let human = run(&["verify", path.to_str().unwrap()]);
    assert_eq!(human.status.code(), Some(3), "{}", text(&human.stderr));
    assert!(
        text(&human.stdout).contains("ok mac=valid"),
        "{}",
        text(&human.stdout)
    );
    let stderr = text(&human.stderr);
    assert!(stderr.contains("VPX_SCRIPT_LINT_WARNING"), "{stderr}");
    assert!(stderr.contains("script.duplicate-declaration"), "{stderr}");
    assert!(stderr.contains("line 4, column 7"), "{stderr}");
    Ok(())
}

#[test]
fn verify_geometry_defect_findings_exit_three() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("Geometry.vpx");
    vpin::vpx::new_minimal_vpx(&path)?;
    let mut vpx = vpin::vpx::read(&path)?;
    vpx.set_script(CLEAN_SCRIPT.to_string());
    let mut wall = Wall::default();
    wall.name = "TwoPointWall".to_string();
    wall.drag_points = vec![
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
    ];
    vpx.add_game_item(GameItemEnum::Wall(wall));
    vpin::vpx::write(&path, &vpx)?;

    for command in ["verify", "--verify-table"] {
        let output = run(&[command, "--json", path.to_str().unwrap()]);
        assert_eq!(
            output.status.code(),
            Some(3),
            "{command}: stdout={} stderr={}",
            text(&output.stdout),
            text(&output.stderr)
        );
        let report = json(&output);
        let check = &report[0];
        assert_eq!(check["valid"], true, "{check}");
        assert_eq!(check["mac_state"], "valid", "{check}");
        assert_eq!(check["script_lint"]["findings_count"], 0, "{check}");
        assert_eq!(check["geometry_preflight"]["available"], true, "{check}");
        assert_eq!(check["geometry_preflight"]["status"], "findings", "{check}");
        assert!(
            check["geometry_preflight"]["findings_count"]
                .as_u64()
                .unwrap_or(0)
                >= 1,
            "{check}"
        );
        let findings = check["geometry_preflight"]["findings"]
            .as_array()
            .expect("geometry findings");
        let degenerate = findings
            .iter()
            .find(|finding| finding["code"] == "wall.degenerate-two-point")
            .unwrap_or_else(|| panic!("geometry finding missing: {check}"));
        assert!(
            !degenerate["severity"]
                .as_str()
                .unwrap_or_default()
                .is_empty()
        );
        assert!(
            !degenerate["message"]
                .as_str()
                .unwrap_or_default()
                .is_empty()
        );
        assert!(!degenerate["fix"].as_str().unwrap_or_default().is_empty());
    }

    let human = run(&["verify", path.to_str().unwrap()]);
    assert_eq!(human.status.code(), Some(3), "{}", text(&human.stderr));
    let stderr = text(&human.stderr);
    assert!(
        stderr.contains("VPX_GEOMETRY_PREFLIGHT_WARNING"),
        "{stderr}"
    );
    assert!(stderr.contains("wall.degenerate-two-point"), "{stderr}");
    Ok(())
}

#[test]
fn verify_corrupt_and_missing_tables_exit_four() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let corrupt = dir.path().join("Corrupt.vpx");
    std::fs::write(&corrupt, b"not a table")?;
    let missing = dir.path().join("Missing.vpx");

    for (label, path) in [("corrupt", &corrupt), ("missing", &missing)] {
        for command in ["verify", "--verify-table"] {
            let output = run(&[command, "--json", path.to_str().unwrap()]);
            assert_eq!(
                output.status.code(),
                Some(4),
                "{label} {command}: stdout={} stderr={}",
                text(&output.stdout),
                text(&output.stderr)
            );
            let report = json(&output);
            let check = &report[0];
            assert_eq!(check["valid"], false, "{label}: {check}");
            assert_eq!(check["mac_state"], "unreadable", "{label}: {check}");
            assert!(check["error"].is_string(), "{label}: {check}");
            assert_eq!(check["path"], path.to_string_lossy().as_ref(), "{check}");
            assert_eq!(check["script_lint"]["available"], false, "{check}");
            assert_eq!(check["geometry_preflight"]["available"], false, "{check}");
            assert_eq!(check["runtime_tested"], false, "{check}");
        }

        let human = run(&["verify", path.to_str().unwrap()]);
        assert_eq!(
            human.status.code(),
            Some(4),
            "{label}: stderr={}",
            text(&human.stderr)
        );
        let stderr = text(&human.stderr);
        assert!(
            stderr.contains(&format!(
                "[verify] {} invalid mac=unreadable",
                path.display()
            )),
            "{label}: {stderr}"
        );
    }
    Ok(())
}
