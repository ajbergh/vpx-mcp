//! Shared project build and headless table-review orchestration.
use crate::{
    backend::{Backend, Operation},
    change_plan, compatibility, compatibility_finding_diff, coverage_diff, field_diff, named_diff,
    project::{self, ProjectArtifactReport, ProjectCheckReport, ProjectWorkspace},
    project_provenance::{self, BuildEvidence, StructuralVerification, ToolIdentity},
    references,
    script_sources::RootStatus,
};
use anyhow::{Context, Result, bail};
use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

const PAGE_SIZE: usize = 100;
const MAX_REVIEW_PAGES: usize = 100;

pub async fn assemble_project(
    projects: &ProjectWorkspace,
    project_path: &str,
    backend: &Backend,
    toolchain: &ToolIdentity,
    target: &str,
    before_publish: impl FnOnce() -> Result<()> + Send + 'static,
) -> Result<ProjectArtifactReport> {
    if toolchain.vpxtool_version != project::VPXTOOL_PINNED_VERSION {
        bail!(
            "Project assembly requires VPXTool {}; found {}",
            project::VPXTOOL_PINNED_VERSION,
            toolchain.vpxtool_version
        );
    }
    let (layout, manifest, manifest_sha256) = projects.snapshot(project_path)?;
    if manifest.toolchain.vpxtool != toolchain.vpxtool_version {
        bail!("Project manifest VPXTool pin differs from the configured tool");
    }
    if manifest.toolchain.vpx_target != target {
        bail!("Project target differs from the explicitly requested target");
    }
    project::require_absent(&layout.build_output, "Project build destination")?;
    project::require_absent(&project_provenance::receipt_path(&layout), "Build receipt")?;
    let input_path = relative_path(&layout, &layout.source_directory)?;
    let output_path = relative_path(&layout, &layout.build_output)?;
    let staging = tempfile::Builder::new()
        .prefix(".vpx-project-assemble-")
        .tempdir_in(&layout.root)?;
    let candidate = staging.path().join("candidate.vpx");
    let staged_source = staging.path().join("source");
    let staged_for_copy = staged_source.clone();
    let source = layout.source_directory.clone();
    let root = layout.root.clone();
    let (source_summary, git_revision, repository_sha, project_path) =
        tokio::task::spawn_blocking(move || {
            let (repository_sha, project_path) = match project_provenance::project_identity(&root) {
                Ok((revision, path)) => (Some(revision), path),
                Err(_) => (None, String::new()),
            };
            let git_revision = repository_sha.clone();
            let source_summary = project::stage_source(&source, &staged_for_copy)?;
            Ok::<_, anyhow::Error>((source_summary, git_revision, repository_sha, project_path))
        })
        .await??;
    let assembled = backend
        .run(
            Operation::Assemble,
            &[staged_source.clone(), candidate.clone()],
        )
        .await?;
    require_command_success(&assembled, "assemble")?;
    let output = change_plan::fingerprint(&candidate)?;
    let verification = backend
        .run(Operation::Verify, std::slice::from_ref(&candidate))
        .await?;
    require_command_success(&verification, "verify")?;
    let executable = backend.executable().to_owned();
    let expected_toolchain = toolchain.clone();
    let workspace = projects.clone();
    let candidate_path = candidate.clone();
    let staged_source_path = staged_source.clone();
    let output_path_owned = output_path.clone();
    let target_owned = target.to_owned();
    let project_path_for_evidence = project_path.clone();
    let (format, output) = tokio::task::spawn_blocking(move || {
        let verification =
            StructuralVerification::verify(&candidate_path, &verification.stdout, &output)?;
        if project::directory_summary(&staged_source_path)? != source_summary {
            bail!("Staged source changed during assembly");
        }
        let script = change_plan::fingerprint(&staged_source_path.join("script.vbs"))?;
        let format = verification.native_vpx_format;
        let evidence = BuildEvidence {
            project_name: manifest.project.name,
            project_version: manifest.project.version,
            vpx_target: target_owned,
            git_revision,
            repository_sha,
            project_path: project_path_for_evidence,
            manifest_sha256,
            source: source_summary,
            embedded_script_sha256: script.sha256,
            output_path: output_path_owned,
            output: output.clone(),
            toolchain: expected_toolchain.clone(),
            verification,
            runtime_tested: false,
        };
        let prepared = workspace.prepare_build(&layout, &candidate_path, evidence)?;
        prepared.publish(|| {
            if ToolIdentity::capture(&executable, expected_toolchain.vpxtool_version.clone())?
                != expected_toolchain
            {
                bail!("Toolchain changed during assembly");
            }
            before_publish()
        })?;
        Ok::<_, anyhow::Error>((format, output))
    })
    .await??;
    let provenance_path = PathBuf::from(&output_path)
        .with_file_name("provenance.json")
        .to_string_lossy()
        .replace('\\', "/");
    Ok(ProjectArtifactReport {
        schema_version: 1,
        operation: "assemble".into(),
        project_path: project_path.into(),
        input_path,
        output_path,
        vpxtool_version: toolchain.vpxtool_version.clone(),
        file_count: 1,
        total_bytes: output.bytes,
        sha256: output.sha256,
        verification: format!(
            "Canonical receipt published; VPXTool and native checks verified format {format}"
        ),
        provenance_path,
    })
}

pub fn check_project(
    projects: &ProjectWorkspace,
    project_path: &str,
    executable: &Path,
    vpxtool_version: Option<String>,
    target: Option<&str>,
) -> Result<ProjectCheckReport> {
    let (_, manifest, _) = projects.snapshot(project_path)?;
    if target.is_some_and(|target| manifest.toolchain.vpx_target != target) {
        bail!("Project target differs from the explicitly requested target");
    }
    let toolchain = vpxtool_version
        .map(|version| ToolIdentity::capture(executable, version))
        .transpose()?;
    projects.check(project_path, toolchain.as_ref())
}

fn relative_path(layout: &project::ProjectLayout, path: &Path) -> Result<String> {
    path.strip_prefix(&layout.root)
        .context("Project output escaped its workspace")
        .map(|path| path.to_string_lossy().replace('\\', "/"))
}

