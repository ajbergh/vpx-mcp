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

/// Reviewer regression: verbose flags around `verify` stay on the root
/// structured path (including compile findings and exit 3), and help flags
/// show help instead of being treated as table paths.
#[test]
fn verify_accepts_verbose_and_help_flags() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = table(dir.path(), "VerboseDuplicate.vpx", DUPLICATE_DIM_SCRIPT)?;
    let path_arg = path.to_str().unwrap();

    let cases: Vec<Vec<&str>> = vec![
        vec!["--verbose", "verify", "--json", path_arg],
        vec!["-v", "verify", "--json", path_arg],
        vec!["verify", "--verbose", "--json", path_arg],
        vec!["verify", "-v", "--json", path_arg],
        vec!["--verbose", "--verify-table", "--json", path_arg],
        vec!["--verify-table", "-v", "--json", path_arg],
    ];
    for args in cases {
        let output = run(&args);
        assert_eq!(
            output.status.code(),
            Some(3),
            "args={args:?}: stdout={} stderr={}",
            text(&output.stdout),
            text(&output.stderr)
        );
        let report = json(&output);
        let check = &report[0];
        assert_eq!(check["valid"], true, "args={args:?}: {check}");
        assert_eq!(check["mac_state"], "valid", "args={args:?}: {check}");
        assert_eq!(
            check["script_lint"]["available"], true,
            "args={args:?}: {check}"
        );
        assert!(
            check["script_lint"]["findings"]
                .as_array()
                .is_some_and(|findings| findings
                    .iter()
                    .any(|finding| finding["rule"] == "script.duplicate-declaration")),
            "args={args:?}: {check}"
        );
    }

    for args in [
        vec!["verify", "--help"],
        vec!["verify", "-h"],
        vec!["--verify-table", "--help"],
        vec!["--verify-table", "-h"],
        vec!["--verbose", "verify", "--help"],
        vec!["verify", "--verbose", "-h"],
    ] {
        let output = run(&args);
        assert_eq!(
            output.status.code(),
            Some(0),
            "args={args:?}: stdout={} stderr={}",
            text(&output.stdout),
            text(&output.stderr)
        );
        assert!(
            text(&output.stdout).contains("Usage:"),
            "args={args:?}: {}",
            text(&output.stdout)
        );
    }
    Ok(())
}

/// Reviewer regression: verify argument errors use documented exit code 2.
#[test]
fn verify_argument_errors_exit_two() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = table(dir.path(), "Args.vpx", CLEAN_SCRIPT)?;
    let path_arg = path.to_str().unwrap();

    for args in [
        vec!["verify"],
        vec!["verify", "-v"],
        vec!["verify", "--bogus", path_arg],
        vec!["--verify-table"],
        vec!["--verify-table", "--bogus", path_arg],
        vec!["verify", "--"],
        vec!["--verify-table", "--"],
    ] {
        let output = run(&args);
        assert_eq!(
            output.status.code(),
            Some(2),
            "args={args:?}: stdout={} stderr={}",
            text(&output.stdout),
            text(&output.stderr)
        );
        assert!(!text(&output.stderr).is_empty(), "args={args:?}");
    }
    Ok(())
}

/// Reviewer regression: `--` ends option parsing so dash-prefixed table names
/// (including `--help` and `-h`) are verified as paths, not flags/help.
#[test]
fn verify_option_terminator_treats_dash_paths_as_tables() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    for name in ["-foo.vpx", "--help", "-h"] {
        table(dir.path(), name, CLEAN_SCRIPT)?;
    }

    for args in [
        vec!["verify", "--", "-foo.vpx"],
        vec!["--verify-table", "--", "-foo.vpx"],
        vec!["verify", "--", "--help"],
        vec!["verify", "--", "-h"],
        vec!["--verify-table", "--", "--help"],
    ] {
        let output = run_in(dir.path(), &args, &[]);
        assert_eq!(
            output.status.code(),
            Some(0),
            "args={args:?}: stdout={} stderr={}",
            text(&output.stdout),
            text(&output.stderr)
        );
        let stdout = text(&output.stdout);
        assert!(stdout.contains("ok mac=valid"), "args={args:?}: {stdout}");
        assert!(!stdout.contains("Usage:"), "args={args:?}: {stdout}");
    }

    let json_output = run_in(dir.path(), &["verify", "--json", "--", "-foo.vpx"], &[]);
    assert_eq!(
        json_output.status.code(),
        Some(0),
        "{}",
        text(&json_output.stderr)
    );
    let report = json(&json_output);
    assert_eq!(report[0]["path"], "-foo.vpx", "{report}");
    assert_eq!(report[0]["valid"], true, "{report}");
    Ok(())
}

/// Root verify expands filename wildcards like the legacy embedded command.
#[test]
fn verify_expands_filename_wildcards() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    table(dir.path(), "Test-1.vpx", CLEAN_SCRIPT)?;
    table(dir.path(), "Test-2.vpx", CLEAN_SCRIPT)?;
    let output = run_in(
        dir.path(),
        &["--verbose", "verify", "--json", "Test-*.vpx"],
        &[],
    );
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&output.stdout),
        text(&output.stderr)
    );
    let report = json(&output);
    let reports = report.as_array().expect("verify JSON array");
    assert_eq!(reports.len(), 2, "{report}");
    assert_eq!(reports[0]["path"], "Test-1.vpx", "{report}");
    assert_eq!(reports[1]["path"], "Test-2.vpx", "{report}");
    assert!(
        reports.iter().all(|entry| entry["valid"] == true),
        "{report}"
    );
    Ok(())
}

#[test]
fn verify_structure_only_ignores_advisory_findings() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = table(dir.path(), "DuplicateDim.vpx", DUPLICATE_DIM_SCRIPT)?;

    for command in ["verify", "--verify-table"] {
        let normal = run(&[command, path.to_str().unwrap()]);
        assert_eq!(normal.status.code(), Some(3));

        let structure = run(&[command, "--structure-only", path.to_str().unwrap()]);
        assert_eq!(
            structure.status.code(),
            Some(0),
            "{command}: stderr={}",
            text(&structure.stderr)
        );
        let stdout = text(&structure.stdout);
        assert!(stdout.contains("ok mac=valid"), "{stdout}");
        let stderr = text(&structure.stderr);
        assert!(
            stderr.contains("status=advisory") && stderr.contains("lint="),
            "{stderr}"
        );

        let never = run(&[command, "--fail-on", "never", path.to_str().unwrap()]);
        assert_eq!(never.status.code(), Some(0));

        let invalid = run(&[command, "--fail-on", "nonsense", path.to_str().unwrap()]);
        assert_eq!(invalid.status.code(), Some(2));
    }
    Ok(())
}
