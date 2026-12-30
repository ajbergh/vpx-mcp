//! White-wood roadmap coverage for WW-09 structured MCP results and WW-11
//! automatic script-lint surfacing. Every fixture is generated.
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_vpx-mcp")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

const DIALECT_SCRIPT: &str = "Option Explicit\r\n\
Sub Main()\r\n\
  If ShooterSensed Then Foo Else Bar\r\n\
End Sub\r\n";

const CLEAN_SCRIPT: &str = "Option Explicit\r\n\
Sub Main()\r\n\
End Sub\r\n";

fn table(root: &Path, name: &str, script: &str) -> anyhow::Result<PathBuf> {
    let path = root.join(name);
    vpin::vpx::new_minimal_vpx(&path)?;
    let mut vpx = vpin::vpx::read(&path)?;
    vpx.set_script(script.to_string());
    vpin::vpx::write(&path, &vpx)?;
    Ok(path)
}

/// Rewrites the `CODE` length field of a generated table. `delta` of -1 leaves
/// the last script byte after the string, the anomaly Visual Pinball opens.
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

fn run_worker(root: &Path, path: &str, op: Value) -> Output {
    let mut child = Command::new(binary())
        .arg("--native-worker")
        .env("VPX_TABLES_ROOT", root)
        .env_remove("VPX_SCRIPT_ROOTS")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start native worker");
    let request = serde_json::to_vec(&json!({"path": path, "op": op})).expect("request JSON");
    child
        .stdin
        .take()
        .expect("worker stdin")
        .write_all(&request)
        .expect("write worker request");
    child.wait_with_output().expect("wait for native worker")
}

fn worker_json(root: &Path, path: &str, operation: &str) -> Value {
    let output = run_worker(root, path, json!({"operation": operation}));
    assert!(
        output.status.success(),
        "worker {operation} failed: {}",
        text(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "worker stdout is not JSON: {error}\n{}",
            text(&output.stdout)
        )
    })
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn cli(cwd: &Path, args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut command = Command::new(binary());
    command
        .args(args)
        .current_dir(cwd)
        .env_remove("VPX_SCRIPT_ROOTS");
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

fn cli_json(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "stdout is not JSON: {error}\nstdout={}\nstderr={}",
            text(&output.stdout),
            text(&output.stderr)
        )
    })
}

fn finding_rules(report: &Value) -> Vec<String> {
    report["findings"]
        .as_array()
        .expect("findings array")
        .iter()
        .map(|finding| finding["rule"].as_str().unwrap_or_default().to_string())
        .collect()
}

