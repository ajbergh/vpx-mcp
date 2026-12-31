//! MA-07 practice runtime receipt cases. These inputs are synthetic; no player
//! is launched and the complete trace must not be mistaken for live evidence.
use anyhow::{Context, Result};
use serde_json::Value;
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

fn evaluate_case(name: &str) -> Result<Value> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures/studio/practice/runtime/cases")
        .join(format!("{name}.json"));
    let input = std::fs::read(&path).with_context(|| format!("read {}", path.display()))?;
    let mut child = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"))
        .arg("--runtime-receipt")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    child
        .stdin
        .take()
        .context("child stdin")?
        .write_all(&input)?;
    let output = child.wait_with_output()?;
    anyhow::ensure!(
        output.status.success(),
        "case {name} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).with_context(|| format!("parse case {name} report"))
}

fn has_issue(report: &Value, issue: &str) -> bool {
    report["issues"]
        .as_array()
        .is_some_and(|issues| issues.iter().any(|item| item == issue))
}

#[test]
fn practice_runtime_cases_separate_inputs_motion_and_evidence_provenance() -> Result<()> {
    let no_observations = evaluate_case("no_observations")?;
    assert_eq!(no_observations["verdict"], "rejected");
    assert!(has_issue(&no_observations, "synthetic_source"));
    assert!(has_issue(&no_observations, "missing_input"));
    assert!(has_issue(&no_observations, "missing_observation"));
    assert_eq!(no_observations["runtime_tested"], false);

    let timeout = evaluate_case("timeout")?;
    assert_eq!(timeout["verdict"], "rejected");
    assert!(has_issue(&timeout, "timeout"));
    assert!(has_issue(&timeout, "synthetic_source"));

    let input_without_motion = evaluate_case("input_without_motion")?;
    assert_eq!(input_without_motion["verdict"], "rejected");
    assert_eq!(
        input_without_motion["missing_inputs"],
        serde_json::json!([])
    );
    assert_eq!(
        input_without_motion["missing_observations"],
        serde_json::json!(["left_motion", "right_motion", "ramp", "return"])
    );
    assert_eq!(input_without_motion["injected_diagnostics"], true);
    assert!(has_issue(&input_without_motion, "synthetic_source"));
    assert!(has_issue(&input_without_motion, "missing_observation"));

    let missed_return = evaluate_case("missed_return")?;
    assert_eq!(missed_return["verdict"], "rejected");
    assert_eq!(missed_return["missing_inputs"], serde_json::json!([]));
    assert_eq!(
        missed_return["missing_observations"],
        serde_json::json!(["return"])
    );
    assert!(has_issue(&missed_return, "synthetic_source"));
    assert!(has_issue(&missed_return, "missing_observation"));

    let passing_trace = evaluate_case("passing_trace")?;
    assert_eq!(passing_trace["verdict"], "rejected");
    assert_eq!(passing_trace["missing_inputs"], serde_json::json!([]));
    assert_eq!(passing_trace["missing_observations"], serde_json::json!([]));
    assert_eq!(passing_trace["runtime_tested"], false);
    assert!(has_issue(&passing_trace, "synthetic_source"));

    Ok(())
}

