//! Phase A: manual extraction contract, evidence reconciliation and input packs.
use anyhow::Result;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

fn write(path: &Path, value: &Value) -> Result<()> {
    fs::write(path, serde_json::to_vec_pretty(value)?)?;
    Ok(())
}

fn run(args: &[&str]) -> Result<(i32, Value, String)> {
    let output = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"))
        .args(args)
        .output()?;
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

fn fact(id: &str, status: &str, confidence: f64, bbox: Option<[f64; 4]>) -> Value {
    json!({
        "id": id,
        "kind": "switch",
        "label": format!("Switch {id}"),
        "normalized_value": "15",
        "page": 12,
        "bbox": bbox,
        "confidence": confidence,
        "reviewer_status": status,
        "source": "manual"
    })
}

#[test]
fn a_manual_extract_requires_provenance_and_review() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let valid = json!({
        "schema_version": 1,
        "manual": {"title": "Transformers MTMTE LE", "revision": "1.0", "sha256": "a".repeat(64)},
        "facts": [fact("switch.15", "confirmed", 0.95, Some([0.0, 0.0, 10.0, 10.0]))]
    });
    let path = dir.path().join("manual.json");
    write(&path, &valid)?;
    let (code, report, stderr) = run(&["--manual-extract", "--input", path.to_str().unwrap()])?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["status"], "valid");
    assert_eq!(report["facts_confirmed"], 1);
    assert_eq!(report["counts_by_kind"]["switch"], 1);

    let incomplete = json!({
        "schema_version": 1,
        "manual": {"title": "Transformers MTMTE LE", "sha256": "a".repeat(64)},
        "facts": [
            fact("switch.16", "unreviewed", 0.9, Some([0.0, 0.0, 10.0, 10.0])),
            fact("switch.17", "confirmed", 0.4, None)
        ]
    });
    write(&path, &incomplete)?;
    let (code, report, stderr) = run(&["--manual-extract", "--input", path.to_str().unwrap()])?;
    assert_eq!(code, 3, "{stderr}");
    assert_eq!(report["status"], "needs_evidence");
    let codes: Vec<&str> = report["issues"]
        .as_array()
        .expect("issues")
        .iter()
        .map(|issue| issue["code"].as_str().unwrap_or_default())
        .collect();
    assert!(codes.contains(&"unreviewed_fact"));
    assert!(codes.contains(&"low_confidence_fact"));
    assert!(codes.contains(&"missing_provenance"));

    // Rejected evidence is excluded from the required-evidence checks.
    let rejected_only = json!({
        "schema_version": 1,
        "manual": {"title": "T", "sha256": "a".repeat(64)},
        "facts": [fact("switch.19", "rejected", 0.1, None)]
    });
    write(&path, &rejected_only)?;
    let (code, report, stderr) = run(&["--manual-extract", "--input", path.to_str().unwrap()])?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["status"], "valid");
    assert_eq!(report["facts_rejected"], 1);

    let duplicate = json!({
        "schema_version": 1,
        "manual": {"title": "T", "sha256": "a".repeat(64)},
        "facts": [fact("switch.15", "confirmed", 0.9, Some([0.0, 0.0, 1.0, 1.0])), fact("switch.15", "confirmed", 0.9, Some([0.0, 0.0, 1.0, 1.0]))]
    });
    write(&path, &duplicate)?;
    let (code, _, stderr) = run(&["--manual-extract", "--input", path.to_str().unwrap()])?;
    assert_eq!(code, 2);
    assert!(stderr.contains("duplicate fact id"), "{stderr}");

    let zero_area = json!({
        "schema_version": 1,
        "manual": {"title": "T", "sha256": "a".repeat(64)},
        "facts": [fact("switch.15", "confirmed", 0.9, Some([5.0, 5.0, 5.0, 5.0]))]
    });
    write(&path, &zero_area)?;
    let (code, _, stderr) = run(&["--manual-extract", "--input", path.to_str().unwrap()])?;
    assert_eq!(code, 2);
    assert!(stderr.contains("bbox"), "{stderr}");

    let (code, _, stderr) = run(&["--manual-extract", "--input", "does-not-exist.json"])?;
    assert_eq!(code, 2);
    assert!(stderr.contains("INPUT_IO"), "{stderr}");
    Ok(())
}