#[test]
fn structured_verify_and_info_return_typed_fields_and_paths() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = table(dir.path(), "Valid.vpx", DIALECT_SCRIPT)?;
    let bytes = std::fs::read(&path)?;

    let verify = worker_json(dir.path(), "Valid.vpx", "structured_verify");
    assert_eq!(verify["schema_version"], 1, "{verify}");
    assert_eq!(verify["path"], "Valid.vpx", "{verify}");
    assert_eq!(verify["valid"], true, "{verify}");
    assert_eq!(verify["mac_state"], "valid", "{verify}");
    assert_eq!(verify["mac_basis"], "as-stored", "{verify}");
    assert_eq!(verify["runtime_tested"], false, "{verify}");
    assert_eq!(verify["file_sha256"], sha256_hex(&bytes), "{verify}");
    assert_eq!(verify["file_bytes"], bytes.len() as u64, "{verify}");
    assert!(
        verify["mac"].is_string() && verify["computed_mac"].is_string(),
        "{verify}"
    );
    assert_eq!(verify["mac"], verify["computed_mac"], "{verify}");
    assert!(verify.get("sidecar_script").is_none(), "{verify}");
    let lint = &verify["script_lint"];
    assert_eq!(lint["available"], true, "{verify}");
    assert_eq!(lint["findings_count"], lint["summary"]["total"], "{verify}");
    assert!(
        lint["summary"]["warning"].as_u64().unwrap_or(0) >= 1,
        "{verify}"
    );
    let findings = lint["findings"].as_array().expect("lint findings");
    let then_else = findings
        .iter()
        .find(|finding| finding["rule"] == "dialect.then-bare-else")
        .unwrap_or_else(|| panic!("then-bare-else finding missing: {verify}"));
    assert_eq!(then_else["severity"], "warning", "{then_else}");
    assert_eq!(then_else["line"], 3, "{then_else}");
    assert!(
        !then_else["message"].as_str().unwrap_or_default().is_empty(),
        "{then_else}"
    );

    let info = worker_json(dir.path(), "Valid.vpx", "structured_table_info");
    assert_eq!(info["schema_version"], 1, "{info}");
    assert_eq!(info["path"], "Valid.vpx", "{info}");
    assert_eq!(
        info["fingerprint"]["sha256"], verify["file_sha256"],
        "{info}"
    );
    assert_eq!(info["fingerprint"]["bytes"], verify["file_bytes"], "{info}");
    assert_eq!(info["format_version_number"], 1072, "{info}");
    assert_eq!(info["script_lines"], 4, "{info}");
    assert_eq!(info["format_version_supported"], true, "{info}");
    // Flattened Summary fields include the sidecar and warnings slots.
    assert_eq!(info["warnings"].as_array().map(Vec::len), Some(0), "{info}");
    assert!(info.get("sidecar_script").is_none(), "{info}");

    // A same-name sidecar is reported in both structured shapes, without
    // leaking a temporary or absolute path.
    std::fs::write(dir.path().join("Valid.vbs"), b"Option Explicit\r\n")?;
    let verify = worker_json(dir.path(), "Valid.vpx", "structured_verify");
    assert_eq!(verify["sidecar_script"]["file"], "Valid.vbs", "{verify}");
    let info = worker_json(dir.path(), "Valid.vpx", "structured_table_info");
    assert_eq!(info["sidecar_script"]["file"], "Valid.vbs", "{info}");
    assert_eq!(info["path"], "Valid.vpx", "{info}");
    Ok(())
}

#[test]
fn structured_verify_reports_a_broken_table_and_bounds_lint_findings() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("Broken.vpx"), b"not a table")?;

    let broken = worker_json(dir.path(), "Broken.vpx", "structured_verify");
    assert_eq!(broken["path"], "Broken.vpx", "{broken}");
    assert_eq!(broken["valid"], false, "{broken}");
    assert_eq!(broken["mac_state"], "unreadable", "{broken}");
    assert_eq!(broken["mac_basis"], "unavailable", "{broken}");
    assert!(broken["error"].is_string(), "{broken}");
    assert_eq!(broken["script_lint"]["available"], false, "{broken}");
    assert!(
        broken["script_lint"]["note"]
            .as_str()
            .unwrap_or_default()
            .contains("Script lint unavailable"),
        "{broken}"
    );

    let failed = run_worker(
        dir.path(),
        "Broken.vpx",
        json!({"operation": "structured_table_info"}),
    );
    assert!(!failed.status.success(), "{}", text(&failed.stdout));
    assert!(!text(&failed.stderr).is_empty());

    // More than the report bound: at most 50 findings travel, counts stay total.
    let script = (0..60)
        .map(|index| format!("  If X{index} Then Foo Else Bar\r\n"))
        .collect::<String>();
    table(dir.path(), "Many.vpx", &script)?;
    let many = worker_json(dir.path(), "Many.vpx", "structured_verify");
    let lint = &many["script_lint"];
    assert_eq!(lint["available"], true, "{many}");
    assert_eq!(lint["findings_count"], 60, "{many}");
    assert_eq!(lint["summary"]["total"], 60, "{many}");
    assert_eq!(
        lint["findings"].as_array().map(Vec::len),
        Some(50),
        "{many}"
    );
    assert_eq!(lint["findings_truncated"], true, "{many}");
    Ok(())
}

