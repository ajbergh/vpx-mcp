//! Integration coverage for the 2026-12-29 next-update report items that span
//! CLI surfaces: shared relative table paths, external controller profiles and
//! inventory/device-map inputs, doctor large-script readiness, and script
//! replacement preflight errors.
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_vpx-mcp")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

const SCRIPT: &str = "Option Explicit\r\n\
Const cGameName = \"local_rom\"\r\n\
Sub Init()\r\n\
  Set Controller = CreateObject(\"VPMU.Controller\")\r\n\
  Controller.Switch(12) = True\r\n\
  Controller.Switch(99) = True\r\n\
End Sub\r\n";

fn fixture(name: &str, triggers: &[&str]) -> anyhow::Result<PathBuf> {
    let dir = tempfile::tempdir()?;
    let path = dir.keep().join(name);
    vpin::vpx::new_minimal_vpx(&path)?;
    let mut table = vpin::vpx::read(&path)?;
    table.set_script(SCRIPT.to_string());
    for name in triggers {
        let mut trigger = vpin::vpx::gameitem::trigger::Trigger::default();
        trigger.name = (*name).to_string();
        table.add_game_item(vpin::vpx::gameitem::GameItemEnum::Trigger(trigger));
    }
    vpin::vpx::write(&path, &table)?;
    Ok(path)
}

fn sha256(path: &Path) -> anyhow::Result<String> {
    let bytes = std::fs::read(path)?;
    Ok(format!("{:x}", Sha256::digest(&bytes)))
}

fn run_in(cwd: &Path, args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut command = Command::new(binary());
    command.args(args).current_dir(cwd);
    for (key, value) in env {
        command.env(key, value);
    }
    command.output().expect("run vpx-mcp")
}

#[test]
fn relative_table_paths_use_one_rule_across_cli_and_embedded_commands() -> anyhow::Result<()> {
    let workspace = tempfile::tempdir()?;
    let tables = workspace.path().join("tables");
    let output = workspace.path().join("output");
    let assets = workspace.path().join("assets");
    let elsewhere = workspace.path().join("elsewhere");
    for directory in [&tables, &output, &assets, &elsewhere] {
        std::fs::create_dir_all(directory)?;
    }
    let table = tables.join("Fixture.vpx");
    vpin::vpx::new_minimal_vpx(&table)?;
    let mut vpx = vpin::vpx::read(&table)?;
    vpx.set_script(SCRIPT.to_string());
    let mut trigger = vpin::vpx::gameitem::trigger::Trigger::default();
    trigger.name = "Sw12".to_string();
    vpx.add_game_item(vpin::vpx::gameitem::GameItemEnum::Trigger(trigger));
    vpin::vpx::write(&table, &vpx)?;
    std::fs::write(
        assets.join("new.vbs"),
        "Option Explicit\r\nSub NewScript()\r\nEnd Sub\r\n",
    )?;
    let env = [
        ("VPX_TABLES_ROOT", tables.to_str().unwrap()),
        ("VPX_OUTPUT_ROOT", output.to_str().unwrap()),
        ("VPX_ASSETS_ROOT", assets.to_str().unwrap()),
    ];
    let table_arg = "Fixture.vpx";

    let describe = run_in(&elsewhere, &["--describe-controller", table_arg], &env);
    assert_eq!(
        describe.status.code(),
        Some(0),
        "{}",
        text(&describe.stderr)
    );
    let described: serde_json::Value = serde_json::from_slice(&describe.stdout)?;
    assert_eq!(described["controller"], "vpmu", "{described}");
    assert_eq!(described["rom"]["name"], "local_rom", "{described}");

    let lint = run_in(&elsewhere, &["--script-lint", table_arg], &env);
    assert_eq!(lint.status.code(), Some(0), "{}", text(&lint.stderr));
    let audit = run_in(&elsewhere, &["--conversion-audit", table_arg], &env);
    assert_eq!(audit.status.code(), Some(0), "{}", text(&audit.stderr));
    let symbols = run_in(&elsewhere, &["--script-symbols", table_arg], &env);
    assert_eq!(symbols.status.code(), Some(0), "{}", text(&symbols.stderr));
    let index = run_in(&elsewhere, &["--object-index", table_arg], &env);
    assert_eq!(index.status.code(), Some(0), "{}", text(&index.stderr));
    let conventions = run_in(&elsewhere, &["--table-conventions", table_arg], &env);
    assert_eq!(
        conventions.status.code(),
        Some(0),
        "{}",
        text(&conventions.stderr)
    );
    let romname = run_in(&elsewhere, &["romname", "--json", table_arg], &env);
    assert_eq!(romname.status.code(), Some(0), "{}", text(&romname.stderr));
    let rom: serde_json::Value = serde_json::from_slice(&romname.stdout)?;
    assert_eq!(rom["rom"], "local_rom", "{rom}");
    let verify = run_in(&elsewhere, &["--verify-table", table_arg], &env);
    assert_eq!(verify.status.code(), Some(0), "{}", text(&verify.stderr));
    let show = run_in(&elsewhere, &["script", "show", table_arg], &env);
    assert_eq!(show.status.code(), Some(0), "{}", text(&show.stderr));
    assert!(text(&show.stdout).contains("local_rom"));

    let extract_dir = workspace.path().join("extracted");
    std::fs::create_dir_all(&extract_dir)?;
    let extract = run_in(
        &elsewhere,
        &["extractvbs", "-o", extract_dir.to_str().unwrap(), table_arg],
        &env,
    );
    assert_eq!(extract.status.code(), Some(0), "{}", text(&extract.stderr));
    assert!(extract_dir.join("Fixture.vbs").is_file());

    let plan = run_in(
        &elsewhere,
        &[
            "--script-replace",
            "plan",
            "--table",
            table_arg,
            "--vbs",
            "new.vbs",
        ],
        &env,
    );
    assert_eq!(plan.status.code(), Some(0), "{}", text(&plan.stderr));
    let plan_json: serde_json::Value = serde_json::from_slice(&plan.stdout)?;
    assert_eq!(plan_json["source_path"], "Fixture.vpx", "{plan_json}");

    // Without VPX_TABLES_ROOT a relative path resolves against the current
    // directory instead.
    let local = run_in(&tables, &["--describe-controller", table_arg], &[]);
    assert_eq!(local.status.code(), Some(0), "{}", text(&local.stderr));
    Ok(())
}