fn copy_tree(source: &Path, target: &Path) -> Result<()> {
    std::fs::create_dir_all(target)?;
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let from = entry.path();
        let to = target.join(entry.file_name());
        if from.is_dir() {
            copy_tree(&from, &to)?;
        } else {
            std::fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

fn studio(args: &[&str], root: &Path) -> Result<Value> {
    let output = Command::new(env!("CARGO_BIN_EXE_vpx-mcp"))
        .args(["--studio"])
        .args(args)
        .arg("--root")
        .arg(root)
        .output()?;
    anyhow::ensure!(
        output.status.success(),
        "{args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).context("parse studio report")
}

#[test]
fn studio_adapter_binds_candidate_script_and_independent_observations() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("practice");
    copy_tree(Path::new("fixtures/studio/practice"), &root)?;
    let assembled = studio(&["assemble"], &root)?;
    let candidate = assembled["candidate_sha256"]
        .as_str()
        .context("candidate digest")?
        .to_owned();

    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures/studio/practice/runtime/cases/passing_trace.json");
    let mut request: Value = serde_json::from_slice(&std::fs::read(&fixture)?)?;
    request["receipt"]["source"] = serde_json::json!("player");
    let request_path = root.join("runtime-request.json");
    std::fs::write(&request_path, serde_json::to_vec(&request)?)?;

    // The zero placeholder digests must be rejected as stale evidence.
    let unbound = studio(
        &["runtime-check", "--request", "runtime-request.json"],
        &root,
    )?;
    assert_eq!(unbound["runtime_tested"], false);
    assert_eq!(unbound["evidence"], "unverified");
    assert!(
        unbound["binding_issues"]
            .as_array()
            .is_some_and(|issues| issues.iter().any(|item| item == "stale_candidate")),
        "{unbound}"
    );
    assert!(
        unbound["binding_issues"]
            .as_array()
            .is_some_and(|issues| issues
                .iter()
                .any(|item| item == "embedded_script_digest_mismatch")),
        "{unbound}"
    );
    let script = unbound["embedded_script_sha256"]
        .as_str()
        .context("embedded script digest")?
        .to_owned();
    assert_eq!(unbound["candidate_sha256"], candidate);

    // A complete trace bound to the current candidate and script is replay verified.
    request["scenario"]["candidate_sha256"] = serde_json::json!(candidate);
    request["receipt"]["candidate_sha256"] = serde_json::json!(candidate);
    request["scenario"]["effective_script_sha256"] = serde_json::json!(script);
    request["receipt"]["effective_script_sha256"] = serde_json::json!(script);
    std::fs::write(&request_path, serde_json::to_vec(&request)?)?;
    let bound = studio(
        &["runtime-check", "--request", "runtime-request.json"],
        &root,
    )?;
    assert_eq!(bound["verdict"], "replay_verified", "{bound}");
    assert_eq!(bound["evidence"], "independent_observations");
    assert_eq!(bound["runtime_tested"], true);
    assert_eq!(bound["binding_issues"], serde_json::json!([]));

    // Observations before their inputs or out of timestamp order cannot verify.
    let mut early_motion = request.clone();
    early_motion["receipt"]["events"]
        .as_array_mut()
        .context("events")?
        .iter_mut()
        .find(|event| event["name"] == "left_flipper_motion")
        .context("left motion event")?["t_ms"] = serde_json::json!(500);
    std::fs::write(&request_path, serde_json::to_vec(&early_motion)?)?;
    let report = studio(
        &["runtime-check", "--request", "runtime-request.json"],
        &root,
    )?;
    assert_eq!(report["runtime_tested"], false, "{report}");
    assert_eq!(report["verdict"], "rejected");
    assert!(
        report["receipt_evaluation"]["issues"]
            .as_array()
            .is_some_and(|issues| issues.iter().any(|issue| issue == "out_of_order_trace")),
        "{report}"
    );

    let mut early_return = request.clone();
    early_return["receipt"]["events"]
        .as_array_mut()
        .context("events")?
        .iter_mut()
        .find(|event| event["name"] == "return_arrival")
        .context("return event")?["t_ms"] = serde_json::json!(100);
    std::fs::write(&request_path, serde_json::to_vec(&early_return)?)?;
    let report = studio(
        &["runtime-check", "--request", "runtime-request.json"],
        &root,
    )?;
    assert_eq!(report["runtime_tested"], false, "{report}");
    assert_eq!(report["verdict"], "rejected");

    // Both flippers and ramp traversal need their own observations; a missed return fails.
    let mut missed = request.clone();
    missed["receipt"]["events"]
        .as_array_mut()
        .context("events")?
        .retain(|event| event["name"] != "right_flipper_motion");
    std::fs::write(&request_path, serde_json::to_vec(&missed)?)?;
    let report = studio(
        &["runtime-check", "--request", "runtime-request.json"],
        &root,
    )?;
    assert_eq!(report["runtime_tested"], false);
    assert_eq!(
        report["receipt_evaluation"]["missing_observations"],
        serde_json::json!(["right_motion"])
    );

    let mut missed_return = request.clone();
    missed_return["receipt"]["events"]
        .as_array_mut()
        .context("events")?
        .retain(|event| event["name"] != "return_arrival");
    std::fs::write(&request_path, serde_json::to_vec(&missed_return)?)?;
    let report = studio(
        &["runtime-check", "--request", "runtime-request.json"],
        &root,
    )?;
    assert_eq!(report["runtime_tested"], false);
    assert_eq!(
        report["receipt_evaluation"]["missing_observations"],
        serde_json::json!(["return"])
    );

    Ok(())
}