#[test]
fn structured_verify_and_info_report_residual_gamedata_warnings() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = table(dir.path(), "Residual.vpx", DIALECT_SCRIPT)?;
    rewrite_code_length(&path, -1)?;
    let before = std::fs::read(&path)?;

    let verify = worker_json(dir.path(), "Residual.vpx", "structured_verify");
    assert_eq!(verify["path"], "Residual.vpx", "{verify}");
    assert_eq!(verify["valid"], true, "{verify}");
    assert_eq!(verify["mac_state"], "valid", "{verify}");
    assert_eq!(
        verify["mac_basis"], "code-length-residual-included",
        "{verify}"
    );
    assert_eq!(verify["file_sha256"], sha256_hex(&before), "{verify}");
    let warnings = verify["warnings"].as_array().expect("verify warnings");
    assert_eq!(
        warnings[0]["code"], "gamedata.code-length-residual",
        "{verify}"
    );
    assert_eq!(warnings[0]["residual"], 1, "{verify}");
    assert_eq!(verify["script_lint"]["available"], true, "{verify}");

    let info = worker_json(dir.path(), "Residual.vpx", "structured_table_info");
    assert_eq!(info["path"], "Residual.vpx", "{info}");
    assert_eq!(info["fingerprint"]["sha256"], sha256_hex(&before), "{info}");
    let warnings = info["warnings"].as_array().expect("info warnings");
    assert_eq!(
        warnings[0]["code"], "gamedata.code-length-residual",
        "{info}"
    );
    assert_eq!(info["script_lines"], 4, "{info}");
    assert_eq!(
        std::fs::read(&path)?,
        before,
        "worker must not write the table"
    );
    Ok(())
}

#[test]
fn script_replace_plan_and_apply_surface_lint_warning_and_summary() -> anyhow::Result<()> {
    let workspace = tempfile::tempdir()?;
    let tables = workspace.path().join("tables");
    let assets = workspace.path().join("assets");
    let output = workspace.path().join("output");
    let work = workspace.path().join("work");
    for directory in [&tables, &assets, &output, &work] {
        std::fs::create_dir_all(directory)?;
    }
    let table_path = table(&tables, "Replace.vpx", CLEAN_SCRIPT)?;
    std::fs::write(assets.join("new.vbs"), DIALECT_SCRIPT)?;
    let plan_path = work.join("replace.plan.json");
    let env = [
        ("VPX_TABLES_ROOT", tables.to_str().unwrap()),
        ("VPX_ASSETS_ROOT", assets.to_str().unwrap()),
        ("VPX_OUTPUT_ROOT", output.to_str().unwrap()),
        ("VPX_ENABLE_MCP_WRITES", "1"),
        ("VPX_ENABLE_SOURCE_WRITES", "1"),
    ];

    let planned = cli(
        &work,
        &[
            "--script-replace",
            "plan",
            "--table",
            "Replace.vpx",
            "--vbs",
            "new.vbs",
            "--json",
            plan_path.to_str().unwrap(),
        ],
        &env,
    );
    assert_eq!(planned.status.code(), Some(0), "{}", text(&planned.stderr));
    let plan = cli_json(&planned);
    assert_eq!(plan["source_path"], "Replace.vpx", "{plan}");
    let plan_lint = &plan["script_lint"];
    assert_eq!(plan_lint["available"], true, "{plan}");
    let plan_findings = plan_lint["findings"]
        .as_array()
        .expect("plan lint findings");
    let then_else = plan_findings
        .iter()
        .find(|finding| finding["rule"] == "dialect.then-bare-else")
        .unwrap_or_else(|| panic!("plan lint finding missing: {plan}"));
    assert_eq!(then_else["line"], 3, "{then_else}");
    assert_eq!(then_else["severity"], "warning", "{then_else}");
    assert!(
        !then_else["message"].as_str().unwrap_or_default().is_empty(),
        "{then_else}"
    );
    let plan_stderr = text(&planned.stderr);
    assert!(
        plan_stderr.contains("VPX_SCRIPT_LINT_WARNING"),
        "{plan_stderr}"
    );
    assert!(
        plan_stderr.contains("dialect.then-bare-else"),
        "{plan_stderr}"
    );
    assert!(plan_stderr.contains("line 3"), "{plan_stderr}");
    assert!(plan_stderr.contains("--script-lint"), "{plan_stderr}");

    let applied = cli(
        &work,
        &[
            "--script-replace",
            "apply",
            "--table",
            "Replace.vpx",
            "--plan",
            plan_path.to_str().unwrap(),
            "--approve",
        ],
        &env,
    );
    assert_eq!(applied.status.code(), Some(0), "{}", text(&applied.stderr));
    let receipt = cli_json(&applied);
    assert_eq!(receipt["source_path"], "Replace.vpx", "{receipt}");
    let lint = &receipt["script_lint"];
    assert_eq!(lint["available"], true, "{receipt}");
    assert!(
        finding_rules(lint).contains(&"dialect.then-bare-else".to_string()),
        "{receipt}"
    );
    let apply_stderr = text(&applied.stderr);
    assert!(
        apply_stderr.contains("VPX_SCRIPT_LINT_WARNING"),
        "{apply_stderr}"
    );
    assert!(
        apply_stderr.contains("dialect.then-bare-else"),
        "{apply_stderr}"
    );
    assert!(apply_stderr.contains("--script-lint"), "{apply_stderr}");
    assert!(table_path.is_file());
    Ok(())
}

