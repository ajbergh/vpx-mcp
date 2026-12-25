//! Phase 03: one versioned machine model compiles into a fresh run directory
//! with deterministic output and a generated-file ownership manifest. Every
//! fixture is a generated table; no donor content is used.
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use vpin::vpx;

fn design_bytes(profile: &str, format: u32) -> Vec<u8> {
    let mut machine = json!({
        "schema_version": 1,
        "profile": profile,
        "format_version": format,
        "table": {"name": "From Scratch Control", "author": "VPX MCP", "version": "0.1"},
        "bounds": {"left": 0.0, "top": 0.0, "right": 953.0, "bottom": 1976.0},
        "balls": 3,
        "assumptions": ["Playable bounds measured from the source pack"],
    });
    if profile == "vpw-modules" {
        machine["modules"] = json!(["nfozzy-physics", "fleep-sounds"]);
    }
    serde_json::to_vec_pretty(&machine).expect("design")
}

fn write_design(dir: &Path, bytes: &[u8]) -> Result<PathBuf> {
    let path = dir.join("machine.json");
    fs::write(&path, bytes)?;
    Ok(path)
}

fn run(design: &Path, run_root: &Path, resources: Option<&Path>) -> Result<(i32, Value, String)> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"));
    command
        .arg("--design-compile")
        .arg("--design")
        .arg(design)
        .arg("--run-root")
        .arg(run_root);
    command.env_remove("VPX_VPW_RESOURCES_ROOT");
    command.env_remove("VPX_VPW_TABLES_ROOT");
    if let Some(path) = resources {
        command.env("VPX_VPW_RESOURCES_ROOT", path);
    }
    let output = command.output()?;
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let report = if code == 0 || code == 3 {
        serde_json::from_str(&stdout)?
    } else {
        Value::Null
    };
    Ok((code, report, stderr))
}

fn verify(path: &Path) -> Result<Value> {
    let output = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"))
        .args(["--internal-vpxtool", "verify", "--json"])
        .arg(path)
        .output()?;
    assert!(output.status.success(), "verify failed");
    Ok(serde_json::from_slice(&output.stdout)?)
}

#[test]
fn repeated_blank_compiles_are_deterministic_for_1072_and_1080() -> Result<()> {
    for format in [1072u32, 1080u32] {
        let dir = tempfile::tempdir()?;
        let design = write_design(dir.path(), &design_bytes("blank", format))?;
        let before = fs::read(&design)?;
        let first_root = dir.path().join("runs/job/attempt-1");
        let second_root = dir.path().join("runs/job/attempt-2");
        let (code, first, stderr) = run(&design, &first_root, None)?;
        assert_eq!(code, 0, "{stderr}");
        assert_eq!(first["status"], "compiled");
        assert_eq!(first["profile"], "blank");
        assert_eq!(first["format_version"], format);
        assert_eq!(first["issues"], json!([]));
        assert_eq!(first["candidate"]["format_version"], format);
        assert_eq!(first["candidate"]["mac_verified"], true);
        assert_eq!(first["candidate"]["reopened_game_items"], 0);
        assert_eq!(first["candidate"]["script_bytes"], 0);
        assert_eq!(first["candidate"]["bounds"]["right"], 953.0);
        assert_eq!(first["candidate"]["bounds"]["bottom"], 1976.0);
        assert!(first["resources"].is_null(), "blank builds need no donor");

        let (code, second, stderr) = run(&design, &second_root, None)?;
        assert_eq!(code, 0, "{stderr}");
        // Semantic output is stable. The compound-file container records its
        // own timestamps, so byte equality is not claimed and the comparison
        // is the deterministic semantic expansion plus the reopened MAC.
        assert_eq!(
            first["semantic_snapshot_sha256"],
            second["semantic_snapshot_sha256"]
        );
        assert_eq!(second["candidate"]["mac_verified"], true);
        assert_eq!(second["candidate"]["format_version"], format);
        assert_eq!(second["candidate"]["bounds"], first["candidate"]["bounds"]);
        assert_eq!(fs::read(&design)?, before, "the design was modified");

        // The candidate reopens independently with a valid MAC.
        let candidate = first_root.join("candidate.vpx");
        let verified = verify(&candidate)?;
        assert_eq!(verified[0]["valid"], true, "{verified}");
        let reopened = vpx::read(&candidate)?;
        assert_eq!(reopened.version.u32(), format);
        assert_eq!(
            reopened.info.table_name.as_deref(),
            Some("From Scratch Control")
        );
        assert_eq!(reopened.info.author_name.as_deref(), Some("VPX MCP"));
        assert_eq!(reopened.gamedata.bottom, 1976.0);
        assert!(reopened.gameitems.is_empty());

        // The ownership manifest names exactly the generated files.
        let manifest: Value =
            serde_json::from_slice(&fs::read(first_root.join("ownership.json"))?)?;
        assert_eq!(manifest["schema_version"], 1);
        assert_eq!(manifest["profile"], "blank");
        assert_eq!(manifest["format_version"], format);
        assert_eq!(manifest["design_sha256"], first["design"]["sha256"]);
        assert_eq!(manifest["generated"].as_array().map(Vec::len), Some(1));
        assert_eq!(manifest["generated"][0]["path"], "candidate.vpx");
        assert_eq!(manifest["generated"][0]["role"], "candidate");
        assert_eq!(
            manifest["generated"][0]["sha256"],
            first["candidate"]["sha256"]
        );
    }
    Ok(())
}