#[test]
fn reconciliation_flags_conflicts_missing_keys_and_unreviewed_only() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("reconcile.json");
    let request = json!({
        "schema_version": 1,
        "entries": [
            {"key": "switch.15", "source": "manual", "value": "15", "confidence": 0.9, "reviewer_status": "confirmed"},
            {"key": "switch.15", "source": "schematic", "value": "16", "confidence": 0.9, "reviewer_status": "confirmed"},
            {"key": "coil.3", "source": "manual", "value": "3", "confidence": 0.4, "reviewer_status": "unreviewed"}
        ],
        "expected_keys": ["switch.15", "switch.20"]
    });
    write(&path, &request)?;
    let (code, report, stderr) = run(&["--evidence-reconcile", "--input", path.to_str().unwrap()])?;
    assert_eq!(code, 3, "{stderr}");
    assert_eq!(report["status"], "needs_evidence");
    let codes: Vec<&str> = report["issues"]
        .as_array()
        .expect("issues")
        .iter()
        .map(|issue| issue["code"].as_str().unwrap_or_default())
        .collect();
    assert!(codes.contains(&"conflicting_evidence"));
    assert!(codes.contains(&"needs_review"));
    assert_eq!(
        codes
            .iter()
            .filter(|code| **code == "missing_evidence")
            .count(),
        1
    );

    let agreed = json!({
        "schema_version": 1,
        "entries": [
            {"key": "switch.15", "source": "manual", "value": "15", "confidence": 0.9, "reviewer_status": "confirmed"},
            {"key": "switch.15", "source": "schematic", "value": "15", "confidence": 0.9, "reviewer_status": "confirmed"}
        ]
    });
    write(&path, &agreed)?;
    let (code, report, _) = run(&["--evidence-reconcile", "--input", path.to_str().unwrap()])?;
    assert_eq!(code, 0);
    assert_eq!(report["status"], "reconciled");

    // High-confidence but unreviewed evidence is not reconciled.
    let unreviewed = json!({
        "schema_version": 1,
        "entries": [{"key": "switch.15", "source": "manual", "value": "15", "confidence": 0.95, "reviewer_status": "unreviewed"}]
    });
    write(&path, &unreviewed)?;
    let (code, report, _) = run(&["--evidence-reconcile", "--input", path.to_str().unwrap()])?;
    assert_eq!(code, 3);
    assert_eq!(report["issues"][0]["code"], "needs_review");
    Ok(())
}

#[test]
fn input_pack_checks_digests_required_items_and_path_escape() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let asset = dir.path().join("manual.pdf");
    fs::write(&asset, b"fixture manual bytes")?;
    let digest = format!("{:x}", Sha256::digest(fs::read(&asset)?));
    let manifest = dir.path().join("inputs.json");
    let pack = json!({
        "schema_version": 1,
        "profile": "blank",
        "items": [
            {"id": "manual", "kind": "manual", "path": "manual.pdf", "sha256": digest, "required": true},
            {"id": "photo", "kind": "photo", "path": "missing-photo.jpg", "sha256": "b".repeat(64), "required": false}
        ]
    });
    write(&manifest, &pack)?;
    let (code, report, stderr) = run(&[
        "--input-pack-check",
        "--manifest",
        manifest.to_str().unwrap(),
    ])?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["status"], "ready");
    assert_eq!(report["items"][0]["digest_matches"], true);
    assert_eq!(report["items"][1]["digest_matches"], false);

    let mut tampered = pack.clone();
    tampered["items"][0]["sha256"] = json!("c".repeat(64));
    tampered["items"][1]["required"] = json!(true);
    write(&manifest, &tampered)?;
    let (code, report, _) = run(&[
        "--input-pack-check",
        "--manifest",
        manifest.to_str().unwrap(),
    ])?;
    assert_eq!(code, 3);
    assert_eq!(report["status"], "blocked");
    let codes: Vec<&str> = report["issues"]
        .as_array()
        .expect("issues")
        .iter()
        .map(|issue| issue["code"].as_str().unwrap_or_default())
        .collect();
    assert!(codes.contains(&"digest_mismatch"));
    assert!(codes.contains(&"missing_input"));

    let escape = json!({
        "schema_version": 1,
        "items": [{"id": "escape", "kind": "manual", "path": "../outside.pdf", "sha256": "a".repeat(64)}]
    });
    write(&manifest, &escape)?;
    let (code, _, stderr) = run(&[
        "--input-pack-check",
        "--manifest",
        manifest.to_str().unwrap(),
    ])?;
    assert_eq!(code, 2);
    assert!(
        stderr.contains("escapes the manifest directory"),
        "{stderr}"
    );
    Ok(())
}

#[test]
fn evidence_register_writes_a_no_clobber_design_evidence_document() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let request = json!({
        "schema_version": 1,
        "sources": [{"id": "photo", "kind": "photo", "sha256": "a".repeat(64)}],
        "landmarks": [
            {"id": "a", "role": "fit", "pixel": [0.0, 0.0], "known_vpu": [0.0, 0.0], "confidence": 0.9},
            {"id": "b", "role": "fit", "pixel": [100.0, 0.0], "known_vpu": [200.0, 0.0], "confidence": 0.9},
            {"id": "c", "role": "fit", "pixel": [0.0, 100.0], "known_vpu": [0.0, 200.0], "confidence": 0.9},
            {"id": "d", "role": "fit", "pixel": [100.0, 100.0], "known_vpu": [200.0, 200.0], "confidence": 0.9}
        ],
        "ball_diameter_pixels": 25.0,
        "uncertainty_pixels": 1.0
    });
    let output = dir.path().join("evidence.json");
    let mut child = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"))
        .args(["--evidence-register", "--output", output.to_str().unwrap()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(serde_json::to_vec(&request)?.as_slice())?;
    let result = child.wait_with_output()?;
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let document: Value = serde_json::from_slice(&fs::read(&output)?)?;
    assert_eq!(document["schema_version"], 1);
    assert_eq!(document["status"], "registered");
    assert_eq!(document["report"]["status"], "registered");

    // A second run refuses to overwrite the existing document.
    let mut child = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"))
        .args(["--evidence-register", "--output", output.to_str().unwrap()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(serde_json::to_vec(&request)?.as_slice())?;
    let result = child.wait_with_output()?;
    assert_eq!(result.status.code(), Some(4));
    Ok(())
}
