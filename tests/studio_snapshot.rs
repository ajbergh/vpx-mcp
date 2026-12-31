use std::{fs, path::Path, process::Command};

use anyhow::Result;
use serde_json::{Value, json};

const FIXTURE: &str = "fixtures/studio/practice";

fn snapshot(root: &Path) -> Result<std::process::Output> {
    Ok(Command::new(env!("CARGO_BIN_EXE_vpx-mcp"))
        .args(["--studio", "snapshot", "--root"])
        .arg(root)
        .output()?)
}

fn fixture(root: &Path) -> Result<Value> {
    let manifest: Value = serde_json::from_slice(&fs::read(format!("{FIXTURE}/studio.json"))?)?;
    write(root, &manifest)?;
    let layout = manifest["layout"].as_str().expect("layout path");
    let groups = ["components", "assets", "scenarios"]
        .into_iter()
        .flat_map(|key| {
            manifest[key]
                .as_object()
                .expect("path map")
                .values()
                .map(|value| value.as_str().expect("fixture path"))
        });
    for file in std::iter::once(layout).chain(groups) {
        let output = root.join(file);
        fs::create_dir_all(output.parent().expect("parent"))?;
        fs::copy(Path::new(FIXTURE).join(file), output)?;
    }
    Ok(manifest)
}

fn write(root: &Path, manifest: &Value) -> Result<()> {
    fs::write(
        root.join("studio.json"),
        serde_json::to_vec_pretty(manifest)?,
    )?;
    Ok(())
}

fn rejected(root: &Path, reason: &str) -> Result<()> {
    let output = snapshot(root)?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains(reason), "expected {reason:?}, saw {stderr}");
    assert!(output.stdout.is_empty());
    assert!(!root.join("runs").exists());
    Ok(())
}

#[test]
fn snapshot_is_canonical_and_tracks_input_changes() -> Result<()> {
    let original = snapshot(Path::new(FIXTURE))?;
    assert!(
        original.status.success(),
        "{}",
        String::from_utf8_lossy(&original.stderr)
    );
    let temp = tempfile::tempdir()?;
    fixture(temp.path())?;
    let first = snapshot(temp.path())?;
    assert_eq!(original.stdout, first.stdout);
    let parsed: Value = serde_json::from_slice(&first.stdout)?;
    assert_eq!(
        parsed["input_digests"].as_object().expect("digests").len(),
        7
    );
    assert_eq!(parsed["revision"].as_str().map(str::len), Some(64));
    let path = temp.path().join("layout.json");
    let layout: Value = serde_json::from_slice(&fs::read(&path)?)?;
    fs::write(path, serde_json::to_vec(&layout)?)?;
    assert_eq!(first.stdout, snapshot(temp.path())?.stdout);
    let texture = temp.path().join("playfield-texture.svg");
    let mut bytes = fs::read(&texture)?;
    bytes.extend_from_slice(b"\n");
    fs::write(texture, bytes)?;
    let changed: Value = serde_json::from_slice(&snapshot(temp.path())?.stdout)?;
    assert_ne!(parsed["revision"], changed["revision"]);
    for (key, digest) in parsed["input_digests"].as_object().expect("digests") {
        assert_eq!(
            *digest == changed["input_digests"][key],
            key != "asset:playfield",
            "{key}"
        );
    }
    assert!(!temp.path().join("runs").exists());
    Ok(())
}

#[test]
fn snapshot_rejects_invalid_manifest_and_geometry_without_output() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let manifest = fixture(root)?;
    for (key, value, message) in [
        ("schema_version", json!(2), "schema_version"),
        ("layout", json!("../layout.json"), "safe relative path"),
        ("assets", json!({"missing": "missing.svg"}), "missing.svg"),
        ("run_root", json!("components"), "overlaps"),
        (
            "assets",
            json!({"one": "nested/one.svg", "two": "Nested/two.svg"}),
            "case",
        ),
    ] {
        let mut bad = manifest.clone();
        bad[key] = value;
        write(root, &bad)?;
        rejected(root, message)?;
    }
    write(root, &manifest)?;
    let layout_file = root.join("layout.json");
    let layout = fs::read_to_string(&layout_file)?;
    fs::write(layout_file, layout.replace("953.0", "1e400"))?;
    rejected(root, "layout")
}

#[test]
fn snapshot_rejects_linked_manifest_input() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let outside = tempfile::tempdir()?;
    let root = temp.path();
    fixture(root)?;
    let texture = root.join("playfield-texture.svg");
    let target = outside.path().join("texture.svg");
    fs::copy(&texture, &target)?;
    fs::remove_file(&texture)?;
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &texture)?;
    #[cfg(windows)]
    if let Err(error) = std::os::windows::fs::symlink_file(&target, &texture) {
        if error.raw_os_error() == Some(1314) {
            eprintln!("Windows host denied symlink creation");
            return Ok(());
        }
        return Err(error.into());
    }
    rejected(root, "linked")
}
