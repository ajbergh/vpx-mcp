//! Phase 02: a runtime control record binds a retrieved candidate and the
//! manual checklist to exact digests. Nothing here launches Visual Pinball;
//! every fixture is a generated table.
use anyhow::Result;
use serde_json::{Value, json};
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use vpin::vpx;

const REQUIRED: [&str; 5] = ["RC-05", "RC-06", "RC-09", "RC-17", "RC-19"];

fn candidate(dir: &Path, name: &str) -> Result<(std::path::PathBuf, String)> {
    let path = dir.join(name);
    vpx::new_minimal_vpx(&path)?;
    let mut table = vpx::read(&path)?;
    table.info.table_name = Some("Control".into());
    table.set_script("Sub Control_Init()\r\nEnd Sub\r\n".into());
    vpx::write(&path, &table)?;
    let bytes = std::fs::read(&path)?;
    let digest = digest(&bytes);
    Ok((path, digest))
}

fn digest(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn run(request: &Value) -> Result<(i32, Value, String)> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"))
        .arg("--runtime-control")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(serde_json::to_string(request)?.as_bytes())?;
    let output = child.wait_with_output()?;
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let report = if code == 0 {
        serde_json::from_str(&stdout)?
    } else {
        Value::Null
    };
    Ok((code, report, stderr))
}

fn request(path: &Path, digest: &str) -> Value {
    json!({
        "schema_version": 1,
        "candidate": {"path": path.to_str().expect("path"), "expected_sha256": digest},
        "player": {"build": 7328, "platform": "windows"},
    })
}

fn manual(item: &str, observer: &str, state: &str) -> Value {
    json!({"item": item, "state": state, "observer": observer})
}

#[test]
fn mismatched_download_is_rejected_and_leaves_the_candidate_untouched() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (path, digest) = candidate(dir.path(), "Control.vpx")?;
    let before = std::fs::read(&path)?;
    let wrong = format!(
        "{}{}",
        &digest[..63],
        if digest.ends_with('0') { '1' } else { '0' }
    );
    let (code, report, stderr) = run(&request(&path, &wrong))?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["verdict"], "rejected");
    assert_eq!(report["issues"], json!(["candidate_digest_mismatch"]));
    assert_eq!(report["candidate"]["digest_matches"], false);
    assert_eq!(report["candidate"]["sha256"], digest);
    assert_eq!(report["runtime_tested"], false);
    assert_eq!(report["manual_sign_off"], false);
    assert_eq!(report["pending_items"], json!(REQUIRED));
    assert_eq!(std::fs::read(&path)?, before);
    Ok(())
}

#[test]
fn automation_and_missing_observations_never_verify_a_manual_checklist() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (path, digest) = candidate(dir.path(), "Control.vpx")?;
    // Automation claims a pass for every item: none of them may satisfy a
    // manual checklist item.
    let mut automated = request(&path, &digest);
    automated["checklist"] = json!(
        REQUIRED
            .iter()
            .map(|item| manual(item, "automation", "pass"))
            .collect::<Vec<_>>()
    );
    let (code, report, stderr) = run(&automated)?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["verdict"], "needs_evidence");
    assert_eq!(report["runtime_tested"], false);
    assert_eq!(report["manual_sign_off"], false);
    assert_eq!(report["pending_items"], json!(REQUIRED));
    assert!(
        report["checklist"]
            .as_array()
            .expect("checklist")
            .iter()
            .all(|result| result["accepted"] == false
                && result["reason"] == "manual item requires an independent human observer")
    );

    // A skipped item stays pending even with an independent observer.
    let mut partial = request(&path, &digest);
    partial["checklist"] = json!([
        manual("RC-05", "independent_human", "pass"),
        manual("RC-06", "independent_human", "pass"),
        manual("RC-09", "independent_human", "pass"),
        manual("RC-17", "independent_human", "pass"),
        manual("RC-19", "independent_human", "skipped"),
    ]);
    let (code, report, stderr) = run(&partial)?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["verdict"], "needs_evidence");
    assert_eq!(report["pending_items"], json!(["RC-19"]));
    assert_eq!(report["runtime_tested"], false);
    Ok(())
}

#[test]
fn a_complete_independent_record_is_digest_bound_and_verifies() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (path, digest) = candidate(dir.path(), "Control.vpx")?;
    let checksums = dir.path().join("SHA256SUMS.txt");
    std::fs::write(&checksums, format!("{digest}  Control.vpx\n"))?;
    let mut complete = request(&path, &digest);
    complete["checksums"] = json!({"path": checksums.to_str().expect("path")});
    complete["checklist"] = json!(
        REQUIRED
            .iter()
            .map(|item| manual(item, "independent_human", "pass"))
            .collect::<Vec<_>>()
    );
    let (code, report, stderr) = run(&complete)?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["verdict"], "control_verified");
    assert_eq!(report["issues"], json!([]));
    assert_eq!(report["candidate"]["digest_matches"], true);
    assert_eq!(report["candidate"]["checksum_listed"], true);
    assert_eq!(report["candidate"]["readable"], true);
    assert_eq!(report["candidate"]["format_version"], 1072);
    assert_eq!(report["candidate"]["game_items"], 0);
    assert_eq!(report["runtime_tested"], true);
    assert_eq!(report["manual_sign_off"], true);
    assert_eq!(report["pending_items"], json!([]));

    // A checksum list that does not name this candidate rejects the record.
    std::fs::write(&checksums, format!("{}  Control.vpx\n", "0".repeat(64)))?;
    let (code, report, stderr) = run(&complete)?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["verdict"], "rejected");
    assert_eq!(report["issues"], json!(["checksum_list_mismatch"]));
    Ok(())
}

#[test]
fn a_recorded_boot_failure_is_preserved_as_a_regression() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (path, digest) = candidate(dir.path(), "Control.vpx")?;
    let mut request = request(&path, &digest);
    request["checklist"] = json!(
        REQUIRED
            .iter()
            .map(|item| manual(item, "independent_human", "pass"))
            .collect::<Vec<_>>()
    );
    request["known_failures"] = json!([{
        "fixture_sha256": digest,
        "stage": "boot",
        "observed": "Microsoft VBScript compilation error '800a03ea'",
    }]);
    let (code, report, stderr) = run(&request)?;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(report["verdict"], "rejected");
    assert_eq!(
        report["issues"],
        json!(["candidate_matches_recorded_failure"])
    );
    assert!(
        report["candidate"]["known_failure"]
            .as_str()
            .is_some_and(|failure| failure.starts_with("boot: "))
    );
    assert_eq!(report["known_failures"].as_array().map(Vec::len), Some(1));
    assert_eq!(report["runtime_tested"], false);
    Ok(())
}

#[test]
fn invalid_requests_report_stable_exit_codes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (path, digest) = candidate(dir.path(), "Control.vpx")?;
    let mut bad = request(&path, &digest);
    bad["schema_version"] = json!(9);
    let (code, _, stderr) = run(&bad)?;
    assert_eq!(code, 2);
    assert!(
        stderr.contains("VPX_RUNTIME_CONTROL_INVALID_INPUT"),
        "{stderr}"
    );
    let mut unsupported = request(&path, &digest);
    unsupported["checklist"] = json!([manual("RC-19", "independent_human", "maybe")]);
    let (code, _, stderr) = run(&unsupported)?;
    assert_eq!(code, 2);
    assert!(stderr.contains("unsupported checklist state"), "{stderr}");
    Ok(())
}