#[test]
fn external_controller_profiles_and_inventory_feed_audits() -> anyhow::Result<()> {
    let workspace = tempfile::tempdir()?;
    let tables = workspace.path().join("tables");
    let assets = workspace.path().join("assets");
    let output = workspace.path().join("output");
    let elsewhere = workspace.path().join("elsewhere");
    for directory in [&tables, &assets, &output, &elsewhere] {
        std::fs::create_dir_all(directory)?;
    }
    let table = tables.join("Fixture.vpx");
    let source = fixture("Local.vpx", &["Sw12", "Sw99"])?;
    std::fs::copy(&source, &table)?;
    let profile = serde_json::json!({
        "schema_version": 1,
        "id": "local-test-profile",
        "system": "localtest",
        "rom_family": ["local_rom"],
        "controller": "vpmu",
        "api_profile": "vpm-compatible",
        "ranges": { "switch": [1, 64], "driver": [1, 32], "lamp": [1, 64] },
        "sources": ["Local test fixture profile"]
    });
    std::fs::write(
        assets.join("profile.json"),
        serde_json::to_vec_pretty(&profile)?,
    )?;
    let inventory = serde_json::json!({
        "schema_version": 1,
        "system": "localtest",
        "rom": "local_rom",
        "complete": false,
        "switches": [
            { "number": 12, "name": "Sw12" },
            { "number": 200, "name": "Sw200" }
        ]
    });
    std::fs::write(
        assets.join("inventory.json"),
        serde_json::to_vec_pretty(&inventory)?,
    )?;
    let map = serde_json::json!({
        "schema_version": 1,
        "table": { "path": "Fixture.vpx", "sha256": sha256(&table)? },
        "script_sha256": null,
        "rom": "local_rom",
        "rows": [
            { "kind": "switch", "number": 12, "object": "Sw12", "match": "manual" },
            { "kind": "switch", "number": 99, "object": "Sw99", "match": "manual" }
        ]
    });
    std::fs::write(assets.join("map.json"), serde_json::to_vec_pretty(&map)?)?;
    let profile_path = assets.join("profile.json");
    let env = [
        ("VPX_TABLES_ROOT", tables.to_str().unwrap()),
        ("VPX_OUTPUT_ROOT", output.to_str().unwrap()),
        ("VPX_ASSETS_ROOT", assets.to_str().unwrap()),
        ("VPX_CONTROLLER_PROFILES", profile_path.to_str().unwrap()),
    ];
    let table_arg = "Fixture.vpx";

    // Configured external profile runs device-range against the new platform.
    let audit = run_in(&elsewhere, &["--conversion-audit", table_arg], &env);
    assert_eq!(audit.status.code(), Some(3), "{}", text(&audit.stderr));
    let report: serde_json::Value = serde_json::from_slice(&audit.stdout)?;
    assert!(
        report["rules_run"]
            .as_array()
            .unwrap()
            .iter()
            .any(|rule| rule == "device-range"),
        "{report}"
    );
    let range: Vec<&serde_json::Value> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|finding| finding["rule"] == "device-range")
        .collect();
    assert_eq!(range.len(), 1, "{report}");
    assert!(
        range[0]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("local-test-profile")
    );
    let not_run = report["rules_not_run"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["rule"] == "device-unmapped")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    assert!(
        not_run["reason"]
            .as_str()
            .unwrap_or_default()
            .contains("--device-map"),
        "{not_run}"
    );

    // Explicit profile-file, inventory and device map add device-unmapped.
    let audit = run_in(
        &elsewhere,
        &[
            "--conversion-audit",
            table_arg,
            "--profile-file",
            "profile.json",
            "--inventory",
            "inventory.json",
            "--device-map",
            "map.json",
        ],
        &env,
    );
    assert_eq!(audit.status.code(), Some(3), "{}", text(&audit.stderr));
    let report: serde_json::Value = serde_json::from_slice(&audit.stdout)?;
    assert!(
        report["rules_run"]
            .as_array()
            .unwrap()
            .iter()
            .any(|rule| rule == "device-unmapped"),
        "{report}"
    );
    let unmapped: Vec<String> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|finding| finding["rule"] == "device-unmapped")
        .map(|finding| finding["message"].as_str().unwrap_or_default().to_string())
        .collect();
    assert!(
        unmapped
            .iter()
            .any(|message| message.contains("switch 200")),
        "{unmapped:?}"
    );

    // The same profile file works with the device-map audit.
    let map_audit = run_in(
        &elsewhere,
        &[
            "--device-map",
            "audit",
            table_arg,
            "--map",
            "map.json",
            "--profile-file",
            "profile.json",
            "--inventory",
            "inventory.json",
        ],
        &env,
    );
    assert_eq!(
        map_audit.status.code(),
        Some(3),
        "{}",
        text(&map_audit.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&map_audit.stdout)?;
    assert!(
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|finding| finding["code"] == "device-range"
                && finding["message"]
                    .as_str()
                    .unwrap_or_default()
                    .contains("switch 99")),
        "{report}"
    );
    assert!(
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|finding| finding["code"] == "device-missing-row")
    );

    // --list-controller-profiles includes the configured profile.
    let listed = run_in(&elsewhere, &["--list-controller-profiles"], &env);
    assert_eq!(listed.status.code(), Some(0), "{}", text(&listed.stderr));
    let listed: serde_json::Value = serde_json::from_slice(&listed.stdout)?;
    assert!(
        listed["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .any(|profile| profile["id"] == "local-test-profile")
    );
    Ok(())
}