#[test]
fn compiling_again_in_the_same_attempt_is_idempotent_and_conflicts_stop() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let design = write_design(dir.path(), &design_bytes("blank", 1080))?;
    let root = dir.path().join("runs/job/attempt-1");
    let (code, first, stderr) = run(&design, &root, None)?;
    assert_eq!(code, 0, "{stderr}");
    let candidate = root.join("candidate.vpx");
    let bytes = fs::read(&candidate)?;

    // Same design, same directory: nothing is rewritten.
    let (code, again, stderr) = run(&design, &root, None)?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(again["status"], "already_compiled");
    assert_eq!(again["candidate"]["sha256"], first["candidate"]["sha256"]);
    assert_eq!(fs::read(&candidate)?, bytes);

    // A manual edit of a generated file stops regeneration.
    let mut edited = bytes.clone();
    edited.extend_from_slice(b"manual-edit");
    fs::write(&candidate, &edited)?;
    let (code, blocked, stderr) = run(&design, &root, None)?;
    assert_eq!(code, 3, "{stderr}");
    assert_eq!(blocked["status"], "blocked");
    assert_eq!(blocked["issues"][0]["code"], "conflicting_manual_edit");
    assert_eq!(
        fs::read(&candidate)?,
        edited,
        "the manual edit was overwritten"
    );

    // Restore the file, then compile a changed design into the same attempt.
    fs::write(&candidate, &bytes)?;
    let changed_dir = dir.path().join("changed");
    fs::create_dir_all(&changed_dir)?;
    let changed = write_design(&changed_dir, &design_bytes("blank", 1072))?;
    let (code, blocked, stderr) = run(&changed, &root, None)?;
    assert_eq!(code, 3, "{stderr}");
    assert_eq!(
        blocked["issues"][0]["code"],
        "design_changed_needs_fresh_run"
    );
    Ok(())
}

#[test]
fn an_existing_destination_is_never_overwritten() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let design = write_design(dir.path(), &design_bytes("blank", 1080))?;
    let root = dir.path().join("runs/job/attempt-1");
    fs::create_dir_all(&root)?;
    fs::write(root.join("notes.txt"), b"operator notes")?;
    let (code, report, stderr) = run(&design, &root, None)?;
    assert_eq!(code, 3, "{stderr}");
    assert_eq!(report["issues"][0]["code"], "existing_destination_contents");
    assert_eq!(fs::read(root.join("notes.txt"))?, b"operator notes");
    assert!(!root.join("candidate.vpx").exists());
    assert!(!root.join("ownership.json").exists());
    Ok(())
}

#[test]
fn malformed_designs_unsupported_fields_and_formats_are_rejected() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("runs/job/attempt-1");

    // Malformed JSON.
    let broken = write_design(dir.path(), b"{not json")?;
    let (code, _, stderr) = run(&broken, &root, None)?;
    assert_eq!(code, 2);
    assert!(stderr.contains("VPX_DESIGN_INVALID_INPUT"), "{stderr}");

    // Unsupported field.
    let mut machine: Value = serde_json::from_slice(&design_bytes("blank", 1080))?;
    machine["mystery"] = json!(true);
    let unsupported = write_design(dir.path(), &serde_json::to_vec(&machine)?)?;
    let (code, _, stderr) = run(&unsupported, &root, None)?;
    assert_eq!(code, 2);
    assert!(stderr.contains("unknown field"), "{stderr}");

    // Bounds that cannot describe a playfield.
    let mut machine: Value = serde_json::from_slice(&design_bytes("blank", 1080))?;
    machine["bounds"]["right"] = json!(0.0);
    let collapsed = write_design(dir.path(), &serde_json::to_vec(&machine)?)?;
    let (code, _, stderr) = run(&collapsed, &root, None)?;
    assert_eq!(code, 2);
    assert!(stderr.contains("positive width"), "{stderr}");

    // Modules without the vpw-modules profile.
    let mut machine: Value = serde_json::from_slice(&design_bytes("blank", 1080))?;
    machine["modules"] = json!(["nfozzy-physics"]);
    let mismatched = write_design(dir.path(), &serde_json::to_vec(&machine)?)?;
    let (code, _, stderr) = run(&mismatched, &root, None)?;
    assert_eq!(code, 2, "{stderr}");

    // A format this project never constructs.
    let future = write_design(dir.path(), &design_bytes("blank", 1090))?;
    let (code, report, stderr) = run(&future, &root, None)?;
    assert_eq!(code, 3, "{stderr}");
    assert_eq!(report["status"], "blocked");
    assert_eq!(report["issues"][0]["code"], "unsupported_format");
    assert!(!root.join("candidate.vpx").exists());
    Ok(())
}

