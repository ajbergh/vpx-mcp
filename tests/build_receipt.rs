use anyhow::Result;
use serde_json::{Value, json};
use std::{fs, process::Command};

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

fn receipt() -> Value {
    let sha = "a".repeat(64);
    json!({
        "schema_version": 1,
        "inputs": [
            {"id": "manual", "kind": "manual", "sha256": sha},
            {"id": "photo", "kind": "photo", "sha256": "b".repeat(64)}
        ],
        "design": {"file": "machine.json", "sha256": "c".repeat(64)},
        "candidate": {"file": "candidate.vpx", "sha256": "d".repeat(64), "bytes": 4096, "mac_verified": true},
        "stages": [
            {"name": "layout", "status": "passed"},
            {"name": "compile", "status": "passed", "report_sha256": "e".repeat(64)}
        ],
        "runtime": {"receipt_sha256": "f".repeat(64), "observations": ["boot ok"]},
        "remaining_unknowns": ["manual page 14 measurement"]
    })
}

#[test]
fn build_receipt_normalizes_and_links_digests() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let input = dir.path().join("receipt.json");
    fs::write(&input, serde_json::to_vec_pretty(&receipt())?)?;
    let out = dir.path().join("out.json");
    let (code, report, stderr) = run(&[
        "--build-receipt",
        "--input",
        input.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ])?;
    assert_eq!(code, 0, "{stderr}");
    assert!(
        report["receipt_sha256"]
            .as_str()
            .is_some_and(|s| s.len() == 64)
    );
    assert_eq!(report["inputs"][0]["id"], "manual");
    assert_eq!(report["inputs"][1]["id"], "photo");
    assert_eq!(report["stages"][0]["name"], "compile");
    assert_eq!(report["stages"][1]["name"], "layout");
    let written: Value = serde_json::from_slice(&fs::read(&out)?)?;
    assert_eq!(written["receipt_sha256"], report["receipt_sha256"]);

    // Reordered input produces the same normalized receipt digest.
    let mut reordered = receipt();
    let inputs = reordered["inputs"].as_array_mut().expect("inputs");
    inputs.reverse();
    let stages = reordered["stages"].as_array_mut().expect("stages");
    stages.reverse();
    let input2 = dir.path().join("receipt2.json");
    fs::write(&input2, serde_json::to_vec_pretty(&reordered)?)?;
    let out2 = dir.path().join("out2.json");
    let (code, report2, stderr) = run(&[
        "--build-receipt",
        "--input",
        input2.to_str().unwrap(),
        "--out",
        out2.to_str().unwrap(),
    ])?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["receipt_sha256"], report2["receipt_sha256"]);
    assert_eq!(fs::read(&out)?, fs::read(&out2)?);

    // No-clobber.
    let (code, _, stderr) = run(&[
        "--build-receipt",
        "--input",
        input.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ])?;
    assert_eq!(code, 4);
    assert!(stderr.contains("already exists"), "{stderr}");
    Ok(())
}

#[test]
fn build_receipt_rejects_paths_bad_digests_and_duplicates() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let input = dir.path().join("receipt.json");
    let cases = [
        (
            "path",
            json!({"design": {"file": "../secret.txt", "sha256": "a".repeat(64)}}),
        ),
        (
            "sha",
            json!({"design": {"file": "machine.json", "sha256": "not-a-digest"}}),
        ),
        (
            "dup",
            json!({
                "design": {"file": "machine.json", "sha256": "a".repeat(64)},
                "inputs": [
                    {"id": "same", "kind": "manual", "sha256": "a".repeat(64)},
                    {"id": "SAME", "kind": "photo", "sha256": "b".repeat(64)}
                ]
            }),
        ),
        (
            "unknown",
            json!({"design": {"file": "machine.json", "sha256": "a".repeat(64)}, "secret": "x"}),
        ),
    ];
    for (label, mutation) in cases {
        let mut value = receipt();
        if let Some(obj) = mutation.as_object() {
            for (key, field) in obj {
                value[key] = field.clone();
            }
        }
        fs::write(&input, serde_json::to_vec_pretty(&value)?)?;
        let out = dir.path().join(format!("bad-{label}.json"));
        let (code, _, stderr) = run(&[
            "--build-receipt",
            "--input",
            input.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
        ])?;
        assert_eq!(code, 2, "{label}: {stderr}");
        assert!(!out.exists(), "{label}");
    }
    Ok(())
}
