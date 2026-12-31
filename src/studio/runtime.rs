//! Candidate-bound evaluation of the Studio practice scenario.

use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde::Serialize;

use super::{build, snapshot};
use crate::{change_plan, runtime_receipt, script_sources};

const PRACTICE_SCENARIO: &str =
    include_str!("../../fixtures/studio/practice/runtime/scenario.json");
const MAX_REQUEST_BYTES: u64 = 1024 * 1024;
const MAX_CANDIDATE_BYTES: u64 = 128 * 1024 * 1024;
const SCRIPT_BASIS: &str = "Raw embedded CODE hash matched against the declared effective script. Session and script provenance are supplied by the receipt.";

#[derive(Debug, Serialize)]
pub(crate) struct PracticeReport {
    schema_version: u32,
    snapshot_revision: String,
    candidate_sha256: String,
    embedded_script_sha256: String,
    script_basis: &'static str,
    #[serde(flatten)]
    evaluation: PracticeEvaluation,
}

#[derive(Debug, Serialize)]
struct PracticeEvaluation {
    verdict: &'static str,
    evidence: &'static str,
    runtime_tested: bool,
    binding_issues: Vec<&'static str>,
    receipt_evaluation: runtime_receipt::Report,
}

pub(crate) fn check(root: &Path, manifest: &str, request_file: &str) -> Result<PracticeReport> {
    let inputs = snapshot::load(root, manifest)?;
    let (publication, candidate) = build::current_candidate(root, &inputs)?;
    ensure!(
        candidate.metadata()?.len() <= MAX_CANDIDATE_BYTES,
        "Studio practice candidate exceeds the evidence size limit"
    );
    let candidate_sha256 = &publication.candidate_sha256;
    ensure!(
        change_plan::fingerprint(&candidate)?.sha256 == *candidate_sha256,
        "Published Studio candidate SHA-256 does not match the VPX bytes"
    );
    let embedded_script_sha256 = change_plan::sha(&script_sources::embedded_code(&candidate)?);
    let request = parse_request(&snapshot::read_document(
        root,
        request_file,
        MAX_REQUEST_BYTES,
    )?)?;
    let evaluation = evaluate(request, candidate_sha256, &embedded_script_sha256)?;
    let current_inputs = snapshot::load(root, manifest)?;
    let (current, current_candidate) = build::current_candidate(root, &current_inputs)?;
    ensure!(
        current_inputs.revision == inputs.revision
            && current.run == publication.run
            && current.candidate_sha256 == *candidate_sha256
            && current.receipt_sha256 == publication.receipt_sha256
            && current_candidate == candidate
            && change_plan::fingerprint(&current_candidate)?.sha256 == *candidate_sha256,
        "Studio publication changed while practice evidence was evaluated"
    );
    Ok(PracticeReport {
        schema_version: 1,
        snapshot_revision: inputs.revision,
        candidate_sha256: publication.candidate_sha256,
        embedded_script_sha256,
        script_basis: SCRIPT_BASIS,
        evaluation,
    })
}

fn parse_request(bytes: &[u8]) -> Result<runtime_receipt::Request> {
    let value: serde_json::Value =
        serde_json::from_slice(bytes).context("Malformed Studio practice request")?;
    ensure!(
        value
            .pointer("/receipt/source")
            .is_some_and(serde_json::Value::is_string),
        "Studio practice receipt must explicitly declare its source"
    );
    // Parse the original bytes so serde can reject duplicate typed fields.
    serde_json::from_slice(bytes).context("Invalid Studio practice request")
}

