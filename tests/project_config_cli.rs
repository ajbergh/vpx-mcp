//! CLI tests for `--init-project` no-clobber behaviour and project config
//! reporting in `--capabilities` / `--doctor`.
use serde_json::Value;
use std::process::Command;

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_vpx-mcp")
}

fn run_in(cwd: &std::path::Path, args: &[&str], env: &[(&str, &str)]) -> std::process::Output {
    let mut command = Command::new(binary());
    command.args(args).current_dir(cwd);
    for key in [
        "VPX_TABLES_ROOT",
        "VPX_PROJECTS_ROOT",
        "VPX_ASSETS_ROOT",
        "VPX_OUTPUT_ROOT",
        "VPX_TOOL_PROFILES",
        "VPX_ENABLE_MCP_WRITES",
        "VPX_ENABLE_SOURCE_WRITES",
        "VPX_ENABLE_PROJECT_WRITES",
        "VPX_ENABLE_WRITES",
    ] {
        command.env_remove(key);
    }
    for (key, value) in env {
        command.env(key, value);
    }
    command.output().expect("run vpx-mcp")
}

#[test]
fn init_project_is_no_clobber_and_config_is_reported() -> anyhow::Result<()> {
    let workspace = tempfile::tempdir()?;
    let project = workspace.path().join("project");
    std::fs::create_dir_all(&project)?;
    let project_arg = project.to_str().unwrap();

    let created = run_in(
        &project,
        &["--init-project", "--root", project_arg, "--json"],
        &[],
    );
    assert_eq!(
        created.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&created.stderr)
    );
    let report: Value = serde_json::from_slice(&created.stdout)?;
    assert_eq!(report["created"], true);
    assert_eq!(report["write_gates_enabled"], false);
    let config_path = project.join(".vpx-mcp.toml");
    assert!(config_path.is_file());
    let original = std::fs::read(&config_path)?;

    let second = run_in(&project, &["--init-project", "--root", project_arg], &[]);
    assert_eq!(second.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&second.stderr).contains("already exists"),
        "{}",
        String::from_utf8_lossy(&second.stderr)
    );
    assert_eq!(std::fs::read(&config_path)?, original);

    std::fs::write(
        &config_path,
        "tables_root = \"tables\"\noutput_root = \"out\"\ntool_profiles = \"inspect,project\"\n\n[write_gates]\nmcp_writes = false\nsource_writes = false\nproject_writes = true\ncopy_writes = false\n",
    )?;
    std::fs::create_dir_all(project.join("tables"))?;
    std::fs::create_dir_all(project.join("out"))?;

    let capabilities = run_in(&project, &["--capabilities", "--json"], &[]);
    assert_eq!(
        capabilities.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&capabilities.stderr)
    );
    let capabilities: Value = serde_json::from_slice(&capabilities.stdout)?;
    let config = &capabilities["project_config"];
    assert_eq!(config["config_found"], true, "{config}");
    assert_eq!(config["tool_profiles"]["source"], "config", "{config}");
    assert_eq!(
        config["tool_profiles"]["value"].as_str(),
        Some("inspect,project")
    );
    let tables = config["effective_roots"]
        .as_array()
        .unwrap()
        .iter()
        .find(|root| root["key"] == "tables_root")
        .expect("tables_root entry");
    assert_eq!(tables["source"], "config", "{tables}");
    assert_eq!(
        tables["path"].as_str(),
        Some(
            dunce::canonicalize(project.join("tables"))?
                .to_string_lossy()
                .replace('\\', "/")
                .as_str()
        )
    );
    let source_gate = config["write_gates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|gate| gate["key"] == "source_writes")
        .expect("source_writes entry");
    assert_eq!(source_gate["enabled"], false);

    let doctor = run_in(&project, &["--doctor"], &[]);
    let doctor: Value = serde_json::from_slice(&doctor.stdout)?;
    assert_eq!(doctor["project_config"]["config_found"], true);
    Ok(())
}
