//! Regression coverage for reviewer-found defects fixed during the white-wood
//! roadmap work (environment overlap reporting, asset-surface root consistency).
use serde_json::Value;
use std::path::Path;
use std::process::Command;

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_vpx-mcp")
}

fn capabilities(cwd: &Path, env: &[(&str, &str)]) -> Value {
    let mut command = Command::new(binary());
    command.arg("--capabilities").arg("--json").current_dir(cwd);
    for key in [
        "VPX_TABLES_ROOT",
        "VPX_PROJECTS_ROOT",
        "VPX_ASSETS_ROOT",
        "VPX_OUTPUT_ROOT",
        "VPX_ENABLE_MCP_WRITES",
        "VPX_ENABLE_SOURCE_WRITES",
        "VPX_ENABLE_WRITES",
        "VPX_ENABLE_PROJECT_WRITES",
    ] {
        command.env_remove(key);
    }
    for (key, value) in env {
        command.env(key, value);
    }
    let output = command.output().expect("run --capabilities --json");
    assert!(
        output.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("capabilities JSON")
}

fn root<'a>(report: &'a Value, variable: &str) -> &'a Value {
    report["environment"]["roots"]
        .as_array()
        .expect("roots")
        .iter()
        .find(|root| root["variable"] == variable)
        .expect("root entry")
}

fn surface<'a>(report: &'a Value, name: &str) -> &'a Value {
    report["availability"]["surfaces"]
        .as_array()
        .expect("surfaces")
        .iter()
        .find(|surface| surface["surface"] == name)
        .expect("surface entry")
}

#[test]
fn project_root_overlaps_are_reported_before_project_tools_fail() {
    let workspace = tempfile::tempdir().expect("tempdir");
    let base = workspace.path();
    let tables = base.join("tables");
    let output = base.join("output");
    let assets = base.join("assets");
    for dir in [&tables, &output, &assets] {
        std::fs::create_dir_all(dir).expect("dir");
    }
    let report = capabilities(
        base,
        &[
            ("VPX_TABLES_ROOT", tables.to_str().unwrap()),
            ("VPX_OUTPUT_ROOT", output.to_str().unwrap()),
            ("VPX_ASSETS_ROOT", assets.to_str().unwrap()),
            ("VPX_PROJECTS_ROOT", output.to_str().unwrap()),
        ],
    );
    let projects = root(&report, "VPX_PROJECTS_ROOT");
    assert_eq!(projects["status"], "overlap", "{projects}");
    assert_eq!(projects["available"], false, "{projects}");
    assert!(
        projects["issue"]
            .as_str()
            .unwrap_or_default()
            .contains("VPX_OUTPUT_ROOT"),
        "{projects}"
    );
    let reads = surface(&report, "mcp_project_reads");
    assert_eq!(reads["available"], false, "{reads}");
    assert_eq!(reads["status"], "blocked", "{reads}");
    assert!(
        reads["reason"]
            .as_str()
            .unwrap_or_default()
            .contains("overlaps"),
        "{reads}"
    );

    let report = capabilities(
        base,
        &[
            ("VPX_TABLES_ROOT", tables.to_str().unwrap()),
            ("VPX_OUTPUT_ROOT", output.to_str().unwrap()),
            ("VPX_ASSETS_ROOT", assets.to_str().unwrap()),
            ("VPX_PROJECTS_ROOT", assets.to_str().unwrap()),
        ],
    );
    let projects = root(&report, "VPX_PROJECTS_ROOT");
    assert_eq!(projects["status"], "overlap", "{projects}");
    assert!(
        projects["issue"]
            .as_str()
            .unwrap_or_default()
            .contains("VPX_ASSETS_ROOT"),
        "{projects}"
    );
}

#[test]
fn asset_large_script_surface_requires_tables_root() {
    let workspace = tempfile::tempdir().expect("tempdir");
    let base = workspace.path();
    let output = base.join("output");
    let assets = base.join("assets");
    std::fs::create_dir_all(&output).expect("output");
    std::fs::create_dir_all(&assets).expect("assets");
    let report = capabilities(
        base,
        &[
            ("VPX_OUTPUT_ROOT", output.to_str().unwrap()),
            ("VPX_ASSETS_ROOT", assets.to_str().unwrap()),
        ],
    );
    assert_eq!(
        report["large_script_replacement"]["ready"], true,
        "{report}"
    );
    let surface = surface(&report, "mcp_asset_and_large_script_planning");
    assert_eq!(surface["available"], false, "{surface}");
    assert!(
        surface["reason"]
            .as_str()
            .unwrap_or_default()
            .contains("VPX_TABLES_ROOT"),
        "{surface}"
    );
}

#[test]
fn capabilities_cli_matches_effective_source_writes_and_assemble_surfaces() {
    let workspace = tempfile::tempdir().expect("tempdir");
    let base = workspace.path();
    let tables = base.join("tables");
    let output = base.join("output");
    let projects = base.join("projects");
    let assets = base.join("assets");
    for dir in [&tables, &output, &projects, &assets] {
        std::fs::create_dir_all(dir).expect("dir");
    }
    let report = capabilities(
        base,
        &[
            ("VPX_TABLES_ROOT", tables.to_str().unwrap()),
            ("VPX_OUTPUT_ROOT", output.to_str().unwrap()),
            ("VPX_PROJECTS_ROOT", projects.to_str().unwrap()),
            ("VPX_ASSETS_ROOT", assets.to_str().unwrap()),
            ("VPX_ENABLE_MCP_WRITES", "1"),
            ("VPX_ENABLE_SOURCE_WRITES", "1"),
            ("VPX_ENABLE_WRITES", "1"),
        ],
    );
    assert_eq!(
        report["effective_write_gates"]["effective_source_writes"], true,
        "{report}"
    );
    assert_eq!(
        surface(&report, "mcp_source_writes")["available"],
        true,
        "{report}"
    );
    assert_eq!(
        surface(&report, "mcp_assemble_tree_projects")["available"],
        true,
        "{report}"
    );
    assert_eq!(
        surface(&report, "mcp_assemble_tree_assets")["available"],
        true,
        "{report}"
    );

    let report = capabilities(
        base,
        &[
            ("VPX_OUTPUT_ROOT", output.to_str().unwrap()),
            ("VPX_PROJECTS_ROOT", projects.to_str().unwrap()),
            ("VPX_ENABLE_WRITES", "1"),
        ],
    );
    assert_eq!(
        surface(&report, "mcp_assemble_tree_projects")["available"],
        true,
        "{report}"
    );
    assert_eq!(
        surface(&report, "mcp_assemble_tree_assets")["available"],
        false,
        "{report}"
    );
}