#[test]
fn doctor_and_script_replace_preflight_report_assets_and_output_roots() -> anyhow::Result<()> {
    let workspace = tempfile::tempdir()?;
    let tables = workspace.path().join("tables");
    let output = workspace.path().join("output");
    let nested_assets = output.join("assets");
    let assets = workspace.path().join("assets");
    for directory in [&tables, &output, &nested_assets, &assets] {
        std::fs::create_dir_all(directory)?;
    }
    let table = tables.join("Fixture.vpx");
    vpin::vpx::new_minimal_vpx(&table)?;
    let mut vpx = vpin::vpx::read(&table)?;
    vpx.set_script(SCRIPT.to_string());
    vpin::vpx::write(&table, &vpx)?;
    let env_overlap = [
        ("VPX_TABLES_ROOT", tables.to_str().unwrap()),
        ("VPX_OUTPUT_ROOT", output.to_str().unwrap()),
        ("VPX_ASSETS_ROOT", nested_assets.to_str().unwrap()),
    ];
    let doctor = run_in(workspace.path(), &["--doctor"], &env_overlap);
    assert_eq!(doctor.status.code(), Some(0), "{}", text(&doctor.stderr));
    let report: serde_json::Value = serde_json::from_slice(&doctor.stdout)?;
    assert_eq!(
        report["large_script_replacement"]["ready"], false,
        "{report}"
    );
    let issue = report["large_script_replacement"]["issue"]
        .as_str()
        .unwrap_or_default();
    assert!(
        issue.contains("VPX_ASSETS_ROOT") && issue.contains("VPX_OUTPUT_ROOT"),
        "{issue}"
    );
    assert!(
        report["large_script_replacement"]["remedy"].is_string(),
        "{report}"
    );

    let env_ready = [
        ("VPX_TABLES_ROOT", tables.to_str().unwrap()),
        ("VPX_OUTPUT_ROOT", output.to_str().unwrap()),
        ("VPX_ASSETS_ROOT", assets.to_str().unwrap()),
    ];
    let doctor = run_in(workspace.path(), &["--doctor"], &env_ready);
    assert_eq!(doctor.status.code(), Some(0), "{}", text(&doctor.stderr));
    let report: serde_json::Value = serde_json::from_slice(&doctor.stdout)?;
    assert_eq!(
        report["large_script_replacement"]["ready"], true,
        "{report}"
    );

    // Missing VPX_ASSETS_ROOT names the variable and points at --doctor.
    let missing = run_in(
        workspace.path(),
        &[
            "--script-replace",
            "plan",
            "--table",
            "Fixture.vpx",
            "--vbs",
            "new.vbs",
        ],
        &[
            ("VPX_TABLES_ROOT", tables.to_str().unwrap()),
            ("VPX_OUTPUT_ROOT", output.to_str().unwrap()),
        ],
    );
    assert_ne!(missing.status.code(), Some(0), "{}", text(&missing.stderr));
    let stderr = text(&missing.stderr);
    assert!(
        stderr.contains("VPX_ASSETS_ROOT") && stderr.contains("--doctor"),
        "{stderr}"
    );
    Ok(())
}

