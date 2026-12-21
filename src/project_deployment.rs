//! Separate, read-only deployment evidence for one verified candidate and player profile.

use crate::{
    change_plan::{fingerprint, sha},
    project::{
        ProjectCheckReport, ProjectLayout, ProjectWorkspace, directory_summary, read_regular,
    },
    project_provenance::{MAX_RECEIPT_BYTES, ToolIdentity, is_sha256, receipt_path},
    script_sources::{self, Identity, Profile, ScriptReport, ScriptRoots, SelectedScript},
};
use anyhow::{Result, bail};
use schemars::JsonSchema;
use serde::Serialize;
use std::path::Path;

#[derive(Debug, Serialize, JsonSchema)]
pub struct DeploymentStatus {
    pub schema_version: u32,
    pub project: String,
    pub build_status: String,
    pub status: &'static str,
    pub issues: Vec<&'static str>,
    pub deployment_sha256: Option<String>,
    pub record: Option<DeploymentRecord>,
    pub scripts: Option<ScriptReport>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DeploymentRecord {
    pub schema_version: u32,
    pub build_receipt_sha256: String,
    pub output_sha256: String,
    pub table: String,
    pub profile: Profile,
    pub search_policy_sha256: String,
    pub script_inventory_sha256: String,
    pub embedded: Identity,
    pub selected: SelectedScript,
    pub search_coverage_complete: bool,
    pub runtime_tested: bool,
}

pub fn status(
    projects: &ProjectWorkspace,
    project: &str,
    toolchain: Option<&ToolIdentity>,
    deployment: Option<(&Path, &str)>,
    profile: Profile,
    roots: &ScriptRoots,
    expected: Option<&str>,
) -> Result<DeploymentStatus> {
    if expected.is_some_and(|digest| !is_sha256(digest)) {
        bail!("Expected deployment identity must be a lowercase SHA-256");
    }
    let layout = projects.layout(project)?;
    let check = projects.check(project, toolchain)?;
    let mut status = DeploymentStatus {
        schema_version: 1,
        project: layout.relative_path.clone(),
        build_status: check.status.clone(),
        status: "incomplete",
        issues: Vec::new(),
        deployment_sha256: None,
        record: None,
        scripts: None,
    };
    let Some((build, receipt_sha256)) = check
        .build
        .as_ref()
        .zip(check.provenance.receipt_sha256.as_ref())
        .filter(|_| check.status == "passed")
    else {
        status.issues.push("required_build_validation_incomplete");
        return Ok(status);
    };
    let (table, table_name) = deployment.unwrap_or((&layout.build_output, &build.path));
    let scripts = match script_sources::resolve(table, table_name, profile, roots) {
        Ok(result) => result.report,
        Err(_) => {
            status.issues.push("deployment_table_unavailable");
            return Ok(status);
        }
    };
    if scripts.table_fingerprint != build.fingerprint {
        status.issues.push("deployment_table_differs_from_build");
    }
    if !scripts.coverage_complete || scripts.selected.is_none() {
        status.issues.push("script_search_incomplete");
    }
    if !inputs_stable(
        projects,
        project,
        &layout,
        &check,
        receipt_sha256,
        deployment.is_some(),
    ) {
        status.issues.push("build_changed_during_deployment_check");
    }
    if status.issues.is_empty() && !script_sources::deployment_stable(table, roots, &scripts) {
        status
            .issues
            .push("scripts_changed_during_deployment_check");
    }
    if status.issues.is_empty()
        && let (Some(embedded), Some(selected)) = (&scripts.embedded, &scripts.selected)
    {
        let record = DeploymentRecord {
            schema_version: 1,
            build_receipt_sha256: receipt_sha256.clone(),
            output_sha256: build.fingerprint.sha256.clone(),
            table: scripts.table.clone(),
            profile: scripts.profile.clone(),
            search_policy_sha256: scripts.search_policy_sha256.clone(),
            script_inventory_sha256: scripts.inventory_sha256.clone(),
            embedded: embedded.clone(),
            selected: selected.clone(),
            search_coverage_complete: scripts.coverage_complete,
            runtime_tested: false,
        };
        let digest = sha(&serde_json::to_vec(&record)?);
        status.status = match expected {
            Some(expected) if expected != digest => {
                status.issues.push("deployment_evidence_changed");
                "stale"
            }
            Some(_) => "verified",
            None => "recorded",
        };
        status.deployment_sha256 = Some(digest);
        status.record = Some(record);
    }
    status.scripts = Some(scripts);
    Ok(status)
}

fn inputs_stable(
    projects: &ProjectWorkspace,
    project: &str,
    layout: &ProjectLayout,
    check: &ProjectCheckReport,
    receipt_sha256: &str,
    separate_copy: bool,
) -> bool {
    let Some(receipt) = &check.provenance.receipt else {
        return false;
    };
    projects
        .snapshot(project)
        .is_ok_and(|(current, _, manifest)| {
            current.build_output == layout.build_output
                && manifest == receipt.evidence.manifest_sha256
                && match crate::project_provenance::project_identity(&current.root) {
                    Ok((repository_sha, project_path)) => {
                        receipt.evidence.repository_sha.as_deref()
                            == Some(repository_sha.as_str())
                            && (receipt.evidence.project_path.is_empty()
                                || receipt.evidence.project_path == project_path)
                    }
                    Err(_) => {
                        receipt.evidence.repository_sha.is_none()
                            && receipt.evidence.project_path.is_empty()
                    }
                }
                && directory_summary(&current.source_directory)
                    .is_ok_and(|summary| summary == receipt.evidence.source)
                // deployment_stable fingerprints the inspected table again.
                && (!separate_copy || fingerprint(&current.build_output)
                    .is_ok_and(|output| output == receipt.evidence.output))
                && read_regular(&receipt_path(&current), MAX_RECEIPT_BYTES)
                    .is_ok_and(|bytes| sha(&bytes) == receipt_sha256)
        })
}