#[test]
fn a_requested_vpw_profile_reports_missing_resources_and_never_downgrades() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let design = write_design(dir.path(), &design_bytes("vpw-basic", 1080))?;
    let root = dir.path().join("runs/job/attempt-1");
    let (code, report, stderr) = run(&design, &root, None)?;
    assert_eq!(code, 3, "{stderr}");
    assert_eq!(report["status"], "blocked");
    assert_eq!(report["profile"], "vpw-basic");
    assert_eq!(report["issues"][0]["code"], "missing_vpw_basic_resource");
    let message = report["issues"][0]["message"].as_str().unwrap_or_default();
    assert!(message.contains("VPX_VPW_RESOURCES_ROOT"), "{message}");
    assert!(message.contains("vpuniverse.com"), "{message}");
    assert_eq!(report["resources"]["profile"], "vpw-basic");
    assert!(report["candidate"].is_null());
    assert!(
        !root.join("candidate.vpx").exists(),
        "a vpw build must not silently fall back to the blank control"
    );

    let modules = write_design(dir.path(), &design_bytes("vpw-modules", 1080))?;
    let (code, report, stderr) = run(&modules, &dir.path().join("runs/job/attempt-2"), None)?;
    assert_eq!(code, 3, "{stderr}");
    assert_eq!(
        report["issues"][0]["code"],
        "missing_vpw_reference_resource"
    );
    Ok(())
}

#[test]
fn a_local_basic_variant_is_staged_privately_and_its_source_stays_unchanged() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let resources = dir.path().join("resources");
    fs::create_dir_all(&resources)?;
    let variant = resources.join("VPW Basic.vpx");
    vpx::new_minimal_vpx(&variant)?;
    let mut table = vpx::read(&variant)?;
    table.info.table_name = Some("VPW Basic".into());
    table.set_script(
        "Sub UpdatePhysics()\r\n' nFozzy physics\r\nEnd Sub\r\n' Fleep mechanical sounds\r\n"
            .into(),
    );
    vpx::write(&variant, &table)?;
    let source_bytes = fs::read(&variant)?;

    let design = write_design(dir.path(), &design_bytes("vpw-basic", 1080))?;
    let root = dir.path().join("runs/job/attempt-1");
    let (code, report, stderr) = run(&design, &root, Some(&resources))?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["status"], "compiled");
    assert_eq!(report["resources"]["profile"], "vpw-basic");
    assert!(
        report["resources"]["detail"]
            .as_str()
            .is_some_and(|detail| detail.contains("staged the local 'basic' variant")),
        "{}",
        report["resources"]
    );
    // The staged copy is private to the run directory and byte equal to the
    // local source; the candidate is a new file with a different digest.
    let staged = fs::read(root.join("donor/vpw-variant.vpx"))?;
    assert_eq!(staged, source_bytes);
    assert_eq!(fs::read(&variant)?, source_bytes, "the source was modified");
    let manifest: Value = serde_json::from_slice(&fs::read(root.join("ownership.json"))?)?;
    let roles: Vec<_> = manifest["generated"]
        .as_array()
        .context("generated")?
        .iter()
        .map(|file| file["role"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(roles, ["staged_donor", "candidate"]);
    let donor_digest = manifest["generated"][0]["sha256"]
        .as_str()
        .unwrap_or_default();
    assert_ne!(
        donor_digest,
        report["candidate"]["sha256"].as_str().unwrap_or_default(),
        "the candidate must be a new output, not the donor bytes"
    );
    // Only the run directory received files.
    let mut entries: Vec<_> = fs::read_dir(dir.path())?
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    entries.sort();
    assert_eq!(entries, ["machine.json", "resources", "runs"]);
    Ok(())
}
