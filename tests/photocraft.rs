//! Phase 11 (art slice): typed PhotoCraft recipes for headless photo editing.
//!
//! The CLI tests run without PhotoCraft: they cover recipe validation and the
//! honest report a missing tool produces. The real headless run is exercised
//! only when `VPX_PHOTOCRAFT_EXE` or `PHOTOCRAFT_CLI` points at
//! `photocraft-cli`, because public CI has no PhotoCraft install.
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn run(
    request: &Path,
    read_root: &Path,
    out_root: &Path,
    photocraft: Option<&Path>,
) -> Result<(i32, Value, String)> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"));
    command
        .arg("--photocraft-recipe")
        .arg("--request")
        .arg(request)
        .arg("--read-root")
        .arg(read_root)
        .arg("--out-root")
        .arg(out_root);
    if let Some(photocraft) = photocraft {
        command.arg("--photocraft").arg(photocraft);
    }
    command.env_remove("VPX_PHOTOCRAFT_EXE");
    command.env_remove("PHOTOCRAFT_CLI");
    let output = command.output()?;
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let report = if stdout.trim_start().starts_with('{') {
        serde_json::from_str(&stdout)?
    } else {
        Value::Null
    };
    Ok((code, report, stderr))
}

fn recipe_json() -> Value {
    json!({
        "schema_version": 1,
        "recipe_id": "playfield.preview",
        "input": "master.png",
        "steps": [
            {"id": "image.imageSize", "params": {"width": 32, "height": 24}, "note": "downscale the master"},
            {"id": "image.adjustments.levels", "params": {"gamma": 1.05}, "note": "open the midtones"}
        ],
        "output": {"file": "derived.png"},
        "expect": {"width": 32, "height": 24},
        "attribution": "vpx-mcp art recipe",
        "license": "MIT",
        "source": "synthetic master"
    })
}

fn write_recipe(dir: &Path, value: &Value) -> Result<PathBuf> {
    let path = dir.join("recipe.json");
    fs::write(&path, serde_json::to_vec_pretty(value)?)?;
    Ok(path)
}

fn master(read_root: &Path) -> Result<PathBuf> {
    let path = read_root.join("master.png");
    let image = image::RgbaImage::from_pixel(64, 48, image::Rgba([200, 40, 60, 255]));
    image.save(&path)?;
    Ok(path)
}

#[test]
fn a_missing_tool_is_reported_as_blocked_and_the_recipe_is_kept() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let read = dir.path().join("read");
    fs::create_dir_all(&read)?;
    master(&read)?;
    let request = write_recipe(dir.path(), &recipe_json())?;
    let out = dir.path().join("out");
    let (code, report, stderr) = run(&request, &read, &out, None)?;
    assert_eq!(code, 3, "{stderr}");
    assert_eq!(report["status"], "blocked");
    assert_eq!(report["recipe_id"], "playfield.preview");
    assert_eq!(report["photocraft"]["headless"], true);
    assert_eq!(report["photocraft"]["executable"], Value::Null);
    assert_eq!(report["issues"][0]["code"], "missing_photocraft");
    assert!(report["output"].is_null());
    assert_eq!(report["input_unchanged"], true);
    assert_eq!(report["input"]["width"], 64);
    assert_eq!(report["input"]["height"], 48);
    assert!(out.join("recipe.json").is_file());
    assert!(out.join("receipt.json").is_file());
    Ok(())
}

#[test]
fn invalid_recipes_and_missing_roots_are_refused() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let read = dir.path().join("read");
    fs::create_dir_all(&read)?;
    master(&read)?;

    let mut escaping = recipe_json();
    escaping["input"] = json!("../master.png");
    let request = write_recipe(dir.path(), &escaping)?;
    let (code, _, stderr) = run(&request, &read, &dir.path().join("out-escape"), None)?;
    assert_eq!(code, 2);
    assert!(stderr.contains("traversal"), "{stderr}");

    let mut tiff = recipe_json();
    tiff["output"]["file"] = json!("derived.tiff");
    let request = write_recipe(dir.path(), &tiff)?;
    let (code, _, stderr) = run(&request, &read, &dir.path().join("out-tiff"), None)?;
    assert_eq!(code, 2);
    assert!(stderr.contains("output.file must end in"), "{stderr}");

    let request = write_recipe(dir.path(), &recipe_json())?;
    let missing_root = dir.path().join("absent-root");
    let (code, _, stderr) = run(&request, &missing_root, &dir.path().join("out-root"), None)?;
    assert_eq!(code, 2);
    assert!(stderr.contains("read root"), "{stderr}");

    let occupied = dir.path().join("occupied");
    fs::create_dir_all(&occupied)?;
    fs::write(occupied.join("derived.png"), b"earlier")?;
    let (code, _, stderr) = run(&request, &read, &occupied, None)?;
    assert_eq!(code, 2);
    assert!(stderr.contains("not empty"), "{stderr}");

    // A named executable that is not there is invalid input, not a blocked run.
    let unknown_tool = dir.path().join("no-such-tool.exe");
    let (code, _, stderr) = run(
        &request,
        &read,
        &dir.path().join("out-tool"),
        Some(&unknown_tool),
    )?;
    assert_eq!(code, 2);
    assert!(stderr.contains("--photocraft"), "{stderr}");
    Ok(())
}

#[test]
fn a_real_headless_photocraft_run_derives_the_asset_when_photocraft_is_available() -> Result<()> {
    let Some(photocraft) = std::env::var_os("VPX_PHOTOCRAFT_EXE")
        .or_else(|| std::env::var_os("PHOTOCRAFT_CLI"))
        .map(PathBuf::from)
        .filter(|path| path.is_file())
    else {
        eprintln!("skipped: no VPX_PHOTOCRAFT_EXE or PHOTOCRAFT_CLI in this environment");
        return Ok(());
    };
    let dir = tempfile::tempdir()?;
    let read = dir.path().join("read");
    fs::create_dir_all(&read)?;
    let master_path = master(&read)?;
    let master_bytes = fs::read(&master_path)?;
    let request = write_recipe(dir.path(), &recipe_json())?;
    let out = dir.path().join("out");
    let (code, report, stderr) = run(&request, &read, &out, Some(&photocraft))?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["status"], "derived", "{report}");
    assert_eq!(report["issues"], json!([]));
    assert!(report["photocraft"]["version"].as_str().is_some());
    assert_eq!(report["input_unchanged"], true);
    assert_eq!(report["output"]["file"], "derived.png");
    assert_eq!(report["output"]["format"], "png");
    assert_eq!(report["output"]["width"], 32);
    assert_eq!(report["output"]["height"], 24);
    let history = report["document"]["history"]
        .as_array()
        .context("history")?
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>();
    for expected in ["Open", "Image Size", "Levels"] {
        assert!(history.contains(&expected), "{history:?}");
    }
    // The master is untouched and the derived digest matches the file written.
    assert_eq!(fs::read(&master_path)?, master_bytes);
    let derived = fs::read(out.join("derived.png"))?;
    assert_eq!(
        report["output"]["sha256"].as_str(),
        Some(hex(&derived).as_str())
    );
    assert_eq!(report["output"]["bytes"], derived.len() as u64);
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
