use crate::{script_sources::Platform, structured_audit::Severity};
use anyhow::Context;
use anyhow::{Result, bail};
use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Write},
};

const MAX_CHECKS: usize = 1024;
const MAX_FINDINGS: usize = 10_000;
const MAX_CLI_INPUT_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub schema_version: u32,
    pub source_sha256: String,
    pub context: AnalysisContext,
    pub checks: Vec<CheckCoverage>,
    pub findings: Vec<Finding>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AnalysisContext {
    pub engine_sha256: String,
    pub catalog_sha256: String,
    pub analysis_config_sha256: String,
    pub profile_id: String,
    pub player_build: u32,
    pub platform: Platform,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CoverageStatus {
    Complete,
    Incomplete,
    Unsupported,
    Skipped,
    Error,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckCoverage {
    pub check_id: String,
    pub version: String,
    pub status: CoverageStatus,
    pub reason_code: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Finding {
    pub check_id: String,
    pub rule_id: String,
    pub finding_id: String,
    pub severity: Severity,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FindingStatus {
    New,
    Existing,
    Resolved,
    Unassessed,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct FindingChange {
    pub check_id: String,
    pub rule_id: String,
    pub finding_id: String,
    pub status: FindingStatus,
    pub base_severity: Option<Severity>,
    pub candidate_severity: Option<Severity>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CheckComparison {
    pub check_id: String,
    pub version: String,
    pub base_status: CoverageStatus,
    pub candidate_status: CoverageStatus,
    pub base_reason_code: Option<String>,
    pub candidate_reason_code: Option<String>,
    pub base_findings: usize,
    pub candidate_findings: usize,
}

#[derive(Debug, Default, Serialize, JsonSchema, PartialEq, Eq)]
pub struct FindingCounts {
    pub new: usize,
    pub existing: usize,
    pub resolved: usize,
    pub unassessed: usize,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Report {
    pub schema_version: u32,
    pub base_source_sha256: String,
    pub candidate_source_sha256: String,
    pub context: AnalysisContext,
    pub counts: FindingCounts,
    pub checks: Vec<CheckComparison>,
    pub findings: Vec<FindingChange>,
    pub comparison_only: bool,
    pub markdown: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub base: Snapshot,
    pub candidate: Snapshot,
}

type FindingKey = (String, String, String);

fn is_stable_id(value: &str) -> bool {
    value
        .as_bytes()
        .first()
        .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn is_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn is_stable_version(value: &str) -> bool {
    value
        .as_bytes()
        .first()
        .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        && value.len() <= 128
        && value.bytes().all(|byte| {
            byte.is_ascii_lowercase()
                || byte.is_ascii_digit()
                || matches!(byte, b'.' | b'-' | b'_' | b'+')
        })
}

fn validate_snapshot<'a>(
    snapshot: &'a Snapshot,
    label: &str,
) -> Result<BTreeMap<String, &'a CheckCoverage>> {
    if snapshot.schema_version != 1 {
        bail!(
            "{label} snapshot has unsupported schema version {}",
            snapshot.schema_version
        );
    }
    if !is_sha256(&snapshot.source_sha256) {
        bail!("{label} snapshot source_sha256 must be a lowercase SHA-256 digest");
    }
    if !is_sha256(&snapshot.context.engine_sha256) {
        bail!("{label} engine_sha256 must be a lowercase SHA-256 digest");
    }
    if !is_sha256(&snapshot.context.catalog_sha256) {
        bail!("{label} catalog_sha256 must be a lowercase SHA-256 digest");
    }
    if !is_sha256(&snapshot.context.analysis_config_sha256) {
        bail!("{label} analysis_config_sha256 must be a lowercase SHA-256 digest");
    }
    if !is_stable_id(&snapshot.context.profile_id) || snapshot.context.player_build == 0 {
        bail!("{label} snapshot has an invalid player profile");
    }
    if snapshot.checks.len() > MAX_CHECKS {
        bail!("{label} snapshot exceeds the {MAX_CHECKS}-check limit");
    }
    if snapshot.findings.len() > MAX_FINDINGS {
        bail!("{label} snapshot exceeds the {MAX_FINDINGS}-finding limit");
    }

    let mut checks = BTreeMap::new();
    for check in &snapshot.checks {
        if !is_stable_id(&check.check_id) {
            bail!("{label} snapshot has invalid check ID '{}'", check.check_id);
        }
        if !is_stable_version(&check.version) {
            bail!(
                "{label} snapshot has an invalid stable version for check '{}'",
                check.check_id
            );
        }
        if checks.insert(check.check_id.clone(), check).is_some() {
            bail!("{label} snapshot repeats check '{}'", check.check_id);
        }
        match (check.status, check.reason_code.as_deref()) {
            (CoverageStatus::Complete, None) => {}
            (CoverageStatus::Complete, Some(_)) => bail!(
                "{label} complete check '{}' must not have a reason code",
                check.check_id
            ),
            (_, Some(code)) if is_stable_id(code) => {}
            _ => bail!(
                "{label} incomplete, unsupported, skipped or errored checks require a stable reason code"
            ),
        }
    }

    let mut finding_ids = BTreeSet::new();
    for finding in &snapshot.findings {
        if !is_stable_id(&finding.check_id) || !is_stable_id(&finding.rule_id) {
            bail!("{label} snapshot contains an invalid finding check or rule ID");
        }
        if !is_sha256(&finding.finding_id) {
            bail!("{label} finding IDs must be lowercase SHA-256 digests");
        }
        if !finding_ids.insert((
            finding.check_id.clone(),
            finding.rule_id.clone(),
            finding.finding_id.clone(),
        )) {
            bail!("{label} snapshot repeats a finding identity");
        }
        let check = checks
            .get(&finding.check_id)
            .with_context(|| format!("{label} finding references an undeclared check"))?;
        if matches!(
            check.status,
            CoverageStatus::Skipped | CoverageStatus::Unsupported
        ) {
            bail!(
                "{label} finding references check '{}' marked {:?}",
                finding.check_id,
                check.status
            );
        }
    }
    Ok(checks)
}

fn finding_map(snapshot: &Snapshot) -> BTreeMap<FindingKey, &Finding> {
    snapshot
        .findings
        .iter()
        .map(|finding| {
            (
                (
                    finding.check_id.clone(),
                    finding.rule_id.clone(),
                    finding.finding_id.clone(),
                ),
                finding,
            )
        })
        .collect()
}

fn markdown_cell(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace(['\r', '\n'], " ")
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn build_markdown(
    base_source: &str,
    candidate_source: &str,
    context: &AnalysisContext,
    counts: &FindingCounts,
    checks: &[CheckComparison],
    findings: &[FindingChange],
) -> String {
    let mut markdown = format!(
        "# Compatibility finding comparison\n\n\
         - Report schema version: 1\n\
         - Base source SHA-256: `{base_source}`\n\
         - Candidate source SHA-256: `{candidate_source}`\n\
         - Player profile: `{}` (build {}, {})\n\
         - Rules catalog SHA-256: `{}`\n\
         - Analysis configuration SHA-256: `{}`\n\
         - Analysis engine SHA-256: `{}`\n\
         - Detector execution: not performed by this comparison\n\n\
         ## Summary\n\n\
         | New | Existing | Resolved | Unassessed |\n\
         | ---: | ---: | ---: | ---: |\n\
         | {} | {} | {} | {} |\n\n\
         ## Findings\n\n\
         | Status | Check | Rule | Finding | Severity (base → candidate) |\n\
         | --- | --- | --- | --- | --- |\n",
        markdown_cell(&context.profile_id),
        context.player_build,
        format!("{:?}", context.platform).to_lowercase(),
        context.catalog_sha256,
        context.analysis_config_sha256,
        context.engine_sha256,
        counts.new,
        counts.existing,
        counts.resolved,
        counts.unassessed,
    );
    if findings.is_empty() {
        markdown.push_str("| — | — | — | — | No findings in either snapshot |\n");
    } else {
        for finding in findings {
            let base_severity = finding
                .base_severity
                .map(|severity| format!("{severity:?}").to_lowercase())
                .unwrap_or_else(|| "—".into());
            let candidate_severity = finding
                .candidate_severity
                .map(|severity| format!("{severity:?}").to_lowercase())
                .unwrap_or_else(|| "—".into());
            markdown.push_str(&format!(
                "| {} | {} | {} | `{}` | {} → {} |\n",
                format!("{:?}", finding.status).to_lowercase(),
                markdown_cell(&finding.check_id),
                markdown_cell(&finding.rule_id),
                finding.finding_id,
                base_severity,
                candidate_severity,
            ));
        }
    }
    markdown.push_str(
        "\n## Coverage\n\n\
         | Check | Version | Base | Candidate | Base findings | Candidate findings | Notes |\n\
         | --- | --- | --- | --- | ---: | ---: | --- |\n",
    );
    if checks.is_empty() {
        markdown.push_str("| — | — | — | — | 0 | 0 | No checks declared |\n");
    } else {
        for check in checks {
            let notes = [
                check
                    .base_reason_code
                    .as_deref()
                    .map(|code| format!("base: {code}")),
                check
                    .candidate_reason_code
                    .as_deref()
                    .map(|code| format!("candidate: {code}")),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("; ");
            markdown.push_str(&format!(
                "| {} | {} | {} | {} | {} | {} | {} |\n",
                markdown_cell(&check.check_id),
                markdown_cell(&check.version),
                format!("{:?}", check.base_status).to_lowercase(),
                format!("{:?}", check.candidate_status).to_lowercase(),
                check.base_findings,
                check.candidate_findings,
                markdown_cell(&notes),
            ));
        }
    }
    markdown.push_str(
        "\nThis report compares caller-supplied snapshots. It does not execute detectors or independently verify their evidence.\n",
    );
    markdown
}

pub fn compare(base: Snapshot, candidate: Snapshot) -> Result<Report> {
    let base_checks = validate_snapshot(&base, "base")?;
    let candidate_checks = validate_snapshot(&candidate, "candidate")?;

    if base.context != candidate.context {
        bail!("base and candidate snapshots must use identical analysis context");
    }
    let base_check_versions: Vec<_> = base_checks
        .iter()
        .map(|(id, check)| (id, check.version.as_str()))
        .collect();
    let candidate_check_versions: Vec<_> = candidate_checks
        .iter()
        .map(|(id, check)| (id, check.version.as_str()))
        .collect();
    if base_check_versions != candidate_check_versions {
        bail!("base and candidate snapshots must declare identical checks and versions");
    }

    let base_findings = finding_map(&base);
    let candidate_findings = finding_map(&candidate);
    let all_keys: BTreeSet<_> = base_findings
        .keys()
        .chain(candidate_findings.keys())
        .cloned()
        .collect();
    let mut per_check = BTreeMap::<&str, (usize, usize)>::new();
    let mut counts = FindingCounts::default();
    let mut findings = Vec::with_capacity(all_keys.len());
    for key in all_keys {
        let base_finding = base_findings.get(&key).copied();
        let candidate_finding = candidate_findings.get(&key).copied();
        if let Some(finding) = base_finding {
            per_check.entry(&finding.check_id).or_default().0 += 1;
        }
        if let Some(finding) = candidate_finding {
            per_check.entry(&finding.check_id).or_default().1 += 1;
        }
        let status = match (base_finding, candidate_finding) {
            (Some(_), Some(_)) => FindingStatus::Existing,
            (None, Some(_)) => {
                if matches!(base_checks[&key.0].status, CoverageStatus::Complete) {
                    FindingStatus::New
                } else {
                    FindingStatus::Unassessed
                }
            }
            (Some(_), None) => {
                if matches!(candidate_checks[&key.0].status, CoverageStatus::Complete) {
                    FindingStatus::Resolved
                } else {
                    FindingStatus::Unassessed
                }
            }
            (None, None) => unreachable!(),
        };
        match status {
            FindingStatus::New => counts.new += 1,
            FindingStatus::Existing => counts.existing += 1,
            FindingStatus::Resolved => counts.resolved += 1,
            FindingStatus::Unassessed => counts.unassessed += 1,
        }
        findings.push(FindingChange {
            check_id: key.0,
            rule_id: key.1,
            finding_id: key.2,
            status,
            base_severity: base_finding.map(|finding| finding.severity),
            candidate_severity: candidate_finding.map(|finding| finding.severity),
        });
    }

    let mut checks = Vec::with_capacity(base_checks.len());
    for (check_id, base_check) in base_checks {
        let candidate_check = &candidate_checks[&check_id];
        let (base_findings, candidate_findings) = per_check
            .get(check_id.as_str())
            .copied()
            .unwrap_or_default();
        checks.push(CheckComparison {
            check_id: check_id.clone(),
            version: base_check.version.clone(),
            base_status: base_check.status,
            candidate_status: candidate_check.status,
            base_reason_code: base_check.reason_code.clone(),
            candidate_reason_code: candidate_check.reason_code.clone(),
            base_findings,
            candidate_findings,
        });
    }
    let markdown = build_markdown(
        &base.source_sha256,
        &candidate.source_sha256,
        &base.context,
        &counts,
        &checks,
        &findings,
    );
    Ok(Report {
        schema_version: 1,
        base_source_sha256: base.source_sha256,
        candidate_source_sha256: candidate.source_sha256,
        context: base.context,
        counts,
        checks,
        findings,
        comparison_only: true,
        markdown,
    })
}

enum CliFailure {
    InvalidInput(String),
    InputIo,
    OutputIo,
}

fn run_cli() -> std::result::Result<(), CliFailure> {
    let mut input = Vec::new();
    std::io::stdin()
        .take((MAX_CLI_INPUT_BYTES + 1) as u64)
        .read_to_end(&mut input)
        .map_err(|_| CliFailure::InputIo)?;
    if input.len() > MAX_CLI_INPUT_BYTES {
        return Err(CliFailure::InvalidInput(format!(
            "input exceeds the {MAX_CLI_INPUT_BYTES}-byte limit"
        )));
    }

    let request: Request = serde_json::from_slice(&input)
        .map_err(|error| CliFailure::InvalidInput(format!("invalid request JSON: {error}")))?;
    let report = compare(request.base, request.candidate)
        .map_err(|error| CliFailure::InvalidInput(error.to_string()))?;
    let output = serde_json::to_vec(&report).map_err(|_| CliFailure::OutputIo)?;
    let mut stdout = std::io::stdout().lock();
    stdout
        .write_all(&output)
        .and_then(|()| stdout.write_all(b"\n"))
        .and_then(|()| stdout.flush())
        .map_err(|_| CliFailure::OutputIo)
}

pub fn cli() -> u8 {
    match run_cli() {
        Ok(()) => 0,
        Err(CliFailure::InvalidInput(message)) => {
            eprintln!("VPX_COMPARE_INVALID_INPUT: {message}");
            2
        }
        Err(CliFailure::InputIo) => {
            eprintln!("VPX_COMPARE_INPUT_IO: unable to read stdin");
            3
        }
        Err(CliFailure::OutputIo) => {
            eprintln!("VPX_COMPARE_OUTPUT_IO: unable to write report to stdout");
            4
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn digest(byte: char) -> String {
        std::iter::repeat_n(byte, 64).collect()
    }

    fn finding(id: char) -> Finding {
        finding_for("script-apis", id)
    }

    fn finding_for(check_id: &str, id: char) -> Finding {
        Finding {
            check_id: check_id.into(),
            rule_id: "script-api-version".into(),
            finding_id: digest(id),
            severity: Severity::Warning,
        }
    }

    fn snapshot(source: char, status: CoverageStatus, findings: Vec<Finding>) -> Snapshot {
        Snapshot {
            schema_version: 1,
            source_sha256: digest(source),
            context: AnalysisContext {
                engine_sha256: digest('e'),
                catalog_sha256: digest('c'),
                analysis_config_sha256: digest('d'),
                profile_id: "vpx-7328".into(),
                player_build: 7328,
                platform: Platform::Windows,
            },
            checks: vec![CheckCoverage {
                check_id: "script-apis".into(),
                version: "1".into(),
                reason_code: (status != CoverageStatus::Complete)
                    .then(|| "coverage-incomplete".into()),
                status,
            }],
            findings,
        }
    }

    #[test]
    #[ignore = "generated maximum snapshot benchmark"]
    fn benchmark_compatibility_inventory() -> Result<()> {
        let mut base = snapshot('a', CoverageStatus::Complete, vec![]);
        for i in 1..MAX_CHECKS {
            base.checks.push(CheckCoverage {
                check_id: format!("check-{i}"),
                ..base.checks[0].clone()
            });
        }
        for i in 0..MAX_FINDINGS {
            base.findings.push(Finding {
                finding_id: format!("{i:064x}"),
                ..finding_for(&base.checks[i % MAX_CHECKS].check_id, 'a')
            });
        }
        let candidate = base.clone();
        let start = std::time::Instant::now();
        let report = compare(base, candidate)?;
        println!(
            "{MAX_CHECKS} checks, {MAX_FINDINGS} findings per side: {:?}",
            start.elapsed()
        );
        assert_eq!(report.counts.existing, MAX_FINDINGS);
        Ok(())
    }

    #[test]
    fn classifies_all_findings_and_never_resolves_after_coverage_loss() -> Result<()> {
        let mut base = snapshot(
            'a',
            CoverageStatus::Complete,
            vec![finding('1'), finding('2'), finding('3')],
        );
        let mut candidate = snapshot(
            'b',
            CoverageStatus::Incomplete,
            vec![finding('1'), finding('4')],
        );
        base.checks.push(CheckCoverage {
            check_id: "asset-audio".into(),
            version: "1".into(),
            status: CoverageStatus::Incomplete,
            reason_code: Some("input-incomplete".into()),
        });
        candidate.checks.push(CheckCoverage {
            check_id: "asset-audio".into(),
            version: "1".into(),
            status: CoverageStatus::Complete,
            reason_code: None,
        });
        candidate.findings.push(finding_for("asset-audio", '5'));
        let report = compare(base, candidate)?;
        assert_eq!(
            report
                .checks
                .iter()
                .map(|row| (row.base_findings, row.candidate_findings))
                .collect::<Vec<_>>(),
            [(0, 1), (3, 2)]
        );
        assert_eq!(
            report.counts,
            FindingCounts {
                new: 1,
                existing: 1,
                resolved: 0,
                unassessed: 3,
            }
        );
        assert!(report.findings.iter().any(|finding| {
            finding.finding_id == digest('2') && finding.status == FindingStatus::Unassessed
        }));
        assert!(report.findings.iter().any(|finding| {
            finding.finding_id == digest('3') && finding.status == FindingStatus::Unassessed
        }));
        assert!(report.findings.iter().any(|finding| {
            finding.finding_id == digest('4') && finding.status == FindingStatus::New
        }));
        assert!(report.findings.iter().any(|finding| {
            finding.finding_id == digest('5') && finding.status == FindingStatus::Unassessed
        }));
        Ok(())
    }

    #[test]
    fn produces_new_resolved_and_stable_sorted_outputs() -> Result<()> {
        let mut base = snapshot(
            'a',
            CoverageStatus::Complete,
            vec![finding('2'), finding('1')],
        );
        let mut candidate = snapshot(
            'b',
            CoverageStatus::Complete,
            vec![finding('3'), finding('1')],
        );
        let first = compare(base.clone(), candidate.clone())?;
        base.findings.reverse();
        candidate.findings.reverse();
        let second = compare(base, candidate)?;
        assert_eq!(first.counts.new, 1);
        assert_eq!(first.counts.existing, 1);
        assert_eq!(first.counts.resolved, 1);
        assert_eq!(first.markdown, second.markdown);
        assert_eq!(
            serde_json::to_string(&first)?,
            serde_json::to_string(&second)?
        );
        Ok(())
    }

    #[test]
    fn rejects_different_contexts_check_versions_and_duplicate_identities() {
        let base = snapshot('a', CoverageStatus::Complete, vec![finding('1')]);
        let mut candidate = snapshot('b', CoverageStatus::Complete, vec![]);
        candidate.context.catalog_sha256 = digest('d');
        assert!(compare(base.clone(), candidate).is_err());

        let mut candidate = snapshot('b', CoverageStatus::Complete, vec![]);
        candidate.context.analysis_config_sha256 = digest('a');
        assert!(compare(base.clone(), candidate).is_err());

        let mut candidate = snapshot('b', CoverageStatus::Complete, vec![]);
        candidate.checks[0].version = "2".into();
        assert!(compare(base.clone(), candidate).is_err());

        let mut invalid_version = base.clone();
        invalid_version.checks[0].version = "C:\\private\\path".into();
        assert!(
            compare(
                invalid_version,
                snapshot('b', CoverageStatus::Complete, vec![])
            )
            .is_err()
        );

        let mut duplicate = base.clone();
        duplicate.findings.push(finding('1'));
        assert!(compare(duplicate, snapshot('b', CoverageStatus::Complete, vec![])).is_err());
    }

    #[test]
    fn rejects_findings_without_assessed_check_entries() {
        let mut base = snapshot('a', CoverageStatus::Complete, vec![finding('1')]);
        base.checks.clear();
        assert!(compare(base, snapshot('b', CoverageStatus::Complete, vec![])).is_err());
    }

    #[test]
    fn retains_findings_from_error_checks_and_excludes_unreviewed_text_fields() -> Result<()> {
        let base = snapshot('a', CoverageStatus::Complete, vec![finding('1')]);
        let mut candidate = snapshot('b', CoverageStatus::Error, vec![finding('1')]);
        candidate.checks[0].reason_code = Some("partial-analysis-error".into());
        let report = compare(base, candidate)?;
        assert_eq!(report.counts.existing, 1);
        assert_eq!(report.checks[0].candidate_status, CoverageStatus::Error);

        let finding_with_extra_content = serde_json::json!({
            "check_id": "script-apis",
            "rule_id": "script-api-version",
            "finding_id": digest('1'),
            "severity": "warning",
            "source_text": "private table content"
        });
        assert!(serde_json::from_value::<Finding>(finding_with_extra_content).is_err());
        assert!(!report.markdown.contains("private table content"));
        Ok(())
    }

    #[test]
    fn empty_snapshots_render_rectangular_markdown_tables() -> Result<()> {
        let mut base = snapshot('a', CoverageStatus::Complete, vec![]);
        let mut candidate = snapshot('b', CoverageStatus::Complete, vec![]);
        base.checks.clear();
        candidate.checks.clear();
        let report = compare(base, candidate)?;
        assert!(
            report
                .markdown
                .contains("| — | — | — | — | No findings in either snapshot |")
        );
        assert!(
            report
                .markdown
                .contains("| — | — | — | — | 0 | 0 | No checks declared |")
        );
        Ok(())
    }
}