#[test]
fn script_edit_plan_and_apply_surface_lint_warning_and_summary() -> anyhow::Result<()> {
    let workspace = tempfile::tempdir()?;
    let tables = workspace.path().join("tables");
    let output = workspace.path().join("output");
    let work = workspace.path().join("work");
    for directory in [&tables, &output, &work] {
        std::fs::create_dir_all(directory)?;
    }
    let table_path = table(&tables, "Edit.vpx", CLEAN_SCRIPT)?;
    let plan_path = work.join("edit.plan.json");
    let env = [
        ("VPX_TABLES_ROOT", tables.to_str().unwrap()),
        ("VPX_OUTPUT_ROOT", output.to_str().unwrap()),
        ("VPX_ENABLE_MCP_WRITES", "1"),
        ("VPX_ENABLE_SOURCE_WRITES", "1"),
    ];

    let planned = cli(
        &work,
        &[
            "--script-edit",
            "plan",
            "--table",
            "Edit.vpx",
            "--old-text",
            "Sub Main()",
            "--new-text",
            "Sub Entry()\r\n  If ShooterSensed Then Foo Else Bar",
            "--json",
            plan_path.to_str().unwrap(),
        ],
        &env,
    );
    assert_eq!(planned.status.code(), Some(0), "{}", text(&planned.stderr));
    let plan = cli_json(&planned);
    assert_eq!(plan["source_path"], "Edit.vpx", "{plan}");
    let plan_lint = &plan["script_lint"];
    assert_eq!(plan_lint["available"], true, "{plan}");
    let plan_findings = plan_lint["findings"]
        .as_array()
        .expect("plan lint findings");
    let then_else = plan_findings
        .iter()
        .find(|finding| finding["rule"] == "dialect.then-bare-else")
        .unwrap_or_else(|| panic!("plan lint finding missing: {plan}"));
    assert_eq!(then_else["line"], 3, "{then_else}");
    assert_eq!(then_else["severity"], "warning", "{then_else}");
    assert!(
        !then_else["message"].as_str().unwrap_or_default().is_empty(),
        "{then_else}"
    );
    let plan_stderr = text(&planned.stderr);
    assert!(
        plan_stderr.contains("VPX_SCRIPT_LINT_WARNING"),
        "{plan_stderr}"
    );
    assert!(
        plan_stderr.contains("dialect.then-bare-else"),
        "{plan_stderr}"
    );
    assert!(plan_stderr.contains("line 3"), "{plan_stderr}");
    assert!(plan_stderr.contains("--script-lint"), "{plan_stderr}");

    let applied = cli(
        &work,
        &[
            "--script-edit",
            "apply",
            "--table",
            "Edit.vpx",
            "--plan",
            plan_path.to_str().unwrap(),
            "--approve",
        ],
        &env,
    );
    assert_eq!(applied.status.code(), Some(0), "{}", text(&applied.stderr));
    let receipt = cli_json(&applied);
    assert_eq!(receipt["source_path"], "Edit.vpx", "{receipt}");
    let lint = &receipt["script_lint"];
    assert_eq!(lint["available"], true, "{receipt}");
    assert!(
        finding_rules(lint).contains(&"dialect.then-bare-else".to_string()),
        "{receipt}"
    );
    let apply_stderr = text(&applied.stderr);
    assert!(
        apply_stderr.contains("VPX_SCRIPT_LINT_WARNING"),
        "{apply_stderr}"
    );
    assert!(
        apply_stderr.contains("dialect.then-bare-else"),
        "{apply_stderr}"
    );
    assert!(apply_stderr.contains("--script-lint"), "{apply_stderr}");
    assert!(table_path.is_file());
    Ok(())
}
