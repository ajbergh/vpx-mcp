//! CLI coverage for the safe `--assemble-tree` wrapper.
use serde_json::Value;
use std::process::Command;

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_vpx-mcp")
}

fn run(args: &[&str]) -> std::process::Output {
    Command::new(binary())
        .args(args)
        .env_remove("VPX_TABLES_ROOT")
        .output()
        .expect("run vpx-mcp")
}

fn build_table(path: &std::path::Path) -> anyhow::Result<()> {
    vpin::vpx::new_minimal_vpx(path)?;
    let mut table = vpin::vpx::read(path)?;
    table.set_script("Option Explicit\r\nSub Main()\r\nEnd Sub\r\n".into());
    let mut light = vpin::vpx::gameitem::light::Light::default();
    light.name = "L1".into();
    light.timer.interval = 100;
    light.drag_points = [((10.0, 10.0)), ((30.0, 10.0)), ((20.0, 30.0))]
        .map(|(x, y)| vpin::vpx::gameitem::dragpoint::DragPoint {
            x,
            y,
            ..Default::default()
        })
        .to_vec();
    table.add_game_item(vpin::vpx::gameitem::GameItemEnum::Light(light));
    vpin::vpx::write(path, &table)?;
    Ok(())
}

fn extract(source: &std::path::Path, tree: &std::path::Path) {
    let output = run(&[
        "extract",
        "-o",
        tree.to_str().unwrap(),
        source.to_str().unwrap(),
    ]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn assemble_tree_validates_stages_and_refuses_clobber() -> anyhow::Result<()> {
    let workspace = tempfile::tempdir()?;
    let original = workspace.path().join("Original.vpx");
    build_table(&original)?;
    let tree = workspace.path().join("Tree");
    extract(&original, &tree);
    let output = workspace.path().join("Built.vpx");
    let out_arg = output.to_str().unwrap();

    let assembled = run(&["--assemble-tree", tree.to_str().unwrap(), out_arg, "--json"]);
    assert_eq!(
        assembled.status.code(),
        Some(0),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&assembled.stdout),
        String::from_utf8_lossy(&assembled.stderr)
    );
    let report: Value = serde_json::from_slice(&assembled.stdout)?;
    assert_eq!(report["status"], "assembled", "{report}");
    assert_eq!(report["exit_code"], 0);
    assert_eq!(report["source_table_modified"], false);
    assert_eq!(report["tree_unchanged"], true);
    assert_eq!(report["table_verification"]["valid"], true);
    assert_eq!(report["table_verification"]["mac_state"], "valid");
    let output_bytes = std::fs::read(&output)?;
    assert_eq!(
        report["output_size"].as_u64().unwrap(),
        output_bytes.len() as u64
    );
    assert!(matches!(
        vpin::vpx::verify(&output),
        vpin::vpx::VerifyResult::Ok(_)
    ));

    // Existing output is refused without --force and stays byte-identical.
    let refused = run(&["--assemble-tree", tree.to_str().unwrap(), out_arg]);
    assert_eq!(refused.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&refused.stderr).contains("already exists"));
    assert_eq!(std::fs::read(&output)?, output_bytes);

    // --force --backup --verify-roundtrip keeps a labelled backup and checks
    // the original table.
    let replaced = run(&[
        "--assemble-tree",
        tree.to_str().unwrap(),
        out_arg,
        "--force",
        "--backup",
        "--verify-roundtrip",
        "--original",
        original.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(
        replaced.status.code(),
        Some(0),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&replaced.stdout),
        String::from_utf8_lossy(&replaced.stderr)
    );
    let report: Value = serde_json::from_slice(&replaced.stdout)?;
    assert_eq!(report["status"], "assembled", "{report}");
    assert_eq!(report["roundtrip"]["stream_equivalent"], true, "{report}");
    assert_eq!(report["backup"]["destination_existed"], true, "{report}");
    let backup_path = report["backup"]["backup_path"]
        .as_str()
        .expect("backup path");
    assert!(std::path::Path::new(backup_path).is_file(), "{backup_path}");
    assert_eq!(std::fs::read(backup_path)?, output_bytes);
    Ok(())
}

#[test]
fn assemble_tree_blocks_validation_findings_without_writing() -> anyhow::Result<()> {
    let workspace = tempfile::tempdir()?;
    let source = workspace.path().join("Source.vpx");
    build_table(&source)?;
    let tree = workspace.path().join("Broken");
    extract(&source, &tree);
    std::fs::write(
        tree.join("script.vbs"),
        b"Option Explicit\r\nSub Main()\r\n  Dim count\r\n  Dim count\r\nEnd Sub\r\n",
    )?;
    let output = workspace.path().join("Broken.vpx");
    let blocked = run(&[
        "--assemble-tree",
        tree.to_str().unwrap(),
        output.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(
        blocked.status.code(),
        Some(3),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&blocked.stdout),
        String::from_utf8_lossy(&blocked.stderr)
    );
    let report: Value = serde_json::from_slice(&blocked.stdout)?;
    assert_eq!(report["status"], "blocked", "{report}");
    assert_eq!(report["exit_code"], 3);
    assert!(!output.exists());

    let missing = run(&[
        "--assemble-tree",
        workspace.path().join("Missing").to_str().unwrap(),
        output.to_str().unwrap(),
    ]);
    assert_eq!(missing.status.code(), Some(2));
    Ok(())
}
