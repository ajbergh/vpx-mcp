//! End-to-end Studio repair driver cases using real staged compilation.
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn fixture() -> Result<tempfile::TempDir> {
    let root = tempfile::tempdir()?;
    copy_tree(Path::new("fixtures/studio/practice"), root.path())?;
    Ok(root)
}

fn write_json(path: &Path, value: &Value) -> Result<()> {
    fs::write(path, serde_json::to_vec_pretty(value)?)?;
    Ok(())
}

fn request(findings: Value, budget_attempts: u32, max_attempts_per_call: Option<usize>) -> Value {
    json!({
        "schema_version": 1,
        "design": "machine.json",
        "tasks": [{"id": "layout", "owner": "director", "max_attempts": budget_attempts}],
        "findings": findings,
        "budget": {
            "max_wall_seconds": 300,
            "max_resource_units": 32,
            "max_attempts_per_finding": budget_attempts
        },
        "max_attempts_per_call": max_attempts_per_call
    })
}

fn run(root: &Path, request_name: &str) -> Result<Value> {
    let output = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"))
        .args(["--studio", "repair", "--root"])
        .arg(root)
        .args(["--request", request_name])
        .output()?;
    anyhow::ensure!(
        output.status.success(),
        "repair failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).context("parse repair report")
}

fn design_mutate(root: &Path, change: impl FnOnce(&mut Value)) -> Result<()> {
    let path = root.join("machine.json");
    let mut design: Value = serde_json::from_slice(&fs::read(&path)?)?;
    change(&mut design);
    write_json(&path, &design)
}

fn reversed_gate(design: &mut Value) {
    for device in design["devices"].as_array_mut().unwrap() {
        if device["id"] == "ShooterExit" {
            device["rotation"] = json!(90.0);
        }
    }
}

fn candidate_path(root: &Path, report: &Value) -> PathBuf {
    root.join(report["best_candidate_path"].as_str().unwrap())
}

fn assert_sha256(value: &Value) {
    let digest = value.as_str().unwrap_or_default();
    assert_eq!(digest.len(), 64, "{value}");
    assert!(
        digest
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
        "{value}"
    );
}

#[test]
fn targeted_repair_compiles_stages_and_preserves_the_best_candidate() -> Result<()> {
    let root = fixture()?;
    design_mutate(root.path(), reversed_gate)?;
    let request = request(
        json!([{
            "id": "reversed_gate",
            "task_id": "layout",
            "changed_inputs": ["component:layout"]
        }]),
        3,
        Some(1),
    );
    write_json(&root.path().join("repair-request.json"), &request)?;

    let first = run(root.path(), "repair-request.json")?;
    assert_eq!(first["schema_version"], 1);
    assert_eq!(first["evidence"], "deterministic_staging_build");
    assert_eq!(first["repaired"], true);
    assert_eq!(first["stop_reason"], "all_resolved", "{first}");
    assert_eq!(first["unresolved"], json!({}));
    assert_eq!(first["attempts"], 1);
    assert_eq!(first["outcomes"], json!(["improved"]));
    assert_sha256(&first["baseline_candidate_sha256"]);
    assert_sha256(&first["best_candidate_sha256"]);
    assert_ne!(
        first["baseline_candidate_sha256"],
        first["best_candidate_sha256"]
    );

    let candidate = candidate_path(root.path(), &first);
    assert!(candidate.is_file(), "{}", candidate.display());
    assert_eq!(fs::metadata(&candidate)?.len() > 0, true);
    let ledger_path = root.path().join("runs/repair/repair-ledger.json");
    let ledger: Value = serde_json::from_slice(&fs::read(&ledger_path)?)?;
    assert_eq!(
        ledger["best"]["candidate_sha256"],
        first["best_candidate_sha256"]
    );
    let best_design: Value =
        serde_json::from_slice(&fs::read(root.path().join("runs/repair/best-design.json"))?)?;
    let gate = best_design["devices"]
        .as_array()
        .unwrap()
        .iter()
        .find(|device| device["id"] == "ShooterExit")
        .unwrap();
    assert_ne!(gate["rotation"], json!(90.0));

    // Re-running the settled request is idempotent and does not duplicate attempts.
    let second = run(root.path(), "repair-request.json")?;
    assert_eq!(second["attempts"], 1);
    assert_eq!(
        second["best_candidate_sha256"],
        first["best_candidate_sha256"]
    );
    assert_eq!(second["stop_reason"], "all_resolved");
    assert_eq!(second["repaired"], true);
    Ok(())
}

#[test]
fn impossible_finding_rolls_back_and_resumes_with_bounded_termination() -> Result<()> {
    let root = fixture()?;
    design_mutate(root.path(), |design| {
        for device in design["devices"].as_array_mut().unwrap() {
            if device["id"] == "GIUpper" {
                device["x"] = json!(-100.0);
            }
        }
    })?;
    let payload = request(
        json!([{
            "id": "outside_bounds",
            "task_id": "layout",
            "changed_inputs": ["component:layout"]
        }]),
        3,
        Some(1),
    );
    write_json(&root.path().join("repair-request.json"), &payload)?;

    let first = run(root.path(), "repair-request.json")?;
    assert_eq!(first["repaired"], false);
    assert_eq!(first["stop_reason"], Value::Null, "{first}");
    assert_eq!(first["attempts"], 1);
    assert_eq!(first["outcomes"], json!(["no_improvement"]));
    assert_eq!(
        first["best_candidate_sha256"],
        first["baseline_candidate_sha256"]
    );
    let best_candidate = candidate_path(root.path(), &first);
    assert!(best_candidate.is_file());
    let baseline_bytes = fs::read(&best_candidate)?;

    // Restart with a larger per-call budget; the same ledger continues.
    let continue_request = request(
        json!([{
            "id": "outside_bounds",
            "task_id": "layout",
            "changed_inputs": ["component:layout"]
        }]),
        3,
        None,
    );
    write_json(&root.path().join("repair-continue.json"), &continue_request)?;
    let second = run(root.path(), "repair-continue.json")?;
    assert_eq!(second["repaired"], false);
    assert_eq!(second["attempts"], 2, "{second}");
    assert_eq!(
        second["outcomes"],
        json!(["no_improvement", "no_improvement"])
    );
    assert_eq!(second["stop_reason"], "findings_exhausted");
    assert_eq!(
        second["best_candidate_sha256"],
        first["baseline_candidate_sha256"]
    );
    assert_eq!(second["unresolved"]["outside_bounds"]["severity"], "high");
    assert_eq!(fs::read(&best_candidate)?, baseline_bytes);

    // The ledger retained exactly two bounded attempts and both staged candidates.
    let ledger: Value = serde_json::from_slice(&fs::read(
        root.path().join("runs/repair/repair-ledger.json"),
    )?)?;
    assert_eq!(ledger["attempts"].as_array().map(Vec::len), Some(2));
    assert_eq!(
        ledger["best"]["candidate_sha256"],
        second["baseline_candidate_sha256"]
    );
    Ok(())
}

#[test]
fn restart_rejects_zero_limit_and_tampered_best_design() -> Result<()> {
    let root = fixture()?;
    design_mutate(root.path(), reversed_gate)?;
    let zero = request(
        json!([{
            "id": "reversed_gate",
            "task_id": "layout",
            "changed_inputs": ["component:layout"]
        }]),
        3,
        Some(0),
    );
    write_json(&root.path().join("repair-zero.json"), &zero)?;
    let failed = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"))
        .args(["--studio", "repair", "--root"])
        .arg(root.path())
        .args(["--request", "repair-zero.json"])
        .output()?;
    assert!(!failed.status.success());
    assert!(
        String::from_utf8_lossy(&failed.stderr).contains("max_attempts_per_call must be positive")
    );

    let valid = request(
        json!([{
            "id": "reversed_gate",
            "task_id": "layout",
            "changed_inputs": ["component:layout"]
        }]),
        3,
        Some(1),
    );
    write_json(&root.path().join("repair-valid.json"), &valid)?;
    let settled = run(root.path(), "repair-valid.json")?;
    assert_eq!(settled["repaired"], true);

    let best_path = root.path().join("runs/repair/best-design.json");
    let mut best: Value = serde_json::from_slice(&fs::read(&best_path)?)?;
    for device in best["devices"].as_array_mut().unwrap() {
        if device["id"] == "ShooterExit" {
            device["rotation"] = json!(45.0);
        }
    }
    write_json(&best_path, &best)?;
    let tampered = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"))
        .args(["--studio", "repair", "--root"])
        .arg(root.path())
        .args(["--request", "repair-valid.json"])
        .output()?;
    assert!(!tampered.status.success());
    assert!(String::from_utf8_lossy(&tampered.stderr).contains("does not match"));
    Ok(())
}