#[test]
fn native_worker_pages_and_exports_a_script_over_512kib_exactly() -> anyhow::Result<()> {
    let workspace = tempfile::tempdir()?;
    let tables = workspace.path().join("tables");
    let output = workspace.path().join("output");
    std::fs::create_dir_all(&tables)?;
    std::fs::create_dir_all(&output)?;
    let table = tables.join("Large.vpx");
    let script = (0..10_000)
        .map(|index| {
            format!("' line {index:05} padding padding padding padding padding padding\r\n")
        })
        .collect::<String>();
    assert!(script.len() > 512 * 1024);
    vpin::vpx::new_minimal_vpx(&table)?;
    let mut vpx = vpin::vpx::read(&table)?;
    vpx.set_script(script.clone());
    vpin::vpx::write(&table, &vpx)?;
    let env = [
        ("VPX_TABLES_ROOT", tables.to_str().unwrap()),
        ("VPX_OUTPUT_ROOT", output.to_str().unwrap()),
    ];
    let expected_sha = format!("{:x}", Sha256::digest(script.as_bytes()));
    let mut offset = 0usize;
    let mut rebuilt = String::new();
    let mut pages = 0usize;
    loop {
        let request = serde_json::json!({
            "path": "Large.vpx",
            "op": { "operation": "script_chunk", "arguments": { "offset": offset, "limit": 524288 } }
        });
        let mut command = Command::new(binary());
        command.arg("--native-worker");
        for (key, value) in env {
            command.env(key, value);
        }
        let mut child = command
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()?;
        std::io::Write::write_all(
            child.stdin.as_mut().expect("stdin"),
            &serde_json::to_vec(&request)?,
        )?;
        drop(child.stdin.take());
        let result = child.wait_with_output()?;
        assert!(result.status.success(), "{}", text(&result.stderr));
        let chunk: serde_json::Value = serde_json::from_slice(&result.stdout)?;
        assert_eq!(chunk["metadata"]["decoded_bytes"], script.len(), "{chunk}");
        assert_eq!(chunk["metadata"]["decoded_sha256"], expected_sha, "{chunk}");
        assert_eq!(chunk["metadata"]["lines"], 10_000, "{chunk}");
        assert_eq!(chunk["metadata"]["encoding"], "utf-8", "{chunk}");
        assert_eq!(
            chunk["metadata"]["line_endings"]["style"], "crlf",
            "{chunk}"
        );
        rebuilt.push_str(chunk["text"].as_str().unwrap_or_default());
        pages += 1;
        match chunk["next_offset"].as_u64() {
            Some(next) => {
                assert!(next as usize > offset);
                offset = next as usize;
            }
            None => {
                assert_eq!(chunk["complete"], true);
                break;
            }
        }
        assert!(pages < 10, "paging did not terminate");
    }
    assert_eq!(rebuilt, script);
    assert!(pages >= 2);

    let request = serde_json::json!({
        "path": "Large.vpx",
        "op": { "operation": "export_script", "arguments": { "out": "exported.vbs" } }
    });
    let mut command = Command::new(binary());
    command.arg("--native-worker");
    for (key, value) in env {
        command.env(key, value);
    }
    let mut child = command
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()?;
    std::io::Write::write_all(
        child.stdin.as_mut().expect("stdin"),
        &serde_json::to_vec(&request)?,
    )?;
    drop(child.stdin.take());
    let result = child.wait_with_output()?;
    assert!(result.status.success(), "{}", text(&result.stderr));
    let exported: serde_json::Value = serde_json::from_slice(&result.stdout)?;
    assert_eq!(exported["bytes"], script.len(), "{exported}");
    assert_eq!(
        exported["metadata"]["decoded_sha256"], expected_sha,
        "{exported}"
    );
    assert_eq!(
        std::fs::read(output.join("exported.vbs"))?,
        script.as_bytes()
    );
    Ok(())
}