fn evaluate(
    mut request: runtime_receipt::Request,
    candidate_sha256: &str,
    embedded_script_sha256: &str,
) -> Result<PracticeEvaluation> {
    let mut pinned_value: serde_json::Value = serde_json::from_str(PRACTICE_SCENARIO)
        .context("Invalid bundled Studio practice scenario")?;
    ensure!(
        pinned_value
            .get("schema_version")
            .and_then(serde_json::Value::as_u64)
            == Some(1),
        "Unsupported bundled Studio practice scenario schema"
    );
    pinned_value
        .as_object_mut()
        .context("Bundled Studio practice scenario must be an object")?
        .remove("schema_version");
    let pinned: runtime_receipt::Scenario =
        serde_json::from_value(pinned_value).context("Invalid bundled Studio practice scenario")?;
    let scenario = &request.scenario;
    ensure!(
        scenario.id == pinned.id
            && scenario.platform == pinned.platform
            && scenario.player_build == pinned.player_build
            && scenario.steps.len() == pinned.steps.len()
            && scenario
                .steps
                .iter()
                .zip(&pinned.steps)
                .all(|(given, required)| {
                    given.id == required.id
                        && given.kind == required.kind
                        && given.name == required.name
                        && given.value == required.value
                        && given.deadline_ms == required.deadline_ms
                }),
        "Studio practice request must use the bundled scenario gates"
    );

    let receipt = &mut request.receipt;
    let mut binding_issues = Vec::new();
    if scenario.candidate_sha256 != candidate_sha256 || receipt.candidate_sha256 != candidate_sha256
    {
        binding_issues.push("stale_candidate");
    }
    if scenario.effective_script_sha256 != embedded_script_sha256
        || receipt.effective_script_sha256 != embedded_script_sha256
    {
        binding_issues.push("embedded_script_digest_mismatch");
    }
    if !receipt.includes.is_empty() {
        binding_issues.push("unbound_script_includes");
    }
    if !receipt.runtime_errors.is_empty() {
        binding_issues.push("runtime_errors_observed");
    }
    let synthetic = receipt.source != "player";
    receipt.injected_diagnostics |= receipt.self_driver.is_some();
    // Validate the original receipt even when planned records are present.
    let mut receipt_evaluation = if receipt
        .events
        .iter()
        .any(|event| event.planned == Some(true))
    {
        runtime_receipt::evaluate(&request)?;
        request
            .receipt
            .events
            .retain(|event| event.planned != Some(true));
        runtime_receipt::evaluate(&request)?
    } else {
        runtime_receipt::evaluate(&request)?
    };
    if !binding_issues.is_empty() {
        receipt_evaluation.verdict = "rejected";
        receipt_evaluation.runtime_tested = false;
    }
    let verdict = receipt_evaluation.verdict;
    let evidence = if synthetic {
        "synthetic"
    } else if request.receipt.injected_diagnostics {
        "injected_diagnostic"
    } else if verdict == "replay_verified" {
        "independent_observations"
    } else {
        "unverified"
    };
    Ok(PracticeEvaluation {
        verdict,
        evidence,
        runtime_tested: verdict == "replay_verified",
        binding_issues,
        receipt_evaluation,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASSING_TRACE: &[u8] =
        include_bytes!("../../fixtures/studio/practice/runtime/cases/passing_trace.json");

    #[test]
    fn mock_and_injected_receipts_cannot_certify_practice() -> Result<()> {
        let mock = parse_request(PASSING_TRACE)?;
        let candidate = mock.scenario.candidate_sha256.clone();
        let script = mock.scenario.effective_script_sha256.clone();
        let report = evaluate(mock, &candidate, &script)?;
        assert_eq!(report.evidence, "synthetic");
        assert!(!report.runtime_tested);

        let mut diagnostic = parse_request(PASSING_TRACE)?;
        diagnostic.receipt.source = "player".into();
        diagnostic.receipt.injected_diagnostics = true;
        let report = evaluate(diagnostic, &candidate, &script)?;
        assert_eq!(report.verdict, "diagnostic_replay");
        assert!(!report.runtime_tested);
        Ok(())
    }

    #[test]
    fn requires_pinned_gates_and_current_script_and_observations() -> Result<()> {
        let mut receipt = parse_request(PASSING_TRACE)?;
        receipt.receipt.source = "player".into();
        let candidate = receipt.scenario.candidate_sha256.clone();
        let script = receipt.scenario.effective_script_sha256.clone();
        let report = evaluate(receipt, &candidate, &script)?;
        assert_eq!(report.evidence, "independent_observations");
        assert!(report.runtime_tested);

        let mut stale = parse_request(PASSING_TRACE)?;
        stale.receipt.source = "player".into();
        let report = evaluate(stale, &candidate, &"1".repeat(64))?;
        assert!(!report.runtime_tested);
        assert!(
            report
                .binding_issues
                .contains(&"embedded_script_digest_mismatch")
        );

        let mut planned = parse_request(PASSING_TRACE)?;
        planned.receipt.source = "player".into();
        planned.receipt.injected_diagnostics = true;
        planned
            .receipt
            .events
            .iter_mut()
            .filter(|event| event.name == "flipper_left_down")
            .for_each(|event| event.planned = Some(true));
        let report = evaluate(planned, &candidate, &script)?;
        assert!(!report.runtime_tested);
        assert_eq!(report.receipt_evaluation.missing_inputs, ["left_down"]);

        let mut missing_observation = parse_request(PASSING_TRACE)?;
        missing_observation.receipt.source = "player".into();
        missing_observation
            .receipt
            .events
            .retain(|event| event.name != "return_arrival");
        let report = evaluate(missing_observation, &candidate, &script)?;
        assert!(!report.runtime_tested);
        assert_eq!(report.receipt_evaluation.missing_observations, ["return"]);

        let mut bypass = parse_request(PASSING_TRACE)?;
        bypass.scenario.steps.pop();
        assert!(evaluate(bypass, &candidate, &script).is_err());
        Ok(())
    }
}