pub(crate) fn require_command_success(
    report: &crate::backend::CommandReport,
    operation: &str,
) -> Result<()> {
    if !report.exit_success || report.truncated {
        bail!(
            "VPXTool {operation} failed or returned truncated output (exit code {:?})",
            report.exit_code
        );
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetProfile {
    pub id: String,
    pub player_build: u32,
    pub platform: crate::script_sources::Platform,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct BuildIdentity {
    pub project: String,
    pub revision: Option<String>,
    pub repository_sha: Option<String>,
    pub project_path: String,
    pub target: String,
    pub manifest_sha256: String,
    pub source_sha256: String,
    pub embedded_script_sha256: String,
    pub vpxtool_sha256: String,
    pub engine_sha256: String,
    pub output_sha256: String,
    pub receipt_sha256: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SettingChange {
    pub field: String,
    pub before: Value,
    pub after: Value,
    pub percent_change: Option<f64>,
    pub zero_baseline: bool,
    pub classification: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ObjectFieldReview {
    pub name: String,
    pub status: String,
    pub truncated: bool,
    pub total_changed_fields: usize,
    pub changes: Vec<crate::field_diff::Change>,
    pub next_index: Option<usize>,
    pub coverage: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DependencyDelta {
    pub identity: String,
    pub status: String,
    pub base: Option<references::UnifiedEdge>,
    pub candidate: Option<references::UnifiedEdge>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DependencyReview {
    pub base_total: usize,
    pub candidate_total: usize,
    pub changes: Vec<DependencyDelta>,
    pub base_truncated: bool,
    pub candidate_truncated: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct EffectiveScriptIdentity {
    pub selected_sha256: Option<String>,
    pub selected_bytes: Option<usize>,
    pub embedded_sha256: Option<String>,
    pub origin: Option<String>,
    pub root_alias: Option<String>,
    pub search_step: Option<String>,
    pub relative_file: Option<String>,
    pub search_policy_sha256: String,
    pub inventory_sha256: String,
    pub coverage_complete: bool,
    pub root_evidence: Vec<crate::script_sources::ScriptRootEvidence>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ContextEvidence {
    pub id: String,
    pub status: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewContext {
    pub schema_version: u32,
    pub id: String,
    pub mandatory_evidence: Vec<ContextEvidence>,
    pub external_inputs: Vec<String>,
    pub package_profile_complete: bool,
    pub candidate_authorized: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct TableReviewReport {
    pub schema_version: u32,
    pub policy_outcome: String,
    pub exit_code: u8,
    pub target: String,
    pub profile: TargetProfile,
    pub base: BuildIdentity,
    pub candidate: BuildIdentity,
    pub coverage_pages: Vec<coverage_diff::Report>,
    pub object_fields: Vec<ObjectFieldReview>,
    pub dependencies: DependencyReview,
    pub effective_scripts: [EffectiveScriptIdentity; 2],
    pub compatibility: compatibility_finding_diff::Report,
    pub setting_changes: Vec<SettingChange>,
    pub expected_scope: Vec<String>,
    pub scope_drift: Vec<String>,
    pub unknowns: Vec<String>,
    pub evidence_truncated: bool,
    pub context: ReviewContext,
    pub markdown: String,
}

pub struct CompareOptions<'a> {
    pub target: &'a str,
    pub profile: TargetProfile,
    pub expected_scope: &'a [String],
    pub object_name: Option<&'a str>,
    pub context: &'a str,
    pub application_root: Option<&'a str>,
    pub preferences_root: Option<&'a str>,
    pub base_roots: &'a crate::script_sources::ScriptRoots,
    pub candidate_roots: &'a crate::script_sources::ScriptRoots,
    pub release_metadata_declared: bool,
    pub maintainer_approval_declared: bool,
}

pub fn compare_tables(
    base: &Path,
    candidate: &Path,
    base_check: &ProjectCheckReport,
    candidate_check: &ProjectCheckReport,
    options: CompareOptions<'_>,
) -> Result<TableReviewReport> {
    let base_identity = build_identity(base_check)?;
    let candidate_identity = build_identity(candidate_check)?;
    if base_identity.target != options.target || candidate_identity.target != options.target {
        bail!("Project build target does not match the requested comparison target");
    }

    let mut coverage_pages = Vec::new();
    let mut start_index = 0;
    let mut coverage_truncated = false;
    for _ in 0..MAX_REVIEW_PAGES {
        let report = coverage_diff::compare(
            base,
            candidate,
            options.object_name,
            &coverage_diff::Query {
                start_index: Some(start_index),
                limit: Some(PAGE_SIZE),
            },
        )?;
        let next = [
            report.native_streams.next_index,
            report.named_objects.next_index,
            report.named_assets.next_index,
            report
                .selected_object_fields
                .as_ref()
                .and_then(|fields| fields.next_index),
        ]
        .into_iter()
        .flatten()
        .min();
        coverage_pages.push(report);
        match next {
            Some(next) if next > start_index => start_index = next,
            Some(_) => {
                coverage_truncated = true;
                break;
            }
            None => break,
        }
    }
    if coverage_pages.last().is_some_and(|page| {
        page.native_streams.next_index.is_some()
            || page.named_objects.next_index.is_some()
            || page.named_assets.next_index.is_some()
            || page
                .selected_object_fields
                .as_ref()
                .is_some_and(|fields| fields.next_index.is_some())
    }) {
        coverage_truncated = true;
    }
    let object_fields = compare_all_object_fields(base, candidate)?;
    let (base_dependencies, base_dependency_truncated) = dependencies(base)?;
    let (candidate_dependencies, candidate_dependency_truncated) = dependencies(candidate)?;
    let dependencies = dependency_diff(
        &base_dependencies,
        &candidate_dependencies,
        base_dependency_truncated,
        candidate_dependency_truncated,
    )?;

    let base_analysis = compatibility_analysis(
        base,
        &options.profile,
        options.application_root,
        options.preferences_root,
        options.base_roots,
    )?;
    let candidate_analysis = compatibility_analysis(
        candidate,
        &options.profile,
        options.application_root,
        options.preferences_root,
        options.candidate_roots,
    )?;
    let base_analysis_complete = base_analysis.complete;
    let candidate_analysis_complete = candidate_analysis.complete;
    let base_profile = base_analysis
        .profiles
        .into_iter()
        .next()
        .context("Compatibility analysis returned no base profile")?;
    let candidate_profile = candidate_analysis
        .profiles
        .into_iter()
        .next()
        .context("Compatibility analysis returned no candidate profile")?;
    let compatibility = compatibility_finding_diff::compare(
        base_profile.snapshot.clone(),
        candidate_profile.snapshot.clone(),
    )?;
    let effective_scripts = [
        effective_script(&base_profile),
        effective_script(&candidate_profile),
    ];
    if effective_scripts[0].embedded_sha256.as_deref()
        != Some(base_identity.embedded_script_sha256.as_str())
        || effective_scripts[1].embedded_sha256.as_deref()
            != Some(candidate_identity.embedded_script_sha256.as_str())
    {
        bail!("Effective-script evidence differs from the verified build receipt");
    }

    let expected: BTreeSet<_> = options.expected_scope.iter().cloned().collect();
    let setting_changes = coverage_pages
        .first()
        .map(|page| page.native_streams.setting_changes.as_slice())
        .unwrap_or_default()
        .iter()
        .map(|change| {
            let before = change.before.clone();
            let after = change.after.clone();
            let (percent_change, zero_baseline) = percent_change(&before, &after);
            SettingChange {
                field: change.field.clone(),
                before,
                after,
                percent_change,
                zero_baseline,
                classification: if expected.contains(&format!("setting:{}", change.field)) {
                    "in_scope".into()
                } else {
                    "scope_drift".into()
                },
            }
        })
        .collect::<Vec<_>>();
    let mut scope_drift = Vec::new();
    for setting in &setting_changes {
        if setting.classification == "scope_drift" {
            scope_drift.push(format!("setting:{}", setting.field));
        }
    }
    for page in &coverage_pages {
        for row in &page.named_objects.rows {
            if row.status != "unchanged"
                && !expected.contains(&format!("object:{}", row.match_name))
            {
                scope_drift.push(format!("object:{}", row.match_name));
            }
        }
        for row in &page.named_assets.rows {
            if row.status != "unchanged" {
                let kind = match row.kind {
                    named_diff::Kind::Image => "image",
                    named_diff::Kind::Sound => "sound",
                    named_diff::Kind::Object => "object",
                };
                let item = format!("asset:{kind}:{}", row.match_name);
                if !expected.contains(&item) {
                    scope_drift.push(item);
                }
            }
        }
    }
    for dependency in &dependencies.changes {
        if !expected.contains(&format!("dependency:{}", dependency.identity)) {
            scope_drift.push(format!("dependency:{}", dependency.identity));
        }
    }
    if effective_scripts[0].selected_sha256 != effective_scripts[1].selected_sha256
        && !expected.contains("script:effective")
    {
        scope_drift.push("script:effective".into());
    }
    scope_drift.sort();
    scope_drift.dedup();

    let setting_truncated = coverage_pages
        .first()
        .is_some_and(|page| page.native_streams.settings_may_be_truncated);
    let stream_path_truncated = coverage_pages.iter().any(|page| {
        page.native_streams
            .changes
            .iter()
            .any(|change| change.path_truncated)
    });
    let named_identity_truncated = coverage_pages.iter().any(|page| {
        page.named_objects.rows.iter().any(named_row_truncated)
            || page.named_assets.rows.iter().any(named_row_truncated)
    });

    let mut unknowns = vec![
        "Dynamic script behavior and gameplay are not executed or certified.".into(),
        "Unmodeled native records remain unknown even when stored stream coverage is complete."
            .into(),
    ];
    if compatibility.counts.unassessed > 0 {
        unknowns.push(format!(
            "{} compatibility findings are unassessed because coverage differs or is incomplete.",
            compatibility.counts.unassessed
        ));
    }
    if !base_profile.scripts.coverage_complete || !candidate_profile.scripts.coverage_complete {
        unknowns.push("Effective-script selection or its search inventory is incomplete.".into());
    }
    if object_fields.iter().any(|field| field.status != "complete") {
        unknowns.push("One or more object field comparisons are unsupported or truncated.".into());
    }
    if named_identity_truncated {
        unknowns.push(
            "One or more object or asset names were truncated, so scope matching is incomplete."
                .into(),
        );
    }
    if stream_path_truncated {
        unknowns.push("One or more native stream paths were truncated.".into());
    }
    if coverage_truncated || dependencies.base_truncated || dependencies.candidate_truncated {
        unknowns.push("One or more review detail lists remain paginated or truncated.".into());
    }
    if setting_truncated {
        unknowns.push("One or more native settings may be truncated.".into());
    }
    if coverage_pages.first().is_some_and(|page| {
        page.named_objects.counts.ambiguous > 0 || page.named_assets.counts.ambiguous > 0
    }) {
        unknowns.push(
            "Duplicate or empty object and asset identities prevent unambiguous pairing.".into(),
        );
    }

    let dependency_truncated = dependencies.base_truncated || dependencies.candidate_truncated;
    let object_fields_truncated = object_fields.iter().any(|field| field.truncated);
    let evidence_truncated = coverage_truncated
        || dependency_truncated
        || setting_truncated
        || stream_path_truncated
        || named_identity_truncated
        || object_fields_truncated;
    let mandatory_incomplete = coverage_truncated
        || dependencies.base_truncated
        || dependencies.candidate_truncated
        || !base_analysis_complete
        || !candidate_analysis_complete
        || compatibility.counts.unassessed > 0
        || !base_profile.scripts.coverage_complete
        || !candidate_profile.scripts.coverage_complete
        || object_fields.iter().any(|field| field.status != "complete")
        || named_identity_truncated
        || stream_path_truncated
        || coverage_pages.first().is_none_or(|page| {
            setting_truncated
                || page.named_objects.counts.ambiguous > 0
                || page.named_assets.counts.ambiguous > 0
        });
    let context_id = match options.context {
        "source" | "build" | "deployment" | "release" => options.context,
        _ => return Err(anyhow::anyhow!("Unsupported review context")),
    };
    let source_complete = base_identity.source_sha256.len() == 64
        && candidate_identity.source_sha256.len() == 64
        && base_identity.manifest_sha256.len() == 64
        && candidate_identity.manifest_sha256.len() == 64;
    let build_receipts_complete =
        base_identity.receipt_sha256.len() == 64 && candidate_identity.receipt_sha256.len() == 64;
    let build_complete = build_receipts_complete && !mandatory_incomplete;
    let roots_observed = |analysis: &compatibility::Analysis| {
        ["application", "preferences"].into_iter().all(|role| {
            analysis.scripts.root_evidence.iter().any(|root| {
                root.role == role
                    && root.status == RootStatus::Observed
                    && root.script_count.is_some_and(|count| count > 0)
            })
        })
    };
    let selected_from_package_root = |analysis: &compatibility::Analysis| {
        analysis
            .scripts
            .selected
            .as_ref()
            .and_then(|selected| selected.location.as_ref())
            .is_some_and(|location| {
                location.root_alias.is_some()
                    && matches!(
                        location.search_step.as_str(),
                        "application"
                            | "application_user"
                            | "application_scripts"
                            | "application_tables"
                            | "preferences"
                            | "preferences_user"
                            | "preferences_scripts"
                    )
            })
    };
    let effective_script_complete = base_profile.scripts.coverage_complete
        && candidate_profile.scripts.coverage_complete
        && roots_observed(&base_profile)
        && roots_observed(&candidate_profile)
        && selected_from_package_root(&base_profile)
        && selected_from_package_root(&candidate_profile);
    let deployment_complete = source_complete
        && build_receipts_complete
        && effective_script_complete
        && !mandatory_incomplete;
    let release_complete = deployment_complete
        && options.release_metadata_declared
        && options.maintainer_approval_declared;
    let package_profile_complete = match context_id {
        "source" => source_complete,
        "build" => build_complete,
        "deployment" => deployment_complete,
        "release" => release_complete,
        _ => false,
    };
    let evidence_status = |id: &str, complete: bool| ContextEvidence {
        id: id.into(),
        status: if complete { "observed" } else { "missing" }.into(),
        detail: if complete {
            "Declared evidence is available for this context."
        } else {
            "Required evidence is absent or incomplete."
        }
        .into(),
    };
    let mandatory_evidence = match context_id {
        "source" => vec![
            evidence_status("source-tree", source_complete),
            evidence_status("manifest", source_complete),
            evidence_status("comparison-evidence", !mandatory_incomplete),
        ],
        "build" => vec![
            evidence_status("source-tree", source_complete),
            evidence_status("clean-build", build_receipts_complete),
            evidence_status("build-receipt", build_receipts_complete),
            evidence_status("comparison-evidence", !mandatory_incomplete),
        ],
        "deployment" => vec![
            evidence_status("source-tree", source_complete),
            evidence_status("clean-build", build_receipts_complete),
            evidence_status("comparison-evidence", !mandatory_incomplete),
            evidence_status("effective-script-search", effective_script_complete),
            root_context_evidence(
                "application-root-base",
                &base_profile.scripts,
                "application",
            ),
            root_context_evidence(
                "preferences-root-base",
                &base_profile.scripts,
                "preferences",
            ),
            root_context_evidence(
                "application-root-candidate",
                &candidate_profile.scripts,
                "application",
            ),
            root_context_evidence(
                "preferences-root-candidate",
                &candidate_profile.scripts,
                "preferences",
            ),
        ],
        "release" => vec![
            evidence_status("deployment", deployment_complete),
            evidence_status("comparison-evidence", !mandatory_incomplete),
            evidence_status("release-metadata", options.release_metadata_declared),
            evidence_status("maintainer-approval", options.maintainer_approval_declared),
        ],
        _ => Vec::new(),
    };
    let external_inputs = match context_id {
        "source" => vec!["vpxtool".into()],
        "build" => vec!["vpxtool".into(), "rust-toolchain".into()],
        "deployment" => vec![
            "vpxtool".into(),
            "application-root".into(),
            "preferences-root".into(),
        ],
        "release" => vec![
            "vpxtool".into(),
            "application-root".into(),
            "preferences-root".into(),
            "release-rights".into(),
            "maintainer-approval".into(),
        ],
        _ => Vec::new(),
    };
    let context_mandatory_incomplete = match context_id {
        "source" | "build" => !package_profile_complete,
        "deployment" => !deployment_complete,
        "release" => !release_complete,
        _ => true,
    };
    let mandatory_incomplete = mandatory_incomplete || context_mandatory_incomplete;
    let policy_outcome = if mandatory_incomplete {
        "incomplete_evidence"
    } else if !scope_drift.is_empty() {
        "scope_drift"
    } else if compatibility.counts.new > 0 {
        "review_required"
    } else {
        "review_ready"
    };
    let exit_code = match policy_outcome {
        "incomplete_evidence" => 3,
        "scope_drift" | "review_required" => 1,
        _ => 0,
    };
    let mut report = TableReviewReport {
        schema_version: 1,
        policy_outcome: policy_outcome.into(),
        exit_code,
        target: options.target.into(),
        profile: options.profile,
        base: base_identity,
        candidate: candidate_identity,
        coverage_pages,
        object_fields,
        dependencies,
        effective_scripts,
        compatibility,
        setting_changes,
        expected_scope: options.expected_scope.to_vec(),
        scope_drift,
        unknowns,
        evidence_truncated,
        context: ReviewContext {
            schema_version: 1,
            id: context_id.into(),
            mandatory_evidence,
            external_inputs,
            package_profile_complete,
            candidate_authorized: policy_outcome == "review_ready"
                && package_profile_complete
                && matches!(context_id, "deployment" | "release"),
        },
        markdown: String::new(),
    };
    report.markdown = render_markdown(&report);
    Ok(report)
}

fn named_row_truncated(row: &named_diff::Row) -> bool {
    row.match_name_truncated
        || row.before.as_ref().is_some_and(|slot| slot.name_truncated)
        || row.after.as_ref().is_some_and(|slot| slot.name_truncated)
}

fn build_identity(report: &ProjectCheckReport) -> Result<BuildIdentity> {
    let receipt = report
        .provenance
        .receipt
        .as_ref()
        .context("Verified canonical build receipt is missing")?;
    let evidence = &receipt.evidence;
    if receipt.schema_version != 2
        || receipt.producer != project_provenance::RECEIPT_PRODUCER
        || report.status != "passed"
        || report.provenance.status != "verified"
    {
        bail!("Project build is not backed by a verified canonical receipt");
    }
    Ok(BuildIdentity {
        project: evidence.project_name.clone(),
        revision: evidence.git_revision.clone(),
        repository_sha: evidence.repository_sha.clone(),
        project_path: evidence.project_path.clone(),
        target: evidence.vpx_target.clone(),
        manifest_sha256: evidence.manifest_sha256.clone(),
        source_sha256: evidence.source.sha256.clone(),
        embedded_script_sha256: evidence.embedded_script_sha256.clone(),
        vpxtool_sha256: evidence.toolchain.vpxtool.sha256.clone(),
        engine_sha256: evidence.toolchain.vpx_mcp.sha256.clone(),
        output_sha256: evidence.output.sha256.clone(),
        receipt_sha256: report
            .provenance
            .receipt_sha256
            .clone()
            .context("Build receipt digest is unavailable")?,
    })
}

fn percent_change(before: &Value, after: &Value) -> (Option<f64>, bool) {
    let (Some(before), Some(after)) = (before.as_f64(), after.as_f64()) else {
        return (None, false);
    };
    if before == 0.0 {
        return (None, true);
    }
    let percent = ((after - before) / before.abs()) * 100.0;
    (percent.is_finite().then_some(percent), false)
}

fn effective_script(analysis: &compatibility::Analysis) -> EffectiveScriptIdentity {
    let selected = analysis.scripts.selected.as_ref();
    let location = selected.and_then(|script| script.location.as_ref());
    EffectiveScriptIdentity {
        selected_sha256: selected.map(|script| script.identity.sha256.clone()),
        selected_bytes: selected.map(|script| script.identity.bytes),
        embedded_sha256: analysis
            .scripts
            .embedded
            .as_ref()
            .map(|identity| identity.sha256.clone()),
        origin: selected.map(|script| format!("{:?}", script.origin).to_ascii_lowercase()),
        root_alias: location.and_then(|location| location.root_alias.clone()),
        search_step: location.map(|location| location.search_step.clone()),
        relative_file: location.map(|location| location.relative_file.clone()),
        search_policy_sha256: analysis.scripts.search_policy_sha256.clone(),
        inventory_sha256: analysis.scripts.inventory_sha256.clone(),
        coverage_complete: analysis.scripts.coverage_complete,
        root_evidence: analysis.scripts.root_evidence.clone(),
    }
}

fn root_context_evidence(
    id: &str,
    scripts: &crate::script_sources::ScriptReport,
    role: &str,
) -> ContextEvidence {
    let root = scripts.root_evidence.iter().find(|root| root.role == role);
    let (status, detail) = match root.map(|root| &root.status) {
        Some(RootStatus::Observed) => ("observed", "Bounded script inventory was inspected."),
        Some(RootStatus::ObservedEmpty) => (
            "observed_empty",
            "The bounded search root was inspected and contains no scripts.",
        ),
        Some(RootStatus::Unconfigured) => ("missing", "No search-root alias was configured."),
        Some(RootStatus::Missing) => ("missing", "The configured search root does not exist."),
        Some(RootStatus::Unavailable) => (
            "unavailable",
            "The configured search root could not be inspected.",
        ),
        Some(RootStatus::LimitExceeded) => (
            "unavailable",
            "The configured search root exceeds inspection limits.",
        ),
        None => ("missing", "No search-root evidence was produced."),
    };
    ContextEvidence {
        id: id.into(),
        status: status.into(),
        detail: detail.into(),
    }
}

fn compatibility_analysis(
    table: &Path,
    profile: &TargetProfile,
    application_root: Option<&str>,
    preferences_root: Option<&str>,
    roots: &crate::script_sources::ScriptRoots,
) -> Result<compatibility::Report> {
    let name = table
        .file_name()
        .and_then(|name| name.to_str())
        .context("Candidate table must have a Unicode filename")?;
    compatibility::analyze_with_roots(
        table,
        compatibility::Request {
            schema_version: 1,
            path: name.into(),
            profiles: vec![crate::script_sources::Profile {
                id: profile.id.clone(),
                player_build: profile.player_build,
                platform: profile.platform,
                application_root: application_root.map(str::to_owned),
                preferences_root: preferences_root.map(str::to_owned),
            }],
            detectors: Vec::new(),
            domain: None,
            severity: None,
            offset: 0,
            limit: Some(40),
        },
        roots,
    )
}

fn compare_all_object_fields(base: &Path, candidate: &Path) -> Result<Vec<ObjectFieldReview>> {
    let before = object_names(base)?;
    let after = object_names(candidate)?;
    let mut reviews = Vec::new();
    for (key, (name, before_count)) in &before {
        let after_count = after.get(key).map_or(0, |(_, count)| *count);
        if *before_count != 1 || after_count != 1 {
            continue;
        }
        let mut start = 0;
        let mut changes = Vec::new();
        let mut total_changed_fields = 0;
        let mut coverage = String::new();
        let mut incomplete = false;
        let mut truncated = false;
        let mut next_index = None;
        for page_index in 0..MAX_REVIEW_PAGES {
            let comparison = field_diff::compare(
                base,
                candidate,
                name,
                &field_diff::Query {
                    start_index: Some(start),
                    limit: Some(PAGE_SIZE),
                },
            )?;
            total_changed_fields = comparison.total_changed_fields;
            coverage = comparison.coverage.clone();
            if !comparison.selected_fields_compared {
                incomplete = true;
            }
            if comparison.before.properties_truncated || comparison.after.properties_truncated {
                incomplete = true;
                truncated = true;
            }
            changes.extend(comparison.changes);
            match comparison.next_index {
                Some(next) if next > start => {
                    start = next;
                    if page_index + 1 == MAX_REVIEW_PAGES {
                        incomplete = true;
                        truncated = true;
                        next_index = Some(next);
                    }
                }
                Some(next) => {
                    incomplete = true;
                    truncated = true;
                    next_index = Some(next);
                    break;
                }
                None => break,
            }
        }
        reviews.push(ObjectFieldReview {
            name: name.clone(),
            status: if incomplete || truncated {
                "incomplete"
            } else {
                "complete"
            }
            .into(),
            truncated,
            total_changed_fields,
            changes,
            next_index,
            coverage,
        });
    }
    Ok(reviews)
}

fn object_names(path: &Path) -> Result<BTreeMap<String, (String, usize)>> {
    let items = vpin::vpx::open(path)?.read_gameitems()?;
    let mut result = BTreeMap::new();
    for item in items {
        let name = item.name().to_owned();
        let entry = result.entry(name.to_ascii_lowercase()).or_insert((name, 0));
        entry.1 += 1;
    }
    Ok(result)
}

fn dependencies(path: &Path) -> Result<(Vec<references::UnifiedEdge>, bool)> {
    let mut start = 0;
    let mut edges = Vec::new();
    for _ in 0..MAX_REVIEW_PAGES {
        let page = references::unified(
            path,
            &references::UnifiedQuery {
                start_index: Some(start),
                limit: Some(PAGE_SIZE),
                ..Default::default()
            },
        )?;
        let next = page.next_index;
        edges.extend(page.edges);
        match next {
            Some(next) if next > start => start = next,
            Some(_) => return Ok((edges, true)),
            None => return Ok((edges, false)),
        }
    }
    Ok((edges, true))
}

fn dependency_key(edge: &references::UnifiedEdge) -> Result<String> {
    Ok(serde_json::to_string(&(
        &edge.evidence,
        &edge.source_kind,
        &edge.source_name,
        &edge.relation,
        &edge.detail,
        &edge.target_kind,
        &edge.target_name,
    ))?)
}

fn dependency_diff(
    before: &[references::UnifiedEdge],
    after: &[references::UnifiedEdge],
    base_pagination_truncated: bool,
    candidate_pagination_truncated: bool,
) -> Result<DependencyReview> {
    let base_truncated = base_pagination_truncated || before.iter().any(|edge| edge.truncated);
    let candidate_truncated =
        candidate_pagination_truncated || after.iter().any(|edge| edge.truncated);
    let mut old = BTreeMap::<String, Vec<&references::UnifiedEdge>>::new();
    let mut new = BTreeMap::<String, Vec<&references::UnifiedEdge>>::new();
    for edge in before {
        old.entry(dependency_key(edge)?).or_default().push(edge);
    }
    for edge in after {
        new.entry(dependency_key(edge)?).or_default().push(edge);
    }
    let keys: BTreeSet<_> = old.keys().chain(new.keys()).cloned().collect();
    let mut changes = Vec::new();
    for identity in keys {
        let left = old.remove(&identity).unwrap_or_default();
        let right = new.remove(&identity).unwrap_or_default();
        for index in 0..left.len().max(right.len()) {
            let base_edge = left.get(index).copied();
            let candidate_edge = right.get(index).copied();
            let status = match (base_edge, candidate_edge) {
                (Some(before), Some(after))
                    if before.resolution != after.resolution
                        || before.candidate_count != after.candidate_count =>
                {
                    "modified"
                }
                (Some(_), Some(_)) => continue,
                (Some(_), None) => "removed",
                (None, Some(_)) => "added",
                (None, None) => continue,
            };
            changes.push(DependencyDelta {
                identity: identity.clone(),
                status: status.into(),
                base: base_edge.cloned(),
                candidate: candidate_edge.cloned(),
            });
        }
    }
    Ok(DependencyReview {
        base_total: before.len(),
        candidate_total: after.len(),
        changes,
        base_truncated,
        candidate_truncated,
    })
}

fn render_markdown(report: &TableReviewReport) -> String {
    let mut markdown = format!(
        "# Headless table review\n\n- Outcome: **{}** (exit {})\n- Context: {} (package profile complete: {}, candidate authorized: {})\n- Target: {}\n- Base source: `{}`\n- Candidate source: `{}`\n- Base output: `{}`\n- Candidate output: `{}`\n- Runtime tested: no\n",
        report.policy_outcome,
        report.exit_code,
        report.context.id,
        report.context.package_profile_complete,
        report.context.candidate_authorized,
        markdown_code(&report.target),
        report.base.source_sha256,
        report.candidate.source_sha256,
        report.base.output_sha256,
        report.candidate.output_sha256,
    );
    markdown.push_str("\n## Native settings\n\n| Property | Before | After | Change | Scope |\n| --- | ---: | ---: | ---: | --- |\n");
    for change in &report.setting_changes {
        let delta = change.percent_change.map_or_else(
            || {
                if change.zero_baseline {
                    "undefined (zero baseline)".into()
                } else {
                    "not numeric".into()
                }
            },
            |percent| format!("{percent:+.0}%"),
        );
        markdown.push_str(&format!(
            "| {} | {} | {} | {} | {} |\n",
            markdown_table_code(&change.field),
            markdown_table_code(&display_value(&change.before)),
            markdown_table_code(&display_value(&change.after)),
            delta,
            change.classification,
        ));
    }
    markdown.push_str("\n## Compatibility findings\n\n| New | Existing | Resolved | Unassessed |\n| ---: | ---: | ---: | ---: |\n");
    markdown.push_str(&format!(
        "| {} | {} | {} | {} |\n",
        report.compatibility.counts.new,
        report.compatibility.counts.existing,
        report.compatibility.counts.resolved,
        report.compatibility.counts.unassessed,
    ));
    markdown.push_str("\n## Scope drift\n\n");
    if report.scope_drift.is_empty() {
        markdown.push_str("None detected against the declared expected scope.\n");
    } else {
        for change in &report.scope_drift {
            markdown.push_str(&format!("- {}\n", markdown_code(change)));
        }
    }
    markdown.push_str("\n## Unknowns and limits\n\n");
    for unknown in &report.unknowns {
        markdown.push_str(&format!("- {}\n", markdown_code(unknown)));
    }
    markdown.push_str(
        "\nStatic review only. Table scripts are not executed. The output is not gameplay, editor, player, or cabinet certification.\n",
    );
    markdown
}

fn display_value(value: &Value) -> String {
    value
        .as_f64()
        .map_or_else(|| value.to_string(), |number| format!("{number:.3}"))
}

fn markdown_code(value: &str) -> String {
    let value = value.replace(['\r', '\n'], " ");
    let longest_backtick_run = value
        .split(|character| character != '`')
        .map(str::len)
        .max()
        .unwrap_or_default();
    let delimiter = "`".repeat(longest_backtick_run + 1);
    let padded = value.starts_with(' ')
        || value.ends_with(' ')
        || value.starts_with('`')
        || value.ends_with('`');
    let content = if padded { format!(" {value} ") } else { value };
    format!("{delimiter}{content}{delimiter}")
}

fn markdown_table_code(value: &str) -> String {
    let value = value
        .replace(['\r', '\n'], " ")
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('|', "&#124;");
    format!("<code>{value}</code>")
}

#[derive(Debug, Serialize)]
struct ProjectCommandReport {
    schema_version: u32,
    policy_outcome: String,
    exit_code: u8,
    target: String,
    artifact: Option<ProjectArtifactReport>,
    check: ProjectCheckReport,
    context: ReviewContext,
    markdown: String,
}

enum CliError {
    Invalid(String),
    Execution(anyhow::Error),
    Output(anyhow::Error),
}

pub async fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    match run_cli(args).await {
        Ok(code) => code,
        Err(CliError::Invalid(message)) => {
            eprintln!("VPX_TABLE_REVIEW_INVALID_INPUT: {message}");
            2
        }
        Err(CliError::Execution(error)) => {
            eprintln!("VPX_TABLE_REVIEW_EXECUTION_ERROR: {error:#}");
            4
        }
        Err(CliError::Output(error)) => {
            eprintln!("VPX_TABLE_REVIEW_OUTPUT_ERROR: {error:#}");
            4
        }
    }
}

async fn run_cli(args: Vec<std::ffi::OsString>) -> std::result::Result<u8, CliError> {
    let (command, values) = parse_args(args)?;
    warn_legacy_vpxtool_option(values.contains_key("vpxtool"));
    let target = required(&values, "target")?.to_owned();
    let json_path = required_path(&values, "json")?;
    let markdown_path = required_path(&values, "markdown")?;
    ensure_distinct_outputs(&json_path, &markdown_path).map_err(CliError::Invalid)?;
    match command.as_str() {
        "build" | "check" => {
            required_path(&values, "project")?;
        }
        "compare" => {
            required_path(&values, "base")?;
            required_path(&values, "candidate")?;
            parse_profile(&values)?;
        }
        _ => {
            return Err(CliError::Invalid(
                "expected one of: build, check, compare".into(),
            ));
        }
    }
    let (backend, toolchain) = trusted_backend().await.map_err(CliError::Execution)?;

    match command.as_str() {
        "build" | "check" => {
            let root = required_path(&values, "project")?;
            if values.contains_key("checkout") != values.contains_key("revision") {
                return Err(CliError::Invalid(
                    "--checkout and --revision must be supplied together".into(),
                ));
            }
            if let (Some(checkout), Some(revision)) =
                (values.get("checkout"), values.get("revision"))
            {
                let checkout = PathBuf::from(&checkout[0]);
                project_provenance::git_revision_for_checkout(&checkout, &root, &revision[0])
                    .map_err(CliError::Execution)?;
            }
            let (projects, project_path) =
                ProjectWorkspace::from_project_root(&root).map_err(CliError::Execution)?;
            if !values.contains_key("checkout") {
                let layout = projects
                    .layout(&project_path)
                    .map_err(CliError::Execution)?;
                if let Ok((_revision, relative_path)) =
                    project_provenance::project_identity(&layout.root)
                {
                    if !relative_path.is_empty() {
                        return Err(CliError::Invalid(
                            "nested projects require --checkout and --revision".into(),
                        ));
                    }
                }
            }
            let artifact = if command == "build" {
                Some(
                    assemble_project(
                        &projects,
                        &project_path,
                        &backend,
                        &toolchain,
                        &target,
                        || Ok(()),
                    )
                    .await
                    .map_err(CliError::Execution)?,
                )
            } else {
                None
            };
            let check = check_project(
                &projects,
                &project_path,
                backend.executable(),
                Some(toolchain.vpxtool_version.clone()),
                Some(&target),
            )
            .map_err(CliError::Execution)?;
            let (policy_outcome, exit_code) = project_policy(&check);
            let markdown = check.markdown.clone();
            let context_id = values
                .get("context")
                .and_then(|values| values.first())
                .map(String::as_str)
                .unwrap_or("source");
            if !matches!(context_id, "source" | "build" | "deployment" | "release") {
                return Err(CliError::Invalid(
                    "--context must be source, build, deployment, or release".into(),
                ));
            }
            let app_declared = values
                .get("application-root")
                .and_then(|values| values.first())
                .is_some();
            let prefs_declared = values
                .get("preferences-root")
                .and_then(|values| values.first())
                .is_some();
            let release_declared = values.contains_key("release-manifest");
            let approval_declared = values.contains_key("release-approved");
            let source_complete = check.status == "passed";
            let build_complete = check.status == "passed"
                && check.build_state == crate::project::BuildState::Verified;
            let deployment_complete = build_complete && app_declared && prefs_declared;
            let release_complete = deployment_complete && release_declared && approval_declared;
            let package_profile_complete = match context_id {
                "source" => source_complete,
                "build" => build_complete,
                "deployment" => deployment_complete,
                "release" => release_complete,
                _ => false,
            };
            let mandatory_evidence = match context_id {
                "source" => vec![],
                "build" => vec![ContextEvidence {
                    id: "clean-build".into(),
                    status: if build_complete {
                        "observed"
                    } else {
                        "missing"
                    }
                    .into(),
                    detail: "Clean build and structural verification evidence.".into(),
                }],
                "deployment" => vec![ContextEvidence {
                    id: "effective-script-search".into(),
                    status: if deployment_complete {
                        "observed"
                    } else {
                        "missing"
                    }
                    .into(),
                    detail: "Application, preferences and effective-script evidence.".into(),
                }],
                "release" => vec![
                    ContextEvidence {
                        id: "release-metadata".into(),
                        status: if release_declared {
                            "observed"
                        } else {
                            "missing"
                        }
                        .into(),
                        detail: "Release rights and package metadata.".into(),
                    },
                    ContextEvidence {
                        id: "maintainer-approval".into(),
                        status: if approval_declared {
                            "observed"
                        } else {
                            "missing"
                        }
                        .into(),
                        detail: "Independent maintainer approval.".into(),
                    },
                ],
                _ => vec![],
            };
            let context = ReviewContext {
                schema_version: 1,
                id: context_id.into(),
                mandatory_evidence,
                external_inputs: match context_id {
                    "deployment" => vec!["application-root".into(), "preferences-root".into()],
                    "release" => vec!["release-rights".into(), "maintainer-approval".into()],
                    _ => vec![],
                },
                package_profile_complete,
                candidate_authorized: matches!(context_id, "deployment" | "release")
                    && package_profile_complete
                    && policy_outcome == "passed",
            };
            let report = ProjectCommandReport {
                schema_version: 1,
                policy_outcome: policy_outcome.into(),
                exit_code,
                target,
                artifact,
                check,
                context,
                markdown,
            };
            write_reports(&json_path, &markdown_path, &report, &report.markdown)
                .map_err(CliError::Output)?;
            Ok(exit_code)
        }
        "compare" => {
            let base_root = required_path(&values, "base")?;
            let candidate_root = required_path(&values, "candidate")?;
            for (checkout_key, revision_key, project_root) in [
                ("base-checkout", "base-revision", &base_root),
                ("candidate-checkout", "candidate-revision", &candidate_root),
            ] {
                if values.contains_key(checkout_key) != values.contains_key(revision_key) {
                    return Err(CliError::Invalid(format!(
                        "--{checkout_key} and --{revision_key} must be supplied together"
                    )));
                }
                if let (Some(checkout), Some(revision)) =
                    (values.get(checkout_key), values.get(revision_key))
                {
                    project_provenance::git_revision_for_checkout(
                        &PathBuf::from(&checkout[0]),
                        project_root,
                        &revision[0],
                    )
                    .map_err(CliError::Execution)?;
                }
                if !values.contains_key(checkout_key) {
                    if let Ok((_, relative_path)) =
                        project_provenance::project_identity(project_root)
                    {
                        if !relative_path.is_empty() {
                            return Err(CliError::Invalid(format!(
                                "nested projects require --{checkout_key} and --{revision_key}"
                            )));
                        }
                    }
                }
            }
            let (base_workspace, base_path) =
                ProjectWorkspace::from_project_root(&base_root).map_err(CliError::Execution)?;
            let (candidate_workspace, candidate_path) =
                ProjectWorkspace::from_project_root(&candidate_root)
                    .map_err(CliError::Execution)?;
            if base_workspace
                .snapshot(&base_path)
                .map_err(CliError::Execution)?
                .0
                .root
                == candidate_workspace
                    .snapshot(&candidate_path)
                    .map_err(CliError::Execution)?
                    .0
                    .root
            {
                return Err(CliError::Invalid(
                    "base and candidate must be distinct project roots".into(),
                ));
            }
            require_clean_build_root(&base_workspace, &base_path).map_err(CliError::Execution)?;
            require_clean_build_root(&candidate_workspace, &candidate_path)
                .map_err(CliError::Execution)?;
            let profile = parse_profile(&values)?;
            let scopes = values.get("scope").cloned().unwrap_or_default();
            let object_name = values.get("object-name").and_then(|names| names.first());
            let context = values
                .get("context")
                .and_then(|values| values.first())
                .map(String::as_str)
                .unwrap_or("source");
            if !matches!(context, "source" | "build" | "deployment" | "release") {
                return Err(CliError::Invalid(
                    "--context must be source, build, deployment, or release".into(),
                ));
            }
            let application_root = values
                .get("application-root")
                .and_then(|values| values.first())
                .map(String::as_str);
            let preferences_root = values
                .get("preferences-root")
                .and_then(|values| values.first())
                .map(String::as_str);
            let base_application_path = values
                .get("base-application-root")
                .and_then(|values| values.first())
                .map(PathBuf::from);
            let base_preferences_path = values
                .get("base-preferences-root")
                .and_then(|values| values.first())
                .map(PathBuf::from);
            let candidate_application_path = values
                .get("candidate-application-root")
                .and_then(|values| values.first())
                .map(PathBuf::from);
            let candidate_preferences_path = values
                .get("candidate-preferences-root")
                .and_then(|values| values.first())
                .map(PathBuf::from);
            let bounded_roots = base_application_path.is_some()
                || base_preferences_path.is_some()
                || candidate_application_path.is_some()
                || candidate_preferences_path.is_some();
            if bounded_roots && (application_root.is_some() || preferences_root.is_some()) {
                return Err(CliError::Invalid(
                    "generic search-root aliases cannot be combined with bounded roots".into(),
                ));
            }
            let application_root = if bounded_roots {
                (base_application_path.is_some() || candidate_application_path.is_some())
                    .then_some("application")
            } else {
                application_root
            };
            let preferences_root = if bounded_roots {
                (base_preferences_path.is_some() || candidate_preferences_path.is_some())
                    .then_some("preferences")
            } else {
                preferences_root
            };
            let base_roots =
                compare_script_roots(bounded_roots, base_application_path, base_preferences_path)?;
            let candidate_roots = compare_script_roots(
                bounded_roots,
                candidate_application_path,
                candidate_preferences_path,
            )?;
            let release_metadata_declared = values.contains_key("release-manifest");
            let maintainer_approval_declared = values.contains_key("release-approved");
            let _base_artifact = assemble_project(
                &base_workspace,
                &base_path,
                &backend,
                &toolchain,
                &target,
                || Ok(()),
            )
            .await
            .map_err(CliError::Execution)?;
            let _candidate_artifact = assemble_project(
                &candidate_workspace,
                &candidate_path,
                &backend,
                &toolchain,
                &target,
                || Ok(()),
            )
            .await
            .map_err(CliError::Execution)?;
            let base_check = check_project(
                &base_workspace,
                &base_path,
                backend.executable(),
                Some(toolchain.vpxtool_version.clone()),
                Some(&target),
            )
            .map_err(CliError::Execution)?;
            let candidate_check = check_project(
                &candidate_workspace,
                &candidate_path,
                backend.executable(),
                Some(toolchain.vpxtool_version.clone()),
                Some(&target),
            )
            .map_err(CliError::Execution)?;
            if base_check.status != "passed" || candidate_check.status != "passed" {
                return Err(CliError::Execution(anyhow::anyhow!(
                    "Build integrity check failed for at least one root"
                )));
            }
            let base_table = base_workspace
                .snapshot(&base_path)
                .map_err(CliError::Execution)?
                .0
                .build_output;
            let candidate_table = candidate_workspace
                .snapshot(&candidate_path)
                .map_err(CliError::Execution)?
                .0
                .build_output;
            let report = compare_tables(
                &base_table,
                &candidate_table,
                &base_check,
                &candidate_check,
                CompareOptions {
                    target: &target,
                    profile,
                    expected_scope: &scopes,
                    object_name: object_name.map(String::as_str),
                    context,
                    application_root,
                    preferences_root,
                    base_roots: &base_roots,
                    candidate_roots: &candidate_roots,
                    release_metadata_declared,
                    maintainer_approval_declared,
                },
            )
            .map_err(CliError::Execution)?;
            write_reports(&json_path, &markdown_path, &report, &report.markdown)
                .map_err(CliError::Output)?;
            Ok(report.exit_code)
        }
        _ => Err(CliError::Invalid(
            "expected one of: build, check, compare".into(),
        )),
    }
}

fn parse_args(
    args: Vec<std::ffi::OsString>,
) -> std::result::Result<(String, BTreeMap<String, Vec<String>>), CliError> {
    let mut args = args.into_iter();
    let command = args
        .next()
        .and_then(|value| value.into_string().ok())
        .ok_or_else(|| CliError::Invalid("missing table-review action".into()))?;
    let mut values = BTreeMap::<String, Vec<String>>::new();
    while let Some(key) = args.next() {
        let key = key
            .into_string()
            .map_err(|_| CliError::Invalid("options must be Unicode".into()))?;
        let Some(key) = key.strip_prefix("--") else {
            return Err(CliError::Invalid(format!("unexpected argument {key}")));
        };
        let value = args
            .next()
            .and_then(|value| value.into_string().ok())
            .ok_or_else(|| CliError::Invalid(format!("--{key} requires a value")))?;
        if key.is_empty() || (key != "scope" && values.contains_key(key)) {
            return Err(CliError::Invalid(format!(
                "duplicate or invalid option --{key}"
            )));
        }
        values.entry(key.into()).or_default().push(value);
    }
    let allowed: &[&str] = match command.as_str() {
        "build" | "check" => &[
            "project",
            "checkout",
            "revision",
            "vpxtool",
            "target",
            "json",
            "markdown",
            "context",
            "application-root",
            "preferences-root",
            "release-manifest",
            "release-approved",
        ],
        "compare" => &[
            "base",
            "candidate",
            "base-checkout",
            "base-revision",
            "candidate-checkout",
            "candidate-revision",
            "vpxtool",
            "target",
            "profile-id",
            "player-build",
            "platform",
            "json",
            "markdown",
            "scope",
            "object-name",
            "context",
            "application-root",
            "preferences-root",
            "base-application-root",
            "base-preferences-root",
            "candidate-application-root",
            "candidate-preferences-root",
            "release-manifest",
            "release-approved",
        ],
        _ => &[],
    };
    if let Some(key) = values.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(CliError::Invalid(format!("unknown option --{key}")));
    }
    Ok((command, values))
}

fn compare_script_roots(
    bounded: bool,
    application: Option<PathBuf>,
    preferences: Option<PathBuf>,
) -> std::result::Result<crate::script_sources::ScriptRoots, CliError> {
    if bounded {
        let mut roots = BTreeMap::new();
        if let Some(path) = application {
            roots.insert("application".into(), path);
        }
        if let Some(path) = preferences {
            roots.insert("preferences".into(), path);
        }
        crate::script_sources::ScriptRoots::from_map(roots)
            .map_err(|error| CliError::Invalid(error.to_string()))
    } else {
        crate::script_sources::ScriptRoots::from_env()
            .map_err(|error| CliError::Invalid(error.to_string()))
    }
}

fn required<'a>(
    values: &'a BTreeMap<String, Vec<String>>,
    key: &str,
) -> std::result::Result<&'a str, CliError> {
    values
        .get(key)
        .and_then(|values| values.first())
        .map(String::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| CliError::Invalid(format!("--{key} is required")))
}

fn required_path(
    values: &BTreeMap<String, Vec<String>>,
    key: &str,
) -> std::result::Result<PathBuf, CliError> {
    Ok(PathBuf::from(required(values, key)?))
}

fn parse_profile(
    values: &BTreeMap<String, Vec<String>>,
) -> std::result::Result<TargetProfile, CliError> {
    let player_build = required(values, "player-build")?
        .parse::<u32>()
        .map_err(|_| CliError::Invalid("--player-build must be a positive integer".into()))?;
    if player_build == 0 {
        return Err(CliError::Invalid(
            "--player-build must be a positive integer".into(),
        ));
    }
    let id = required(values, "profile-id")?;
    if id.is_empty()
        || id.len() > 64
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        || id.starts_with('-')
    {
        return Err(CliError::Invalid(
            "--profile-id must be 1–64 lowercase letters, digits, or hyphens and cannot start with a hyphen".into(),
        ));
    }
    let platform = match required(values, "platform")? {
        "windows" => crate::script_sources::Platform::Windows,
        "linux" => crate::script_sources::Platform::Linux,
        "macos" => crate::script_sources::Platform::Macos,
        _ => {
            return Err(CliError::Invalid(
                "--platform must be windows, linux, or macos".into(),
            ));
        }
    };
    Ok(TargetProfile {
        id: id.into(),
        player_build,
        platform,
    })
}

pub(crate) fn warn_legacy_vpxtool_option(supplied: bool) {
    if supplied {
        eprintln!("--vpxtool is deprecated and ignored. This command uses the embedded VPXTool.");
    }
}

pub(crate) async fn trusted_backend() -> Result<(Backend, ToolIdentity)> {
    let backend = Backend::new()?;
    let version = backend.run(Operation::Version, &[]).await?;
    if !version.exit_success || version.truncated {
        bail!("VPXTool version probe failed or was truncated");
    }
    let version = crate::doctor::extract_version(&version.stdout)
        .context("VPXTool returned an unrecognized version")?;
    if version != project::VPXTOOL_PINNED_VERSION {
        bail!(
            "VPXTool {} is installed; this workflow requires {}",
            version,
            project::VPXTOOL_PINNED_VERSION
        );
    }
    let executable = backend.executable().to_owned();
    let toolchain =
        tokio::task::spawn_blocking(move || ToolIdentity::capture(&executable, version)).await??;
    Ok((backend, toolchain))
}

fn require_clean_build_root(projects: &ProjectWorkspace, project_path: &str) -> Result<()> {
    let layout = projects.snapshot(project_path)?.0;
    match fs::symlink_metadata(
        layout
            .build_output
            .parent()
            .context("Missing build directory")?,
    ) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Ok(_) => bail!("Compare requires clean roots without an existing build directory"),
        Err(error) => Err(error.into()),
    }
}

fn project_policy(check: &ProjectCheckReport) -> (&'static str, u8) {
    if check.status == "passed" && check.build_state == project::BuildState::Verified {
        ("verified", 0)
    } else if check.status == "failed" {
        ("integrity_failure", 1)
    } else {
        ("incomplete_evidence", 3)
    }
}

fn ensure_distinct_outputs(json: &Path, markdown: &Path) -> std::result::Result<(), String> {
    if json == markdown {
        return Err("--json and --markdown must name different files".into());
    }
    for path in [json, markdown] {
        if path.exists() {
            return Err(format!(
                "report destination already exists: {}",
                path.display()
            ));
        }
    }
    Ok(())
}

fn write_reports<T: Serialize>(
    json_path: &Path,
    markdown_path: &Path,
    value: &T,
    markdown: &str,
) -> Result<()> {
    use std::io::Write;
    let json_bytes = serde_json::to_vec_pretty(value)?;
    let mut json_file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(json_path)
        .with_context(|| format!("Cannot create JSON report {}", json_path.display()))?;
    json_file.write_all(&json_bytes)?;
    json_file.write_all(b"\n")?;
    json_file.sync_all()?;
    let mut markdown_file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(markdown_path)
        .with_context(|| format!("Cannot create Markdown report {}", markdown_path.display()))?;
    markdown_file.write_all(markdown.as_bytes())?;
    markdown_file.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        change_plan::Fingerprint,
        project::{
            BuildState, DirectorySummary, ProjectBuildSummary, ProjectLifecycle,
            ProjectToolVersions,
        },
        project_provenance::{BuildReceipt, ReceiptReport},
    };

    #[test]
    fn friction_golden_preserves_raw_values_and_zero_baselines() -> Result<()> {
        let vector: Value = serde_json::from_slice(include_bytes!(
            "../tests/golden/table-review-friction-v1.json"
        ))?;
        let before = vector["before"].as_f64().context("missing before value")?;
        let after = vector["after"].as_f64().context("missing after value")?;
        let (percent, zero_baseline) = percent_change(&vector["before"], &vector["after"]);
        let percent = percent.context("nonzero friction baseline should have a percentage")?;
        assert_eq!(percent, vector["percent_change"].as_f64().unwrap());
        assert_eq!(
            format!("{percent:+.0}%"),
            vector["markdown_change"].as_str().unwrap()
        );
        assert_eq!(before, f64::from(0.075_f32));
        assert_eq!(after, f64::from(0.120_f32));
        assert!(!zero_baseline);

        let (percent, zero_baseline) = percent_change(
            &vector["zero_baseline"]["before"],
            &vector["zero_baseline"]["after"],
        );
        assert!(percent.is_none());
        assert!(zero_baseline);
        Ok(())
    }

    #[test]
    fn friction_review_keeps_binary_and_source_identities_separate_and_reports_sidecar_drift()
    -> Result<()> {
        let root = tempfile::tempdir()?;
        let base_dir = root.path().join("base");
        let candidate_dir = root.path().join("candidate");
        fs::create_dir_all(&base_dir)?;
        fs::create_dir_all(&candidate_dir)?;
        let base = base_dir.join("Table.vpx");
        let candidate = candidate_dir.join("Table.vpx");
        vpin::vpx::new_minimal_vpx(&base)?;
        let mut table = vpin::vpx::read(&base)?;
        table.gamedata.friction = 0.075;
        vpin::vpx::write(&base, &table)?;
        table.gamedata.friction = 0.120;
        vpin::vpx::write(&candidate, &table)?;

        let source = DirectorySummary {
            file_count: 2,
            total_bytes: 2,
            sha256: "b".repeat(64),
        };
        let base_check = fixture_check("base", &base, source.clone())?;
        let candidate_check = fixture_check("candidate", &candidate, source)?;
        let expected_scope = vec!["setting:friction".into()];
        let profile = TargetProfile {
            id: "review-windows-7328".into(),
            player_build: 7328,
            platform: crate::script_sources::Platform::Windows,
        };
        let report = compare_tables(
            &base,
            &candidate,
            &base_check,
            &candidate_check,
            CompareOptions {
                target: "10.9",
                profile: profile.clone(),
                expected_scope: &expected_scope,
                object_name: None,
                context: "source",
                application_root: None,
                preferences_root: None,
                base_roots: &crate::script_sources::ScriptRoots::default(),
                candidate_roots: &crate::script_sources::ScriptRoots::default(),
                release_metadata_declared: false,
                maintainer_approval_declared: false,
            },
        )?;
        assert_eq!(report.base.source_sha256, report.candidate.source_sha256);
        assert_ne!(report.base.output_sha256, report.candidate.output_sha256);
        assert_eq!(report.compatibility.counts.new, 0);
        let friction = report
            .setting_changes
            .iter()
            .find(|change| change.field == "friction")
            .context("native comparison omitted friction")?;
        assert_eq!(friction.before, serde_json::json!(f64::from(0.075_f32)));
        assert_eq!(friction.after, serde_json::json!(f64::from(0.120_f32)));
        assert!((friction.percent_change.unwrap() - 60.0).abs() < 0.00002);
        assert!(report.markdown.contains(
            "| <code>friction</code> | <code>0.075</code> | <code>0.120</code> | +60% |"
        ));

        fs::write(base_dir.join("Table.vbs"), "Dim firstName\r\n")?;
        fs::write(candidate_dir.join("Table.vbs"), "Dim secondName\r\n")?;
        let sidecar_report = compare_tables(
            &base,
            &candidate,
            &base_check,
            &candidate_check,
            CompareOptions {
                target: "10.9",
                profile,
                expected_scope: &expected_scope,
                object_name: None,
                context: "source",
                application_root: None,
                preferences_root: None,
                base_roots: &crate::script_sources::ScriptRoots::default(),
                candidate_roots: &crate::script_sources::ScriptRoots::default(),
                release_metadata_declared: false,
                maintainer_approval_declared: false,
            },
        )?;
        assert_ne!(
            sidecar_report.effective_scripts[0].selected_sha256,
            sidecar_report.effective_scripts[1].selected_sha256
        );
        assert!(
            sidecar_report
                .scope_drift
                .contains(&"script:effective".into())
        );
        Ok(())
    }

    #[test]
    fn paginated_native_and_object_evidence_is_collected_across_pages() -> Result<()> {
        let root = tempfile::tempdir()?;
        let base_dir = root.path().join("base");
        let candidate_dir = root.path().join("candidate");
        fs::create_dir_all(&base_dir)?;
        fs::create_dir_all(&candidate_dir)?;
        let base = base_dir.join("Table.vpx");
        let candidate = candidate_dir.join("Table.vpx");
        vpin::vpx::new_minimal_vpx(&base)?;
        let mut table = vpin::vpx::read(&base)?;
        use vpin::vpx::gameitem::{GameItemEnum, flipper::Flipper};
        for index in 0..=PAGE_SIZE {
            let mut item = Flipper::default();
            item.name = format!("Generated Flipper {index:03}");
            table.add_game_item(GameItemEnum::Flipper(item));
        }
        vpin::vpx::write(&candidate, &table)?;
        let source = DirectorySummary {
            file_count: 2,
            total_bytes: 2,
            sha256: "b".repeat(64),
        };
        let base_check = fixture_check("base", &base, source.clone())?;
        let candidate_check = fixture_check("candidate", &candidate, source)?;
        let report = compare_tables(
            &base,
            &candidate,
            &base_check,
            &candidate_check,
            CompareOptions {
                target: "10.9",
                profile: TargetProfile {
                    id: "review-windows-7328".into(),
                    player_build: 7328,
                    platform: crate::script_sources::Platform::Windows,
                },
                expected_scope: &[],
                object_name: None,
                context: "source",
                application_root: None,
                preferences_root: None,
                base_roots: &crate::script_sources::ScriptRoots::default(),
                candidate_roots: &crate::script_sources::ScriptRoots::default(),
                release_metadata_declared: false,
                maintainer_approval_declared: false,
            },
        )?;
        assert!(report.coverage_pages.len() > 1);
        assert!(!report.evidence_truncated);
        assert_eq!(
            report
                .coverage_pages
                .iter()
                .map(|page| page.named_objects.rows.len())
                .sum::<usize>(),
            PAGE_SIZE + 1
        );
        Ok(())
    }

    #[test]
    fn cli_rejects_duplicate_and_malformed_inputs() {
        let duplicate = parse_args(
            ["build", "--project", "one", "--project", "two"]
                .into_iter()
                .map(std::ffi::OsString::from)
                .collect(),
        );
        assert!(matches!(duplicate, Err(CliError::Invalid(_))));
        let duplicate_object_name = parse_args(
            ["compare", "--object-name", "one", "--object-name", "two"]
                .into_iter()
                .map(std::ffi::OsString::from)
                .collect(),
        );
        assert!(matches!(duplicate_object_name, Err(CliError::Invalid(_))));
        let values = BTreeMap::from([
            ("profile-id".into(), vec!["valid-profile".into()]),
            ("player-build".into(), vec!["not-a-build".into()]),
            ("platform".into(), vec!["windows".into()]),
        ]);
        assert!(matches!(parse_profile(&values), Err(CliError::Invalid(_))));
        let zero_build = BTreeMap::from([
            ("profile-id".into(), vec!["valid-profile".into()]),
            ("player-build".into(), vec!["0".into()]),
            ("platform".into(), vec!["windows".into()]),
        ]);
        assert!(matches!(
            parse_profile(&zero_build),
            Err(CliError::Invalid(_))
        ));
        let empty_profile = BTreeMap::from([
            ("profile-id".into(), vec![String::new()]),
            ("player-build".into(), vec!["7328".into()]),
            ("platform".into(), vec!["windows".into()]),
        ]);
        assert!(matches!(
            parse_profile(&empty_profile),
            Err(CliError::Invalid(_))
        ));
        for id in ["BadProfile", "contains_underscore", "-leading-hyphen"] {
            let invalid_id = BTreeMap::from([
                ("profile-id".into(), vec![id.into()]),
                ("player-build".into(), vec!["7328".into()]),
                ("platform".into(), vec!["windows".into()]),
            ]);
            assert!(matches!(
                parse_profile(&invalid_id),
                Err(CliError::Invalid(_))
            ));
        }
    }

    #[test]
    fn markdown_code_spans_cannot_be_terminated_by_input() {
        let rendered = markdown_code("`<img src=x>|unsafe\n");
        assert!(rendered.starts_with("`` "));
        assert!(rendered.ends_with(" ``"));
        assert!(!rendered.contains('\n'));
    }

    #[test]
    fn markdown_table_cells_escape_markup_and_table_delimiters() {
        assert_eq!(
            markdown_table_code("|<script>&"),
            "<code>&#124;&lt;script&gt;&amp;</code>"
        );
    }

    fn fixture_check(
        name: &str,
        table: &Path,
        source: DirectorySummary,
    ) -> Result<ProjectCheckReport> {
        let output = change_plan::fingerprint(table)?;
        let tool_fingerprint = Fingerprint {
            schema_version: 1,
            sha256: "e".repeat(64),
            bytes: 1,
        };
        let toolchain = ToolIdentity {
            vpxtool_version: project::VPXTOOL_PINNED_VERSION.into(),
            vpxtool: tool_fingerprint.clone(),
            vpx_mcp_version: env!("CARGO_PKG_VERSION").into(),
            vpx_mcp: tool_fingerprint,
        };
        let evidence = BuildEvidence {
            project_name: name.into(),
            project_version: "1".into(),
            vpx_target: "10.9".into(),
            git_revision: None,
            repository_sha: None,
            project_path: name.into(),
            manifest_sha256: "a".repeat(64),
            source: source.clone(),
            embedded_script_sha256: change_plan::sha(&crate::script_sources::embedded_code(table)?),
            output_path: "build/Table.vpx".into(),
            output: output.clone(),
            toolchain: toolchain.clone(),
            verification: StructuralVerification {
                native_vpx_format: 1072,
                native_gamedata_parsed: true,
                native_mac_verified: true,
                vpxtool_verified_output_sha256: output.sha256.clone(),
            },
            runtime_tested: false,
        };
        let receipt = BuildReceipt::new(evidence)?;
        let receipt_sha256 = change_plan::sha(&serde_json::to_vec_pretty(&receipt)?);
        Ok(ProjectCheckReport {
            schema_version: 2,
            status: "passed".into(),
            build_state: BuildState::Verified,
            project_path: name.into(),
            project_name: name.into(),
            project_version: "1".into(),
            tool_versions: ProjectToolVersions {
                vpx_mcp: env!("CARGO_PKG_VERSION").into(),
                vpxtool_required: project::VPXTOOL_PINNED_VERSION.into(),
                vpxtool_manifest: project::VPXTOOL_PINNED_VERSION.into(),
            },
            source: Some(source),
            build: Some(ProjectBuildSummary {
                path: "build/Table.vpx".into(),
                fingerprint: output,
                vpx_format_version: Some(1072),
                mac_verified: true,
                references: None,
                script_findings: None,
            }),
            lifecycle: ProjectLifecycle::Validated,
            extraction: None,
            provenance: ReceiptReport {
                status: "verified",
                issues: Vec::new(),
                receipt_sha256: Some(receipt_sha256),
                receipt: Some(receipt),
            },
            runtime_tested: false,
            checks: Vec::new(),
            markdown: String::new(),
        })
    }
}
