//! Reviewed VPX Editor import: fingerprinted disposable working copy,
//! separate saved-input comparison, scope selection, portable export,
//! single-use transaction application, rollback, and independent verification.

use crate::{
    apply_plan, apply_property,
    backend::{Backend, Operation as BackendOp},
    batch_plan,
    change_plan::{self, Fingerprint},
    changeset, field_diff, named_diff,
    project::{self, DirectorySummary, ProjectLayout, ProjectWorkspace},
    project_preservation,
    project_provenance::{self, StructuralVerification, ToolIdentity},
    property_plan, references,
    script_sources::{self, Platform, Profile, ScriptRoots},
    semantic_diff, sequence_plan,
    structured_audit::{self, AuditQuery, ScriptParseStatus},
    table_plan, table_review, typed_property,
};
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use vpin::vpx;

const MAX_IMPORT_OPS: usize = 128;
const MAX_IMPORT_BYTES: usize = 256 * 1024;
const MAX_TXN_JSON: u64 = 512 * 1024;
const MAX_TTL: u64 = 3600;
const MAX_PAGES: usize = 100;
const PAGE_SIZE: usize = 100;

pub const WORKING_COPY_FILE: &str = "working-copy.json";
pub const BASE_VPX_NAME: &str = "base.vpx";
pub const EDITOR_COPY_NAME: &str = "editor-copy.vpx";
const TXN_STATE_DIR: &str = ".vpx-mcp-editor-import-transactions";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Subsystem {
    Lighting,
    Physics,
    Script,
    Rendering,
    Geometry,
    Audio,
    Timers,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ImportScope {
    Subsystem {
        subsystem: Subsystem,
    },
    Object {
        name: String,
        #[serde(default)]
        fields: Option<Vec<String>>,
    },
    Setting {
        name: String,
    },
    Script,
    Image {
        name: String,
    },
    Sound {
        name: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScriptBaseline {
    pub ruleset: String,
    pub profile: Profile,
    pub search_policy_sha256: String,
    pub inventory_sha256: String,
    pub embedded_sha256: Option<String>,
    pub selected: Option<script_sources::SelectedScript>,
    pub coverage_complete: bool,
    pub embedded_shadowed: bool,
    pub conflicting_overrides: bool,
    pub shared_folder_override: bool,
    pub issues: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectIdentity {
    pub name: String,
    pub version: String,
    pub path: String,
    pub target: String,
    pub git_revision: Option<String>,
    pub manifest_sha256: String,
    pub source: DirectorySummary,
    pub embedded_script_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkingCopyManifest {
    pub schema_version: u32,
    pub working_copy_id: String,
    pub project: ProjectIdentity,
    pub base_table: Fingerprint,
    pub editor_copy_filename: String,
    pub editor_copy_initial: Fingerprint,
    pub toolchain: Option<ToolIdentity>,
    pub effective_script: Option<ScriptBaseline>,
    pub runtime_tested: bool,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct WorkingCopyReport {
    pub schema_version: u32,
    pub working_copy_id: String,
    pub working_copy_directory: String,
    pub editor_copy_file: String,
    pub open_manually_instruction: String,
    pub manifest: WorkingCopyManifest,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(
    tag = "kind",
    content = "plan",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum ImportOperation {
    TableProperty(table_plan::Plan),
    ObjectProperty(property_plan::Plan),
    TypedProperty(typed_property::Plan),
    Script(change_plan::Plan),
}

impl ImportOperation {
    pub fn id(&self) -> &str {
        match self {
            Self::TableProperty(p) => &p.plan_id,
            Self::ObjectProperty(p) => &p.plan_id,
            Self::TypedProperty(p) => &p.plan_id,
            Self::Script(p) => &p.plan_id,
        }
    }

    pub fn source_path(&self) -> &str {
        match self {
            Self::TableProperty(p) => &p.source_path,
            Self::ObjectProperty(p) => &p.source_path,
            Self::TypedProperty(p) => &p.source_path,
            Self::Script(p) => &p.source_path,
        }
    }

    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::TableProperty(_) => "table_property",
            Self::ObjectProperty(_) => "object_property",
            Self::TypedProperty(_) => "typed_property",
            Self::Script(_) => "script",
        }
    }

    fn validate_against(&self, path: &Path, relative: &str) -> Result<()> {
        match self {
            Self::TableProperty(p) => {
                table_plan::validate_plan(path, relative, p)?;
            }
            Self::ObjectProperty(p) => {
                property_plan::validate_plan(path, relative, p)?;
            }
            Self::TypedProperty(p) => {
                typed_property::validate_plan(path, relative, p)?;
            }
            Self::Script(p) => {
                change_plan::validate_plan(path, relative, p)?;
            }
        }
        Ok(())
    }

    fn to_batch_operation(&self) -> batch_plan::Operation {
        match self {
            Self::TableProperty(p) => batch_plan::Operation::TableProperty(p.clone()),
            Self::ObjectProperty(p) => batch_plan::Operation::ObjectProperty(p.clone()),
            Self::TypedProperty(p) => batch_plan::Operation::TypedProperty(p.clone()),
            Self::Script(p) => batch_plan::Operation::Script(p.clone()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CandidateChange {
    pub selection_id: String,
    pub category: String,
    pub target: String,
    pub field: Option<String>,
    pub before: Value,
    pub after: Value,
    pub scope_classification: String,
    pub supported: bool,
    pub unsupported_reason: Option<String>,
    pub operation: Option<ImportOperation>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RenameOrAmbiguityFinding {
    pub kind: named_diff::Kind,
    pub name: String,
    pub status: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct UnresolvedNativeDifference {
    pub source: String,
    pub stream_path: Option<String>,
    pub evidence: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct VerifiedNormalization {
    pub stream_path: String,
    pub rule: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SidecarFinding {
    pub target: String,
    pub profile_id: String,
    pub coverage_complete: bool,
    pub selected_origin: Option<script_sources::Origin>,
    pub selected_sha256: Option<String>,
    pub embedded_sha256: Option<String>,
    pub embedded_shadowed: bool,
    pub conflicting_overrides: bool,
    pub shared_folder_override: bool,
    pub issues: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DependencyEvidenceSummary {
    pub base_total_edges: usize,
    pub truncated: bool,
    pub target_names: Vec<String>,
    pub matching_edges: Vec<references::UnifiedEdge>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct ImportPlanReport {
    pub schema_version: u32,
    pub plan_id: String,
    pub project: ProjectIdentity,
    pub working_copy_id: String,
    pub base_table: Fingerprint,
    pub edited_table: Fingerprint,
    pub exact_table_match: bool,
    pub scope: Vec<ImportScope>,
    pub selected_candidates: Vec<CandidateChange>,
    pub unsupported_selections: Vec<CandidateChange>,
    pub proven_incidental_changes: Vec<CandidateChange>,
    pub rename_or_ambiguity_findings: Vec<RenameOrAmbiguityFinding>,
    pub verified_normalizations: Vec<VerifiedNormalization>,
    pub metadata_changes: Vec<String>,
    pub unresolved_native_differences: Vec<UnresolvedNativeDifference>,
    pub sidecar_findings: Vec<SidecarFinding>,
    pub dependency_evidence: DependencyEvidenceSummary,
    pub ready_for_export: bool,
    pub blockers: Vec<String>,
    pub limitations: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportChangeSet {
    pub schema_version: u32,
    pub import_id: String,
    pub description: String,
    pub project: ProjectIdentity,
    pub working_copy_id: String,
    pub base_table: Fingerprint,
    pub edited_table: Fingerprint,
    pub effective_script: Option<ScriptBaseline>,
    pub scope: Vec<ImportScope>,
    pub selected_changes: Vec<CandidateChange>,
    pub excluded_changes: Vec<CandidateChange>,
    pub verified_normalizations: Vec<VerifiedNormalization>,
    pub metadata_changes: Vec<String>,
    pub unresolved_native_differences: Vec<UnresolvedNativeDifference>,
    pub sidecar_findings: Vec<SidecarFinding>,
    pub dependency_evidence: DependencyEvidenceSummary,
    pub operations: Vec<ImportOperation>,
    pub portable_changeset: Option<changeset::ChangeSet>,
    pub apply_enabled: bool,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct SelectionReport {
    pub schema_version: u32,
    pub import_id: String,
    pub selected_count: usize,
    pub excluded_count: usize,
    pub unresolved_native_count: usize,
    pub portable_changeset_included: bool,
    pub changeset: ImportChangeSet,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ApplyImportReport {
    pub schema_version: u32,
    pub transaction_id: String,
    pub import_id: String,
    pub status: String,
    pub output_vpx: String,
    pub output_fingerprint: Fingerprint,
    pub candidate_source_directory: Option<String>,
    pub candidate_source_summary: Option<DirectorySummary>,
    pub operations_applied: usize,
    pub excluded_changes_preserved: usize,
    pub mac_verified: bool,
    pub runtime_tested: bool,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct VerifyImportReport {
    pub schema_version: u32,
    pub import_id: String,
    pub status: String,
    pub candidate_fingerprint: Fingerprint,
    pub rebuilt_fingerprint: Fingerprint,
    pub logical_state_matches_rebuild: bool,
    pub exact_binary_matches_rebuild: bool,
    pub mac_verified: bool,
    pub intended_changes_verified: usize,
    pub excluded_changes_unchanged: usize,
    pub unexpected_changes: Vec<String>,
    pub source_rebuild_verified: Option<bool>,
    pub source_rebuild_unexpected_changes: Vec<String>,
    pub runtime_tested: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ApprovalRecord {
    schema_version: u32,
    transaction_id: String,
    import_id: String,
    working_copy_id: String,
    output_vpx: PathBuf,
    candidate_source_dir: Option<PathBuf>,
    approved_at: u64,
    expires_at: u64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ClaimRecord {
    action: String,
    claimed_at: u64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CandidateRecord {
    schema_version: u32,
    transaction_id: String,
    import_id: String,
    output: Fingerprint,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct OutcomeRecord {
    status: String,
    finished_at: u64,
    detail: Option<String>,
    report: Option<ApplyImportReport>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct TransactionStatusReport {
    pub schema_version: u32,
    pub transaction_id: String,
    pub import_id: String,
    pub status: String,
    pub approved_at: u64,
    pub expires_at: u64,
    pub output_exists: bool,
    pub output_matches_candidate: Option<bool>,
    pub mac_verified: Option<bool>,
    pub detail: Option<String>,
    pub advisory: String,
}

pub(crate) fn is_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn now_secs() -> Result<u64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

fn validate_description(description: &str) -> Result<()> {
    if description.trim().is_empty()
        || description.len() > 1024
        || description
            .chars()
            .any(|ch| ch.is_control() && !"\n\r\t".contains(ch))
    {
        bail!("description must be 1–1024 UTF-8 bytes and contain no control characters");
    }
    Ok(())
}

fn working_copy_id(manifest: &WorkingCopyManifest) -> Result<String> {
    let mut unsigned = manifest.clone();
    unsigned.working_copy_id.clear();
    let bytes = serde_json::to_vec(&unsigned)?;
    let mut hasher_input = b"vpx-mcp-working-copy-v1\0".to_vec();
    hasher_input.extend(bytes);
    Ok(change_plan::sha(&hasher_input))
}

fn import_id(changeset: &ImportChangeSet) -> Result<String> {
    let mut unsigned = changeset.clone();
    unsigned.import_id.clear();
    let payload = serde_json::to_vec(&unsigned)?;
    if payload.len() > MAX_IMPORT_BYTES {
        bail!("Import change set exceeds the 256 KiB portability limit");
    }
    let mut bytes = b"vpx-mcp-editor-import-v1\0".to_vec();
    bytes.extend(payload);
    Ok(change_plan::sha(&bytes))
}

pub(crate) fn capture_project_identity(
    projects: &ProjectWorkspace,
    project_path: &str,
    expected_target: Option<&str>,
) -> Result<(ProjectLayout, ProjectIdentity)> {
    let (layout, manifest, manifest_sha256) = projects.snapshot(project_path)?;
    if let Some(target) = expected_target
        && manifest.toolchain.vpx_target != target
    {
        bail!("Project target differs from the explicitly requested target");
    }
    let source = project::validated_source(&layout.source_directory)?;
    let script = change_plan::fingerprint(&layout.source_directory.join("script.vbs"))?;
    let git_revision = project_provenance::git_revision(&layout.root);
    Ok((
        layout,
        ProjectIdentity {
            name: manifest.project.name,
            version: manifest.project.version,
            path: project_path.replace('\\', "/"),
            target: manifest.toolchain.vpx_target,
            git_revision,
            manifest_sha256,
            source,
            embedded_script_sha256: script.sha256,
        },
    ))
}

fn script_baseline(
    table: &Path,
    table_name: &str,
    profile: Profile,
    roots: &ScriptRoots,
) -> Result<ScriptBaseline> {
    let resolution = script_sources::resolve(table, table_name, profile, roots)?;
    let report = resolution.report;
    Ok(ScriptBaseline {
        ruleset: report.ruleset,
        profile: report.profile,
        search_policy_sha256: report.search_policy_sha256,
        inventory_sha256: report.inventory_sha256,
        embedded_sha256: report.embedded.map(|id| id.sha256),
        selected: report.selected,
        coverage_complete: report.coverage_complete,
        embedded_shadowed: report.embedded_shadowed,
        conflicting_overrides: report.conflicting_overrides,
        shared_folder_override: report.shared_folder_override,
        issues: report.issues,
    })
}

fn sidecar_finding_for(
    target: &str,
    table: &Path,
    table_name: &str,
    profile: &Profile,
    roots: &ScriptRoots,
) -> Result<SidecarFinding> {
    let resolution = script_sources::resolve(table, table_name, profile.clone(), roots)?;
    let r = resolution.report;
    Ok(SidecarFinding {
        target: target.into(),
        profile_id: r.profile.id,
        coverage_complete: r.coverage_complete,
        selected_origin: r.selected.as_ref().map(|s| s.origin),
        selected_sha256: r.selected.as_ref().map(|s| s.identity.sha256.clone()),
        embedded_sha256: r.embedded.as_ref().map(|e| e.sha256.clone()),
        embedded_shadowed: r.embedded_shadowed,
        conflicting_overrides: r.conflicting_overrides,
        shared_folder_override: r.shared_folder_override,
        issues: r.issues,
    })
}

fn default_probe_profile() -> Profile {
    Profile {
        id: "desktop-7328-default".into(),
        player_build: 7328,
        platform: Platform::Windows,
        application_root: None,
        preferences_root: None,
    }
}

fn ensure_safe_new_directory(dest: &Path, project_layout: &ProjectLayout) -> Result<()> {
    project::require_absent(dest, "Working copy destination")?;
    let parent = dest
        .parent()
        .context("Working copy destination must have a parent directory")?;
    let canonical_parent = dunce::canonicalize(parent)
        .with_context(|| format!("Working copy parent does not exist: {}", parent.display()))?;
    let parent_meta = fs::symlink_metadata(&canonical_parent)?;
    if !parent_meta.is_dir() || project::is_reparse(&parent_meta) {
        bail!("Working copy parent must be a regular directory without symlinks");
    }
    let project_root = dunce::canonicalize(&project_layout.root)?;
    let leaf = dest
        .file_name()
        .context("Working copy destination must have a directory name")?;
    if leaf.to_str().is_some_and(|name| name.starts_with('.')) {
        bail!("Destination directory name cannot start with '.'");
    }
    let proposed = canonical_parent.join(leaf);
    if proposed.starts_with(&project_root) || project_root.starts_with(&proposed) {
        bail!("Working copy must reside outside the tracked project root");
    }
    Ok(())
}

pub async fn create_working_copy_with_vpxtool(
    projects: &ProjectWorkspace,
    project_path: &str,
    working_copy_dir: &Path,
    backend: &Backend,
    toolchain: &ToolIdentity,
    target: &str,
    profile: Option<Profile>,
    script_roots: &ScriptRoots,
    before_publish: impl FnOnce() -> Result<()> + Send + 'static,
) -> Result<WorkingCopyReport> {
    if toolchain.vpxtool_version != project::VPXTOOL_PINNED_VERSION {
        bail!(
            "Working copy creation requires VPXTool {}; found {}",
            project::VPXTOOL_PINNED_VERSION,
            toolchain.vpxtool_version
        );
    }
    let (layout, manifest, _) = projects.snapshot(project_path)?;
    if manifest.toolchain.vpxtool != toolchain.vpxtool_version {
        bail!("Project manifest VPXTool pin differs from the configured tool");
    }
    if manifest.toolchain.vpx_target != target {
        bail!("Project target differs from the explicitly requested target");
    }
    ensure_safe_new_directory(working_copy_dir, &layout)?;

    let staging = tempfile::Builder::new()
        .prefix(".vpx-editor-wc-stage-")
        .tempdir_in(
            working_copy_dir
                .parent()
                .context("Missing working copy parent")?,
        )?;
    let staged_source = staging.path().join("source");
    let candidate = staging.path().join("base.vpx");
    let source_dir = layout.source_directory.clone();
    let staged_for_copy = staged_source.clone();
    tokio::task::spawn_blocking(move || project::stage_source(&source_dir, &staged_for_copy))
        .await??;

    let assembled = backend
        .run(
            BackendOp::Assemble,
            &[staged_source.clone(), candidate.clone()],
        )
        .await?;
    table_review::require_command_success(&assembled, "assemble")?;
    let output = change_plan::fingerprint(&candidate)?;
    let verification = backend
        .run(BackendOp::Verify, std::slice::from_ref(&candidate))
        .await?;
    table_review::require_command_success(&verification, "verify")?;

    let candidate_clone = candidate.clone();
    let output_clone = output.clone();
    tokio::task::spawn_blocking(move || {
        StructuralVerification::verify(&candidate_clone, &verification.stdout, &output_clone)
    })
    .await??;

    let projects_owned = projects.clone();
    let project_owned = project_path.to_owned();
    let wc_dir = working_copy_dir.to_owned();
    let toolchain_owned = toolchain.clone();
    let target_owned = target.to_owned();
    let roots_map = script_roots_snapshot(script_roots);
    tokio::task::spawn_blocking(move || {
        let _keep_staging = staging;
        let roots = ScriptRoots::from_map(roots_map)?;
        create_working_copy_from_vpx(
            &projects_owned,
            &project_owned,
            &wc_dir,
            &candidate,
            &target_owned,
            Some(toolchain_owned),
            profile,
            &roots,
            before_publish,
        )
    })
    .await?
}

fn script_roots_snapshot(roots: &ScriptRoots) -> BTreeMap<String, PathBuf> {
    roots.clone_map()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn create_working_copy_from_vpx(
    projects: &ProjectWorkspace,
    project_path: &str,
    working_copy_dir: &Path,
    assembled_base_vpx: &Path,
    target: &str,
    toolchain: Option<ToolIdentity>,
    profile: Option<Profile>,
    script_roots: &ScriptRoots,
    before_publish: impl FnOnce() -> Result<()>,
) -> Result<WorkingCopyReport> {
    let (layout, identity) = capture_project_identity(projects, project_path, Some(target))?;
    ensure_safe_new_directory(working_copy_dir, &layout)?;

    apply_plan::require_mac(assembled_base_vpx)?;
    project::verify_script_bytes(assembled_base_vpx, &layout.source_directory)?;
    let base_fp = change_plan::fingerprint(assembled_base_vpx)?;

    // Re-check project inputs before creating the destination.
    let (_, current_identity) = capture_project_identity(projects, project_path, Some(target))?;
    if current_identity != identity {
        bail!("Project inputs changed while preparing the working copy");
    }
    before_publish()?;

    fs::create_dir(working_copy_dir)
        .context("Cannot create working copy directory without overwrite")?;
    let mut final_manifest: Option<WorkingCopyManifest> = None;
    let publish_result = (|| -> Result<()> {
        let base_dest = working_copy_dir.join(BASE_VPX_NAME);
        let editor_dest = working_copy_dir.join(EDITOR_COPY_NAME);
        let manifest_dest = working_copy_dir.join(WORKING_COPY_FILE);

        copy_file_noclobber(assembled_base_vpx, &base_dest)?;
        copy_file_noclobber(assembled_base_vpx, &editor_dest)?;
        if change_plan::fingerprint(&base_dest)? != base_fp
            || change_plan::fingerprint(&editor_dest)? != base_fp
        {
            bail!("Published working copy VPX differs from verified base");
        }

        // Capture effective_script after placing base.vpx in working_copy_dir so
        // search directory inventory matches subsequent revalidations.
        let effective_script = profile
            .map(|prof| script_baseline(&base_dest, BASE_VPX_NAME, prof, script_roots))
            .transpose()?;

        let mut manifest = WorkingCopyManifest {
            schema_version: 1,
            working_copy_id: String::new(),
            project: identity.clone(),
            base_table: base_fp.clone(),
            editor_copy_filename: EDITOR_COPY_NAME.into(),
            editor_copy_initial: base_fp.clone(),
            toolchain,
            effective_script,
            runtime_tested: false,
        };
        manifest.working_copy_id = working_copy_id(&manifest)?;

        let json_bytes = serde_json::to_vec_pretty(&manifest)?;
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&manifest_dest)?;
        f.write_all(&json_bytes)?;
        f.write_all(b"\n")?;
        f.sync_all()?;
        final_manifest = Some(manifest);
        Ok(())
    })();

    if let Err(err) = publish_result {
        for name in [WORKING_COPY_FILE, EDITOR_COPY_NAME, BASE_VPX_NAME] {
            let _ = fs::remove_file(working_copy_dir.join(name));
        }
        let _ = fs::remove_dir(working_copy_dir);
        return Err(err);
    }

    let manifest = final_manifest.context("Working copy manifest missing after publish")?;

    let editor_copy_path = working_copy_dir.join(EDITOR_COPY_NAME);
    let wc_display = working_copy_dir.to_string_lossy().into_owned();
    let editor_display = editor_copy_path.to_string_lossy().into_owned();
    Ok(WorkingCopyReport {
        schema_version: 1,
        working_copy_id: manifest.working_copy_id.clone(),
        working_copy_directory: wc_display,
        editor_copy_file: editor_display.clone(),
        open_manually_instruction: format!(
            "Open {editor_display} manually in Visual Pinball Editor, make your edits, save, and close the editor before running import planning. Never launch VPX automatically."
        ),
        manifest,
    })
}

fn copy_file_noclobber(source: &Path, destination: &Path) -> Result<()> {
    let mut input = File::open(source)?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)?;
    io::copy(&mut input, &mut output)?;
    output.sync_all()?;
    Ok(())
}

pub fn load_working_copy(working_copy_dir: &Path) -> Result<WorkingCopyManifest> {
    let meta = fs::symlink_metadata(working_copy_dir)
        .with_context(|| format!("Working copy not found: {}", working_copy_dir.display()))?;
    if !meta.is_dir() || project::is_reparse(&meta) {
        bail!("Working copy directory must be a regular directory without links");
    }
    let bytes = project::read_regular(&working_copy_dir.join(WORKING_COPY_FILE), MAX_TXN_JSON)?;
    let manifest: WorkingCopyManifest = serde_json::from_slice(&bytes)?;
    if manifest.schema_version != 1
        || !is_sha256(&manifest.working_copy_id)
        || working_copy_id(&manifest)? != manifest.working_copy_id
    {
        bail!("Working copy manifest is invalid or tampered");
    }
    Ok(manifest)
}

fn verify_effective_script_unchanged(
    base_vpx: &Path,
    expected: Option<&ScriptBaseline>,
    override_profile: Option<&Profile>,
    roots: &ScriptRoots,
) -> Result<(Option<ScriptBaseline>, Vec<SidecarFinding>)> {
    let mut findings = Vec::new();
    let mut active_baseline = None;
    if let Some(exp) = expected {
        if let Some(prof) = override_profile
            && prof != &exp.profile
        {
            bail!("Requested player profile differs from working copy effective-script baseline");
        }
        let current = script_baseline(base_vpx, BASE_VPX_NAME, exp.profile.clone(), roots)?;
        let f = sidecar_finding_for("base", base_vpx, BASE_VPX_NAME, &exp.profile, roots)?;
        findings.push(f);
        if current.search_policy_sha256 != exp.search_policy_sha256
            || current.inventory_sha256 != exp.inventory_sha256
            || current.embedded_sha256 != exp.embedded_sha256
            || current.selected != exp.selected
            || current.coverage_complete != exp.coverage_complete
            || current.embedded_shadowed != exp.embedded_shadowed
            || current.conflicting_overrides != exp.conflicting_overrides
            || current.shared_folder_override != exp.shared_folder_override
        {
            bail!(
                "Effective script or sidecar environment changed since the working copy was created (shadowed={}, conflicting={}, shared_folder={}, coverage_complete={})",
                current.embedded_shadowed,
                current.conflicting_overrides,
                current.shared_folder_override,
                current.coverage_complete
            );
        }
        if !current.coverage_complete {
            bail!(
                "Effective script resolution is incomplete: {}",
                current.issues.join(", ")
            );
        }
        if current.embedded_shadowed {
            bail!("Base effective script is shadowed by an external sidecar");
        }
        active_baseline = Some(current);
    } else if let Some(prof) = override_profile {
        let current = script_baseline(base_vpx, BASE_VPX_NAME, prof.clone(), roots)?;
        findings.push(sidecar_finding_for(
            "base",
            base_vpx,
            BASE_VPX_NAME,
            prof,
            roots,
        )?);
        if current.embedded_shadowed {
            bail!("Base effective script is shadowed by an external sidecar");
        }
        if current.conflicting_overrides {
            bail!("Conflicting external script overrides detected for base table");
        }
        active_baseline = Some(current);
    } else {
        let probe = default_probe_profile();
        let finding = sidecar_finding_for("base", base_vpx, BASE_VPX_NAME, &probe, roots)?;
        if finding.embedded_shadowed || finding.conflicting_overrides {
            bail!("External sidecar shadows or conflicts with base table script");
        }
        findings.push(finding);
    }
    Ok((active_baseline, findings))
}

pub fn revalidate_base(
    projects: &ProjectWorkspace,
    project_path: &str,
    working_copy_dir: &Path,
    expected_project: Option<&ProjectIdentity>,
    expected_base_table: Option<&Fingerprint>,
    expected_effective_script: Option<&ScriptBaseline>,
    override_profile: Option<&Profile>,
    roots: &ScriptRoots,
) -> Result<(
    WorkingCopyManifest,
    PathBuf,
    Option<ScriptBaseline>,
    Vec<SidecarFinding>,
)> {
    let manifest = load_working_copy(working_copy_dir)?;
    let (layout, current_project) =
        capture_project_identity(projects, project_path, Some(&manifest.project.target))?;
    if current_project != manifest.project {
        bail!(
            "Project source, manifest, or Git revision changed since working copy creation (stale base)"
        );
    }
    if let Some(exp_proj) = expected_project
        && exp_proj != &current_project
    {
        bail!(
            "Project source, manifest, or Git revision differs from the approved import preconditions (stale approval)"
        );
    }
    let base_vpx = working_copy_dir.join(BASE_VPX_NAME);
    let base_meta = fs::symlink_metadata(&base_vpx).context("Working copy base.vpx is missing")?;
    if !base_meta.is_file() || project::is_reparse(&base_meta) {
        bail!("Working copy base.vpx must be a regular file");
    }
    let actual_base = change_plan::fingerprint(&base_vpx)?;
    if actual_base != manifest.base_table {
        bail!("Working copy base.vpx fingerprint changed (stale base)");
    }
    if let Some(exp_base) = expected_base_table
        && exp_base != &actual_base
    {
        bail!("Working copy base.vpx differs from the approved import base fingerprint");
    }
    apply_plan::require_mac(&base_vpx)?;
    project::verify_script_bytes(&base_vpx, &layout.source_directory)?;

    let effective_to_check = expected_effective_script.or(manifest.effective_script.as_ref());
    let (baseline, findings) =
        verify_effective_script_unchanged(&base_vpx, effective_to_check, override_profile, roots)?;
    Ok((manifest, base_vpx, baseline, findings))
}

fn validate_scope(scope: &[ImportScope]) -> Result<()> {
    if scope.is_empty() || scope.len() > 100 {
        bail!("Import scope must contain 1–100 entries");
    }
    let mut keys = BTreeSet::new();
    for entry in scope {
        let key = match entry {
            ImportScope::Subsystem { subsystem } => format!("subsystem:{subsystem:?}"),
            ImportScope::Object { name, fields } => {
                if name.trim().is_empty() || name.len() > 256 || name.chars().any(char::is_control)
                {
                    bail!("Object scope name must be 1–256 non-control bytes");
                }
                if let Some(fields) = fields {
                    if fields.is_empty()
                        || fields.len() > 100
                        || fields.iter().any(|f| {
                            f.trim().is_empty() || f.len() > 128 || f.chars().any(char::is_control)
                        })
                    {
                        bail!("Object field scope must contain 1–100 bounded field names");
                    }
                    if fields
                        .iter()
                        .map(|f| f.to_ascii_lowercase())
                        .collect::<BTreeSet<_>>()
                        .len()
                        != fields.len()
                    {
                        bail!("Object field scope contains duplicate field names");
                    }
                }
                format!("object:{}", name.to_ascii_lowercase())
            }
            ImportScope::Setting { name } => {
                if name.trim().is_empty() || name.len() > 128 || name.chars().any(char::is_control)
                {
                    bail!("Setting scope name must be 1–128 non-control bytes");
                }
                format!("setting:{}", name.to_ascii_lowercase())
            }
            ImportScope::Script => "script".into(),
            ImportScope::Image { name } => {
                if name.trim().is_empty() || name.len() > 256 || name.chars().any(char::is_control)
                {
                    bail!("Image scope name must be 1–256 non-control bytes");
                }
                format!("image:{}", name.to_ascii_lowercase())
            }
            ImportScope::Sound { name } => {
                if name.trim().is_empty() || name.len() > 256 || name.chars().any(char::is_control)
                {
                    bail!("Sound scope name must be 1–256 non-control bytes");
                }
                format!("sound:{}", name.to_ascii_lowercase())
            }
        };
        if !keys.insert(key) {
            bail!("Import scope contains duplicate entries");
        }
    }
    Ok(())
}

fn scope_matches_field(
    scope: &[ImportScope],
    item_name: &str,
    item_type: &str,
    field: &str,
) -> bool {
    for entry in scope {
        match entry {
            ImportScope::Subsystem { subsystem } => {
                let matched = match subsystem {
                    Subsystem::Lighting => is_lighting_field(item_type, field),
                    Subsystem::Physics => field.starts_with("physics."),
                    Subsystem::Rendering => field.starts_with("rendering."),
                    Subsystem::Geometry => field.starts_with("geometry."),
                    Subsystem::Timers => item_type == "Timer" || field.starts_with("timer."),
                    Subsystem::Script | Subsystem::Audio => false,
                };
                if matched {
                    return true;
                }
            }
            ImportScope::Object { name, fields } if name.eq_ignore_ascii_case(item_name) => {
                match fields {
                    None => return true,
                    Some(allowed) => {
                        if allowed.iter().any(|f| f == field) {
                            return true;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    false
}

fn is_lighting_field(item_type: &str, field: &str) -> bool {
    match item_type {
        "Light" => matches!(
            field,
            "rendering.intensity"
                | "rendering.fade_speed_up"
                | "rendering.fade_speed_down"
                | "rendering.transmission_scale"
                | "rendering.depth_bias"
                | "rendering.bulb_modulate_vs_add"
                | "rendering.color_rgb"
                | "rendering.color2_rgb"
                | "rendering.state"
                | "rendering.state_u32"
                | "rendering.blink_interval"
                | "geometry.height"
                | "geometry.falloff_radius"
                | "geometry.falloff_power"
                | "geometry.mesh_radius"
                | "geometry.bulb_halo_height"
                | "flags.visible"
                | "flags.is_bulb_light"
                | "flags.is_image_mode"
                | "flags.show_bulb_mesh"
                | "flags.has_static_bulb_mesh"
                | "flags.show_reflection_on_ball"
                | "references.blink_pattern"
        ),
        "Flasher" => matches!(
            field,
            "geometry.height"
                | "geometry.pos_x"
                | "geometry.pos_y"
                | "geometry.rot_x"
                | "geometry.rot_y"
                | "geometry.rot_z"
                | "rendering.alpha"
                | "rendering.modulate_vs_add"
                | "rendering.depth_bias"
                | "rendering.filter_amount"
                | "rendering.render_style"
                | "rendering.glass_roughness"
                | "rendering.color_rgb"
                | "flags.is_visible"
                | "flags.display_texture"
        ),
        _ => false,
    }
}

fn scope_matches_setting(scope: &[ImportScope], field: &str) -> bool {
    scope.iter().any(|entry| match entry {
        ImportScope::Subsystem {
            subsystem: Subsystem::Physics,
        } => matches!(
            field,
            "gravity"
                | "friction"
                | "elasticity"
                | "elastic_falloff"
                | "angle_tilt_min"
                | "angle_tilt_max"
                | "global_difficulty"
                | "override_physics"
                | "physics_max_loops"
        ),
        ImportScope::Setting { name } => name == field,
        _ => false,
    })
}

fn scope_matches_script(scope: &[ImportScope]) -> bool {
    scope.iter().any(|entry| {
        matches!(
            entry,
            ImportScope::Script
                | ImportScope::Subsystem {
                    subsystem: Subsystem::Script
                }
        )
    })
}

fn map_table_setting_property(field: &str) -> Option<table_plan::Property> {
    match field {
        "gravity" => Some(table_plan::Property::GravityInternal),
        "friction" => Some(table_plan::Property::Friction),
        "elasticity" => Some(table_plan::Property::Elasticity),
        "elastic_falloff" => Some(table_plan::Property::ElasticFalloff),
        "angle_tilt_min" => Some(table_plan::Property::SlopeMinDeg),
        "angle_tilt_max" => Some(table_plan::Property::SlopeMaxDeg),
        "global_difficulty" => Some(table_plan::Property::GlobalDifficulty),
        _ => None,
    }
}

enum MappedObjectField {
    Numeric(Vec<(property_plan::Property, f32, f32)>),
    Typed(
        typed_property::Field,
        typed_property::Value,
        typed_property::Value,
    ),
    Unsupported(String),
}

fn json_f32(value: Option<&Value>) -> Option<f32> {
    let n = value?.as_f64()? as f32;
    n.is_finite().then_some(n)
}

fn json_rgb(value: Option<&Value>) -> Option<[u8; 3]> {
    let arr = value?.as_array()?;
    if arr.len() != 3 {
        return None;
    }
    let r = u8::try_from(arr[0].as_u64()?).ok()?;
    let g = u8::try_from(arr[1].as_u64()?).ok()?;
    let b = u8::try_from(arr[2].as_u64()?).ok()?;
    Some([r, g, b])
}

fn map_object_field(
    item_type: &str,
    field: &str,
    before: Option<&Value>,
    after: Option<&Value>,
) -> MappedObjectField {
    use property_plan::Property as P;
    use typed_property::{Field as TF, Value as TV};

    if field == "geometry.center_vpu"
        && matches!(
            item_type,
            "Flipper"
                | "Bumper"
                | "Kicker"
                | "Gate"
                | "Plunger"
                | "Spinner"
                | "Timer"
                | "Decal"
                | "Light"
                | "Trigger"
        )
    {
        let (Some(b), Some(a)) = (
            before.and_then(Value::as_array),
            after.and_then(Value::as_array),
        ) else {
            return MappedObjectField::Unsupported(
                "Center coordinates require numeric [x, y]".into(),
            );
        };
        if b.len() != 2 || a.len() != 2 {
            return MappedObjectField::Unsupported("Center coordinates require 2 elements".into());
        }
        let mut edits = Vec::new();
        for (idx, prop) in [(0, P::CenterX), (1, P::CenterY)] {
            let (Some(old), Some(new)) = (json_f32(b.get(idx)), json_f32(a.get(idx))) else {
                return MappedObjectField::Unsupported("Non-finite center coordinate".into());
            };
            if old.to_bits() != new.to_bits() {
                edits.push((prop, old, new));
            }
        }
        return if edits.is_empty() {
            MappedObjectField::Unsupported("No f32 coordinate change".into())
        } else {
            MappedObjectField::Numeric(edits)
        };
    }

    if matches!(field, "geometry.position_vpu" | "geometry.size_vpu")
        && matches!(item_type, "Primitive" | "HitTarget")
    {
        let (Some(b), Some(a)) = (
            before.and_then(Value::as_array),
            after.and_then(Value::as_array),
        ) else {
            return MappedObjectField::Unsupported("Vector coordinates require [x, y, z]".into());
        };
        if b.len() != 3 || a.len() != 3 {
            return MappedObjectField::Unsupported("Vector coordinates require 3 elements".into());
        }
        let props = match (item_type, field) {
            ("Primitive", "geometry.position_vpu") => [
                P::PrimitivePositionX,
                P::PrimitivePositionY,
                P::PrimitivePositionZ,
            ],
            ("Primitive", "geometry.size_vpu") => {
                [P::PrimitiveSizeX, P::PrimitiveSizeY, P::PrimitiveSizeZ]
            }
            ("HitTarget", "geometry.position_vpu") => [
                P::HitTargetPositionX,
                P::HitTargetPositionY,
                P::HitTargetPositionZ,
            ],
            ("HitTarget", "geometry.size_vpu") => {
                [P::HitTargetSizeX, P::HitTargetSizeY, P::HitTargetSizeZ]
            }
            _ => unreachable!(),
        };
        let mut edits = Vec::new();
        for (idx, prop) in props.into_iter().enumerate() {
            let (Some(old), Some(new)) = (json_f32(b.get(idx)), json_f32(a.get(idx))) else {
                return MappedObjectField::Unsupported("Non-finite vector coordinate".into());
            };
            if old.to_bits() != new.to_bits() {
                edits.push((prop, old, new));
            }
        }
        return if edits.is_empty() {
            MappedObjectField::Unsupported("No f32 coordinate change".into())
        } else {
            MappedObjectField::Numeric(edits)
        };
    }

    if item_type == "Primitive" && field == "geometry.rot_and_tra" {
        let (Some(b), Some(a)) = (
            before.and_then(Value::as_array),
            after.and_then(Value::as_array),
        ) else {
            return MappedObjectField::Unsupported("rot_and_tra requires 9 elements".into());
        };
        if b.len() != 9 || a.len() != 9 {
            return MappedObjectField::Unsupported("rot_and_tra requires 9 elements".into());
        }
        let props = [
            P::PrimitiveRotationX,
            P::PrimitiveRotationY,
            P::PrimitiveRotationZ,
            P::PrimitiveTranslationX,
            P::PrimitiveTranslationY,
            P::PrimitiveTranslationZ,
            P::PrimitiveObjectRotationX,
            P::PrimitiveObjectRotationY,
            P::PrimitiveObjectRotationZ,
        ];
        let mut edits = Vec::new();
        for (idx, prop) in props.into_iter().enumerate() {
            let (Some(old), Some(new)) = (json_f32(b.get(idx)), json_f32(a.get(idx))) else {
                return MappedObjectField::Unsupported("Non-finite rot_and_tra value".into());
            };
            if old.to_bits() != new.to_bits() {
                edits.push((prop, old, new));
            }
        }
        return if edits.is_empty() {
            MappedObjectField::Unsupported("No f32 rot_and_tra change".into())
        } else {
            MappedObjectField::Numeric(edits)
        };
    }

    let typed_field = match (item_type, field) {
        ("Flipper", "flags.is_visible") => Some((TF::FlipperVisible, "bool")),
        ("Flipper", "flags.is_enabled") => Some((TF::FlipperEnabled, "bool")),
        ("Flipper", "flags.is_reflection_enabled") => Some((TF::FlipperReflectionEnabled, "bool")),
        ("Bumper", "flags.is_cap_visible") => Some((TF::BumperCapVisible, "bool")),
        ("Bumper", "flags.is_base_visible") => Some((TF::BumperBaseVisible, "bool")),
        ("Bumper", "flags.is_ring_visible") => Some((TF::BumperRingVisible, "bool")),
        ("Bumper", "flags.is_socket_visible") => Some((TF::BumperSocketVisible, "bool")),
        ("Bumper", "flags.hit_event") => Some((TF::BumperHitEvent, "bool")),
        ("Bumper", "flags.is_collidable") => Some((TF::BumperCollidable, "bool")),
        ("Bumper", "flags.is_reflection_enabled") => Some((TF::BumperReflectionEnabled, "bool")),
        ("Kicker", "flags.is_enabled") => Some((TF::KickerEnabled, "bool")),
        ("Kicker", "flags.fall_through") => Some((TF::KickerFallThrough, "bool")),
        ("Primitive", "flags.is_visible") => Some((TF::PrimitiveVisible, "bool")),
        ("Primitive", "flags.hit_event") => Some((TF::PrimitiveHitEvent, "bool")),
        ("Primitive", "flags.is_collidable") => Some((TF::PrimitiveCollidable, "bool")),
        ("Primitive", "flags.is_reflection_enabled") => {
            Some((TF::PrimitiveReflectionEnabled, "bool"))
        }
        ("Primitive", "flags.backfaces_enabled") => Some((TF::PrimitiveBackfacesEnabled, "bool")),
        ("Flasher", "flags.is_visible") => Some((TF::FlasherVisible, "bool")),
        ("Flasher", "flags.display_texture") => Some((TF::FlasherDisplayTexture, "bool")),
        ("Light", "flags.visible") => Some((TF::LightVisible, "bool")),
        ("Light", "flags.show_bulb_mesh") => Some((TF::LightShowBulbMesh, "bool")),
        ("Light", "flags.show_reflection_on_ball") => Some((TF::LightReflectionOnBall, "bool")),
        ("Light", "rendering.color_rgb") => Some((TF::LightColor, "rgb")),
        ("Light", "rendering.color2_rgb") => Some((TF::LightColor2, "rgb")),
        ("Flasher", "rendering.color_rgb") => Some((TF::FlasherColor, "rgb")),
        ("HitTarget", "flags.is_visible") => Some((TF::HitTargetVisible, "bool")),
        ("HitTarget", "flags.use_hit_event") => Some((TF::HitTargetHitEvent, "bool")),
        ("HitTarget", "flags.is_collidable") => Some((TF::HitTargetCollidable, "bool")),
        ("HitTarget", "flags.is_reflection_enabled") => {
            Some((TF::HitTargetReflectionEnabled, "bool"))
        }
        ("Timer", "timer.enabled") => Some((TF::TimerEnabled, "bool")),
        ("Timer", "timer.interval_ms") => Some((TF::TimerInterval, "int")),
        ("TextBox", "flags.transparent") => Some((TF::TextBoxTransparent, "bool")),
        ("TextBox", "flags.is_dmd") => Some((TF::TextBoxIsDmd, "bool")),
        ("TextBox", "rendering.font_color_rgb") => Some((TF::TextBoxFontColor, "rgb")),
        ("TextBox", "rendering.background_color_rgb") => Some((TF::TextBoxBackColor, "rgb")),
        _ => None,
    };
    if let Some((tf, kind)) = typed_field {
        return match kind {
            "bool" => match (
                before.and_then(Value::as_bool),
                after.and_then(Value::as_bool),
            ) {
                (Some(b), Some(a)) => MappedObjectField::Typed(tf, TV::Bool(b), TV::Bool(a)),
                _ => MappedObjectField::Unsupported(format!(
                    "Field {field} is absent or non-boolean on base or edited object"
                )),
            },
            "rgb" => match (json_rgb(before), json_rgb(after)) {
                (Some(b), Some(a)) => MappedObjectField::Typed(tf, TV::Rgb(b), TV::Rgb(a)),
                _ => MappedObjectField::Unsupported(format!(
                    "Field {field} requires 3-byte RGB values"
                )),
            },
            "int" => match (
                before.and_then(Value::as_i64),
                after.and_then(Value::as_i64),
            ) {
                (Some(b), Some(a)) => {
                    if let (Ok(b32), Ok(a32)) = (i32::try_from(b), i32::try_from(a)) {
                        MappedObjectField::Typed(tf, TV::Integer(b32), TV::Integer(a32))
                    } else {
                        MappedObjectField::Unsupported("Integer out of i32 range".into())
                    }
                }
                _ => MappedObjectField::Unsupported("Integer value required".into()),
            },
            _ => unreachable!(),
        };
    }

    let numeric_prop = match (item_type, field) {
        ("Flipper", "physics.strength") => Some(P::FlipperStrength),
        ("Flipper", "physics.mass") => Some(P::FlipperMass),
        ("Flipper", "physics.elasticity") => Some(P::FlipperElasticity),
        ("Flipper", "physics.friction") => Some(P::FlipperFriction),
        ("Flipper", "physics.elasticity_falloff") => Some(P::FlipperElasticityFalloff),
        ("Flipper", "physics.scatter") => Some(P::FlipperScatter),
        ("Flipper", "physics.torque_damping") => Some(P::FlipperTorqueDamping),
        ("Flipper", "physics.torque_damping_angle") => Some(P::FlipperTorqueDampingAngle),
        ("Flipper", "geometry.start_angle") => Some(P::FlipperStartAngle),
        ("Flipper", "geometry.end_angle") => Some(P::FlipperEndAngle),
        ("Flipper", "geometry.height") => Some(P::FlipperHeight),
        ("Flipper", "physics.return_") => Some(P::FlipperReturn),
        ("Flipper", "physics.ramp_up") => Some(P::FlipperRampUp),
        ("Bumper", "physics.force") => Some(P::BumperForce),
        ("Bumper", "geometry.radius") => Some(P::BumperRadius),
        ("Bumper", "physics.threshold") => Some(P::BumperThreshold),
        ("Bumper", "geometry.height_scale") => Some(P::BumperHeightScale),
        ("Bumper", "geometry.orientation") => Some(P::BumperOrientation),
        ("Bumper", "physics.ring_speed") => Some(P::BumperRingSpeed),
        ("Bumper", "physics.scatter") => Some(P::BumperScatter),
        ("Bumper", "geometry.ring_drop_offset") => Some(P::BumperRingDropOffset),
        ("Light", "rendering.intensity") => Some(P::LightIntensity),
        ("Light", "rendering.fade_speed_up") => Some(P::LightFadeSpeedUp),
        ("Light", "rendering.fade_speed_down") => Some(P::LightFadeSpeedDown),
        ("Light", "geometry.falloff_radius") => Some(P::LightFalloffRadius),
        ("Light", "geometry.falloff_power") => Some(P::LightFalloffPower),
        ("Light", "rendering.transmission_scale") => Some(P::LightTransmissionScale),
        ("Light", "rendering.depth_bias") => Some(P::LightDepthBias),
        ("Light", "geometry.mesh_radius") => Some(P::LightMeshRadius),
        ("Light", "geometry.bulb_halo_height") => Some(P::LightBulbHaloHeight),
        ("Light", "geometry.height") => Some(P::LightHeight),
        ("Light", "rendering.bulb_modulate_vs_add") => Some(P::LightBulbModulateVsAdd),
        ("Kicker", "geometry.radius") => Some(P::KickerRadius),
        ("Kicker", "geometry.orientation") => Some(P::KickerOrientation),
        ("Kicker", "physics.scatter") => Some(P::KickerScatter),
        ("Kicker", "physics.hit_accuracy") => Some(P::KickerHitAccuracy),
        ("Kicker", "geometry.hit_height") => Some(P::KickerHitHeight),
        ("Primitive", "physics.elasticity") => Some(P::PrimitiveElasticity),
        ("Primitive", "physics.friction") => Some(P::PrimitiveFriction),
        ("Primitive", "rendering.depth_bias") => Some(P::PrimitiveDepthBias),
        ("Primitive", "physics.threshold") => Some(P::PrimitiveThreshold),
        ("Primitive", "physics.elasticity_falloff") => Some(P::PrimitiveElasticityFalloff),
        ("Primitive", "physics.scatter") => Some(P::PrimitiveScatter),
        ("Primitive", "physics.collision_reduction_factor") => {
            Some(P::PrimitiveCollisionReductionFactor)
        }
        ("Primitive", "rendering.alpha") => Some(P::PrimitiveAlpha),
        ("Primitive", "rendering.reflection_strength") => Some(P::PrimitiveReflectionStrength),
        ("Primitive", "rendering.refraction_thickness") => Some(P::PrimitiveRefractionThickness),
        ("Flasher", "geometry.height") => Some(P::FlasherHeight),
        ("Flasher", "geometry.rot_x") => Some(P::FlasherRotationX),
        ("Flasher", "geometry.rot_y") => Some(P::FlasherRotationY),
        ("Flasher", "geometry.rot_z") => Some(P::FlasherRotationZ),
        ("Flasher", "rendering.modulate_vs_add") => Some(P::FlasherModulateVsAdd),
        ("Flasher", "rendering.depth_bias") => Some(P::FlasherDepthBias),
        ("Flasher", "geometry.pos_x") => Some(P::FlasherPositionX),
        ("Flasher", "geometry.pos_y") => Some(P::FlasherPositionY),
        ("Plunger", "geometry.width") => Some(P::PlungerWidth),
        ("Plunger", "geometry.height") => Some(P::PlungerHeight),
        ("Plunger", "geometry.z_adjust") => Some(P::PlungerZAdjust),
        ("Plunger", "geometry.stroke") => Some(P::PlungerStroke),
        ("Plunger", "physics.speed_pull") => Some(P::PlungerSpeedPull),
        ("Plunger", "physics.speed_fire") => Some(P::PlungerSpeedFire),
        ("Plunger", "physics.mech_strength") => Some(P::PlungerMechStrength),
        ("Plunger", "geometry.park_position") => Some(P::PlungerParkPosition),
        ("Plunger", "physics.scatter_velocity") => Some(P::PlungerScatterVelocity),
        ("Plunger", "physics.momentum_xfer") => Some(P::PlungerMomentumXfer),
        ("Plunger", "geometry.rod_diam") => Some(P::PlungerRodDiam),
        ("Plunger", "geometry.ring_gap") => Some(P::PlungerRingGap),
        ("Plunger", "geometry.ring_diam") => Some(P::PlungerRingDiam),
        ("Plunger", "geometry.ring_width") => Some(P::PlungerRingWidth),
        ("Plunger", "geometry.spring_diam") => Some(P::PlungerSpringDiam),
        ("Plunger", "geometry.spring_gauge") => Some(P::PlungerSpringGauge),
        ("Plunger", "geometry.spring_loops") => Some(P::PlungerSpringLoops),
        ("Plunger", "geometry.spring_end_loops") => Some(P::PlungerSpringEndLoops),
        ("Spinner", "geometry.rotation") => Some(P::SpinnerRotation),
        ("Spinner", "geometry.height") => Some(P::SpinnerHeight),
        ("Spinner", "geometry.length") => Some(P::SpinnerLength),
        ("Spinner", "physics.damping") => Some(P::SpinnerDamping),
        ("Spinner", "physics.elasticity") => Some(P::SpinnerElasticity),
        ("Gate", "geometry.length") => Some(P::GateLength),
        ("Gate", "geometry.height") => Some(P::GateHeight),
        ("Gate", "geometry.rotation") => Some(P::GateRotation),
        ("Gate", "physics.elasticity") => Some(P::GateElasticity),
        ("Gate", "physics.friction") => Some(P::GateFriction),
        ("Gate", "physics.damping") => Some(P::GateDamping),
        ("Gate", "physics.gravity_factor") => Some(P::GateGravityFactor),
        ("Wall", "physics.threshold") => Some(P::WallThreshold),
        ("Wall", "physics.slingshot_force") => Some(P::WallSlingshotForce),
        ("Wall", "physics.slingshot_threshold") => Some(P::WallSlingshotThreshold),
        ("Wall", "physics.elasticity") => Some(P::WallElasticity),
        ("Wall", "physics.elasticity_falloff") => Some(P::WallElasticityFalloff),
        ("Wall", "physics.friction") => Some(P::WallFriction),
        ("Wall", "physics.scatter") => Some(P::WallScatter),
        ("Ramp", "geometry.height_bottom") => Some(P::RampHeightBottom),
        ("Ramp", "geometry.height_top") => Some(P::RampHeightTop),
        ("Ramp", "geometry.width_bottom") => Some(P::RampWidthBottom),
        ("Ramp", "geometry.width_top") => Some(P::RampWidthTop),
        ("Ramp", "geometry.left_wall_height") => Some(P::RampLeftWallHeight),
        ("Ramp", "geometry.right_wall_height") => Some(P::RampRightWallHeight),
        ("Ramp", "geometry.left_wall_height_visible") => Some(P::RampLeftWallHeightVisible),
        ("Ramp", "geometry.right_wall_height_visible") => Some(P::RampRightWallHeightVisible),
        ("Ramp", "physics.threshold") => Some(P::RampThreshold),
        ("Ramp", "physics.elasticity") => Some(P::RampElasticity),
        ("Ramp", "physics.friction") => Some(P::RampFriction),
        ("Ramp", "physics.scatter") => Some(P::RampScatter),
        ("Ramp", "rendering.depth_bias") => Some(P::RampDepthBias),
        ("Rubber", "geometry.height") => Some(P::RubberHeight),
        ("Rubber", "geometry.hit_height") => Some(P::RubberHitHeight),
        ("Rubber", "physics.elasticity") => Some(P::RubberElasticity),
        ("Rubber", "physics.elasticity_falloff") => Some(P::RubberElasticityFalloff),
        ("Rubber", "physics.friction") => Some(P::RubberFriction),
        ("Rubber", "physics.scatter") => Some(P::RubberScatter),
        ("Rubber", "geometry.rotation_x") => Some(P::RubberRotationX),
        ("Rubber", "geometry.rotation_y") => Some(P::RubberRotationY),
        ("Rubber", "geometry.rotation_z") => Some(P::RubberRotationZ),
        ("Trigger", "geometry.hit_height") => Some(P::TriggerHitHeight),
        ("HitTarget", "geometry.rotation_z") => Some(P::HitTargetRotation),
        ("HitTarget", "physics.threshold") => Some(P::HitTargetThreshold),
        ("HitTarget", "physics.elasticity") => Some(P::HitTargetElasticity),
        ("HitTarget", "physics.elasticity_falloff") => Some(P::HitTargetElasticityFalloff),
        ("HitTarget", "physics.friction") => Some(P::HitTargetFriction),
        ("HitTarget", "physics.scatter") => Some(P::HitTargetScatter),
        ("HitTarget", "rendering.depth_bias") => Some(P::HitTargetDepthBias),
        ("HitTarget", "physics.drop_speed") => Some(P::HitTargetDropSpeed),
        ("Decal", "geometry.width") => Some(P::DecalWidth),
        ("Decal", "geometry.height") => Some(P::DecalHeight),
        ("Decal", "geometry.rotation") => Some(P::DecalRotation),
        _ => None,
    };

    if let Some(prop) = numeric_prop {
        return match (json_f32(before), json_f32(after)) {
            (Some(old), Some(new)) if old.to_bits() != new.to_bits() => {
                MappedObjectField::Numeric(vec![(prop, old, new)])
            }
            (Some(_), Some(_)) => MappedObjectField::Unsupported("No f32 value change".into()),
            _ => MappedObjectField::Unsupported(format!(
                "Field {field} is absent or non-finite on base or edited object"
            )),
        };
    }

    MappedObjectField::Unsupported(format!(
        "Field {field} on {item_type} is outside the typed BIFF patch allowlist"
    ))
}

fn collect_all_named(
    base: &Path,
    edited: &Path,
    kinds: &[named_diff::Kind],
) -> Result<Vec<named_diff::Row>> {
    let mut start = 0usize;
    let mut rows = Vec::new();
    for _ in 0..MAX_PAGES {
        let page = named_diff::compare(
            base,
            edited,
            kinds,
            &named_diff::Query {
                start_index: Some(start),
                limit: Some(PAGE_SIZE),
                include_unchanged: Some(false),
            },
        )?;
        rows.extend(page.rows);
        match page.next_index {
            Some(next) if next > start => start = next,
            Some(_) => bail!("Named diff cursor failed to advance"),
            None => return Ok(rows),
        }
    }
    bail!("Named diff exceeded maximum pagination budget")
}

fn collect_all_fields(base: &Path, edited: &Path, name: &str) -> Result<field_diff::Comparison> {
    let mut start = 0usize;
    let mut first: Option<field_diff::Comparison> = None;
    for _ in 0..MAX_PAGES {
        let page = field_diff::compare(
            base,
            edited,
            name,
            &field_diff::Query {
                start_index: Some(start),
                limit: Some(PAGE_SIZE),
            },
        )?;
        let next = page.next_index;
        if let Some(acc) = &mut first {
            acc.changes.extend(page.changes);
            acc.next_index = next;
        } else {
            first = Some(page);
        }
        match next {
            Some(n) if n > start => start = n,
            Some(_) => bail!("Field diff cursor failed to advance"),
            None => break,
        }
    }
    first.context("Field comparison returned no data")
}

fn collect_all_streams(base: &Path, edited: &Path) -> Result<semantic_diff::Comparison> {
    let mut start = 0usize;
    let mut first: Option<semantic_diff::Comparison> = None;
    for _ in 0..MAX_PAGES {
        let page = semantic_diff::compare(
            base,
            edited,
            &semantic_diff::Query {
                start_index: Some(start),
                limit: Some(PAGE_SIZE),
            },
        )?;
        let next = page.next_index;
        if let Some(acc) = &mut first {
            acc.changes.extend(page.changes);
            acc.next_index = next;
        } else {
            first = Some(page);
        }
        match next {
            Some(n) if n > start => start = n,
            Some(_) => bail!("Semantic diff cursor failed to advance"),
            None => break,
        }
    }
    first.context("Semantic diff returned no data")
}

pub fn plan_import(
    projects: &ProjectWorkspace,
    project_path: &str,
    working_copy_dir: &Path,
    edited_vpx: &Path,
    scope: &[ImportScope],
    profile_override: Option<&Profile>,
    roots: &ScriptRoots,
) -> Result<ImportPlanReport> {
    validate_scope(scope)?;
    let (manifest, base_vpx, _baseline, mut sidecar_findings) = revalidate_base(
        projects,
        project_path,
        working_copy_dir,
        None,
        None,
        None,
        profile_override,
        roots,
    )?;

    let edited_meta = fs::symlink_metadata(edited_vpx)
        .with_context(|| format!("Edited table not found: {}", edited_vpx.display()))?;
    if !edited_meta.is_file() || project::is_reparse(&edited_meta) {
        bail!("Edited table must be a regular file without symlinks");
    }
    let edited_fp = change_plan::fingerprint(edited_vpx)?;
    let probe_profile = profile_override
        .cloned()
        .or_else(|| {
            manifest
                .effective_script
                .as_ref()
                .map(|s| s.profile.clone())
        })
        .unwrap_or_else(default_probe_profile);
    let edited_name = edited_vpx
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("edited.vpx");
    sidecar_findings.push(sidecar_finding_for(
        "edited",
        edited_vpx,
        edited_name,
        &probe_profile,
        roots,
    )?);

    let preservation =
        project_preservation::compare(&base_vpx, edited_vpx, project::VPXTOOL_PINNED_VERSION)?;
    let semantic = collect_all_streams(&base_vpx, edited_vpx)?;
    let object_rows = collect_all_named(&base_vpx, edited_vpx, &[named_diff::Kind::Object])?;
    let asset_rows = collect_all_named(
        &base_vpx,
        edited_vpx,
        &[named_diff::Kind::Image, named_diff::Kind::Sound],
    )?;

    let mut selected_candidates = Vec::new();
    let mut unsupported_selections = Vec::new();
    let mut proven_incidental_changes = Vec::new();
    let mut rename_or_ambiguity_findings = Vec::new();
    let mut verified_normalizations = Vec::new();
    let mut metadata_changes = Vec::new();
    let mut unresolved_native_differences = Vec::new();
    let mut blockers = Vec::new();
    let mut accounted_edited_item_streams = BTreeSet::<String>::new();

    if preservation.native.settings_may_be_truncated {
        unresolved_native_differences.push(UnresolvedNativeDifference {
            source: "gamedata".into(),
            stream_path: Some("/GameStg/GameData".into()),
            evidence: "settings_may_be_truncated".into(),
            detail: "Native table setting list may be truncated".into(),
        });
    }

    // Track object rows and check rename/ambiguity + field diffs + exact BIFF byte accounting.
    let mut added_objects = Vec::new();
    let mut removed_objects = Vec::new();
    let mut matched_modified_objects = BTreeSet::<String>::new();

    for row in &object_rows {
        let actual_name = row
            .before
            .as_ref()
            .map(|s| s.name.as_str())
            .or_else(|| row.after.as_ref().map(|s| s.name.as_str()))
            .unwrap_or(row.match_name.as_str());
        match row.status.as_str() {
            "ambiguous" => {
                rename_or_ambiguity_findings.push(RenameOrAmbiguityFinding {
                    kind: row.kind,
                    name: actual_name.into(),
                    status: "ambiguous".into(),
                    reason: "Duplicate or empty object identity cannot be paired safely".into(),
                });
                if scope.iter().any(|entry| {
                    matches!(entry, ImportScope::Object { name, .. } if name.eq_ignore_ascii_case(actual_name))
                }) {
                    unsupported_selections.push(CandidateChange {
                        selection_id: format!("object:{}:ambiguous", row.match_name),
                        category: "object_identity".into(),
                        target: actual_name.into(),
                        field: None,
                        before: Value::Null,
                        after: Value::Null,
                        scope_classification: "in_scope".into(),
                        supported: false,
                        unsupported_reason: Some(
                            "Duplicate or empty object identity cannot be selectively imported".into(),
                        ),
                        operation: None,
                    });
                }
            }
            "added" => {
                added_objects.push(row);
            }
            "removed" => {
                removed_objects.push(row);
            }
            "moved_only" => {
                if let Some(after) = &row.after {
                    accounted_edited_item_streams
                        .insert(format!("/GameStg/GameItem{}", after.index));
                }
            }
            "modified" => {
                matched_modified_objects.insert(row.match_name.clone());
                let Some(before_slot) = &row.before else {
                    continue;
                };
                let Some(after_slot) = &row.after else {
                    continue;
                };
                let comparison = collect_all_fields(&base_vpx, edited_vpx, actual_name)?;
                let edited_stream_path = format!("/GameStg/GameItem{}", after_slot.index);
                if !comparison.selected_fields_compared
                    || comparison.before.properties_truncated
                    || comparison.after.properties_truncated
                {
                    let in_scope = scope.iter().any(|entry| match entry {
                        ImportScope::Object { name, .. } => name.eq_ignore_ascii_case(actual_name),
                        ImportScope::Subsystem { subsystem } => matches!(
                            (subsystem, comparison.before.item_type.as_str()),
                            (Subsystem::Lighting, "Light" | "Flasher")
                                | (Subsystem::Timers, "Timer")
                        ),
                        _ => false,
                    });
                    let candidate = CandidateChange {
                        selection_id: format!("object:{}:unsupported", actual_name),
                        category: "object".into(),
                        target: actual_name.into(),
                        field: None,
                        before: Value::Null,
                        after: Value::Null,
                        scope_classification: if in_scope {
                            "in_scope".into()
                        } else {
                            "out_of_scope".into()
                        },
                        supported: false,
                        unsupported_reason: Some(
                            "Object type or decoded properties are unsupported or truncated".into(),
                        ),
                        operation: None,
                    };
                    if in_scope {
                        unsupported_selections.push(candidate);
                    } else {
                        unresolved_native_differences.push(UnresolvedNativeDifference {
                            source: format!("object:{actual_name}"),
                            stream_path: Some(edited_stream_path),
                            evidence: "unsupported_or_truncated_object_fields".into(),
                            detail: format!(
                                "Modified object {actual_name} ({}) cannot be fully decoded",
                                comparison.before.item_type
                            ),
                        });
                    }
                    continue;
                }

                // Simulate applying all mapped field edits onto base raw GameItem bytes
                // to check for any residual unmodeled native BIFF differences.
                let mut simulated_raw = apply_property::read_item_at(&base_vpx, before_slot.index)?;
                let edited_raw = apply_property::read_item_at(edited_vpx, after_slot.index)?;
                let mut all_fields_mapped_and_patched = true;

                for ch in &comparison.changes {
                    let in_scope = scope_matches_field(
                        scope,
                        actual_name,
                        &comparison.before.item_type,
                        &ch.field,
                    );
                    let mapped = map_object_field(
                        &comparison.before.item_type,
                        &ch.field,
                        ch.before.as_ref(),
                        ch.after.as_ref(),
                    );
                    match mapped {
                        MappedObjectField::Numeric(edits) => {
                            for (prop, old_val, new_val) in edits {
                                let edit = property_plan::Edit {
                                    expected_source_sha256: manifest.base_table.sha256.clone(),
                                    index: before_slot.index,
                                    expected_name: actual_name.into(),
                                    property: prop,
                                    expected_value: old_val,
                                    new_value: new_val,
                                };
                                match property_plan::plan(&base_vpx, BASE_VPX_NAME, &edit) {
                                    Ok(plan) => {
                                        if let Ok(next_raw) =
                                            apply_property::patched(&simulated_raw, &plan)
                                        {
                                            simulated_raw = next_raw;
                                        } else {
                                            all_fields_mapped_and_patched = false;
                                        }
                                        let sel_id = format!(
                                            "object:{}:{}:{:?}",
                                            actual_name, ch.field, prop
                                        );
                                        let candidate = CandidateChange {
                                            selection_id: sel_id,
                                            category: "object_property".into(),
                                            target: actual_name.into(),
                                            field: Some(ch.field.clone()),
                                            before: serde_json::json!(old_val),
                                            after: serde_json::json!(new_val),
                                            scope_classification: if in_scope {
                                                "in_scope".into()
                                            } else {
                                                "out_of_scope".into()
                                            },
                                            supported: true,
                                            unsupported_reason: None,
                                            operation: Some(ImportOperation::ObjectProperty(plan)),
                                        };
                                        if in_scope {
                                            selected_candidates.push(candidate);
                                        } else {
                                            proven_incidental_changes.push(candidate);
                                        }
                                    }
                                    Err(err) => {
                                        all_fields_mapped_and_patched = false;
                                        let candidate = CandidateChange {
                                            selection_id: format!(
                                                "object:{}:{}:{:?}:unsupported",
                                                actual_name, ch.field, prop
                                            ),
                                            category: "object_property".into(),
                                            target: actual_name.into(),
                                            field: Some(ch.field.clone()),
                                            before: ch.before.clone().unwrap_or(Value::Null),
                                            after: ch.after.clone().unwrap_or(Value::Null),
                                            scope_classification: if in_scope {
                                                "in_scope".into()
                                            } else {
                                                "out_of_scope".into()
                                            },
                                            supported: false,
                                            unsupported_reason: Some(err.to_string()),
                                            operation: None,
                                        };
                                        if in_scope {
                                            unsupported_selections.push(candidate);
                                        } else {
                                            proven_incidental_changes.push(candidate);
                                        }
                                    }
                                }
                            }
                        }
                        MappedObjectField::Typed(tf, old_val, new_val) => {
                            let edit = typed_property::Edit {
                                expected_source_sha256: manifest.base_table.sha256.clone(),
                                index: before_slot.index,
                                expected_name: actual_name.into(),
                                field: tf,
                                expected_value: old_val,
                                new_value: new_val,
                            };
                            match typed_property::plan(&base_vpx, BASE_VPX_NAME, &edit) {
                                Ok(plan) => {
                                    if let Ok(next_raw) =
                                        typed_property::patch(&simulated_raw, &plan)
                                    {
                                        simulated_raw = next_raw;
                                    } else {
                                        all_fields_mapped_and_patched = false;
                                    }
                                    let sel_id = format!("object:{}:{}", actual_name, ch.field);
                                    let candidate = CandidateChange {
                                        selection_id: sel_id,
                                        category: "typed_property".into(),
                                        target: actual_name.into(),
                                        field: Some(ch.field.clone()),
                                        before: ch.before.clone().unwrap_or(Value::Null),
                                        after: ch.after.clone().unwrap_or(Value::Null),
                                        scope_classification: if in_scope {
                                            "in_scope".into()
                                        } else {
                                            "out_of_scope".into()
                                        },
                                        supported: true,
                                        unsupported_reason: None,
                                        operation: Some(ImportOperation::TypedProperty(plan)),
                                    };
                                    if in_scope {
                                        selected_candidates.push(candidate);
                                    } else {
                                        proven_incidental_changes.push(candidate);
                                    }
                                }
                                Err(err) => {
                                    all_fields_mapped_and_patched = false;
                                    let candidate = CandidateChange {
                                        selection_id: format!(
                                            "object:{}:{}:unsupported",
                                            actual_name, ch.field
                                        ),
                                        category: "typed_property".into(),
                                        target: actual_name.into(),
                                        field: Some(ch.field.clone()),
                                        before: ch.before.clone().unwrap_or(Value::Null),
                                        after: ch.after.clone().unwrap_or(Value::Null),
                                        scope_classification: if in_scope {
                                            "in_scope".into()
                                        } else {
                                            "out_of_scope".into()
                                        },
                                        supported: false,
                                        unsupported_reason: Some(err.to_string()),
                                        operation: None,
                                    };
                                    if in_scope {
                                        unsupported_selections.push(candidate);
                                    } else {
                                        proven_incidental_changes.push(candidate);
                                    }
                                }
                            }
                        }
                        MappedObjectField::Unsupported(reason) => {
                            all_fields_mapped_and_patched = false;
                            let candidate = CandidateChange {
                                selection_id: format!(
                                    "object:{}:{}:unsupported",
                                    actual_name, ch.field
                                ),
                                category: "object_field".into(),
                                target: actual_name.into(),
                                field: Some(ch.field.clone()),
                                before: ch.before.clone().unwrap_or(Value::Null),
                                after: ch.after.clone().unwrap_or(Value::Null),
                                scope_classification: if in_scope {
                                    "in_scope".into()
                                } else {
                                    "out_of_scope".into()
                                },
                                supported: false,
                                unsupported_reason: Some(reason.clone()),
                                operation: None,
                            };
                            if in_scope {
                                unsupported_selections.push(candidate);
                            } else {
                                proven_incidental_changes.push(candidate);
                                unresolved_native_differences.push(UnresolvedNativeDifference {
                                    source: format!("object:{actual_name}:{}", ch.field),
                                    stream_path: Some(edited_stream_path.clone()),
                                    evidence: "unmapped_object_field_change".into(),
                                    detail: reason,
                                });
                            }
                        }
                    }
                }

                if all_fields_mapped_and_patched && simulated_raw == edited_raw {
                    accounted_edited_item_streams.insert(edited_stream_path);
                } else if all_fields_mapped_and_patched {
                    unresolved_native_differences.push(UnresolvedNativeDifference {
                        source: format!("object:{actual_name}"),
                        stream_path: Some(edited_stream_path),
                        evidence: "unmodeled_item_stream_bytes".into(),
                        detail: format!(
                            "GameItem stream bytes for {actual_name} differ beyond decoded supported fields"
                        ),
                    });
                }
            }
            _ => {}
        }
    }

    // Check added/removed objects (including potential renames).
    for row in &removed_objects {
        let name = row
            .before
            .as_ref()
            .map(|s| s.name.as_str())
            .unwrap_or(row.match_name.as_str());
        let possible_rename = row.before.as_ref().is_some_and(|b| {
            added_objects.iter().any(|a| {
                a.after
                    .as_ref()
                    .is_some_and(|slot| slot.item_type == b.item_type)
            })
        });
        let status = if possible_rename {
            "rename_ambiguity"
        } else {
            "removed"
        };
        let reason = if possible_rename {
            "Object disappeared while a same-type object appeared; possible rename cannot be paired safely"
        } else {
            "Object removal is outside selective in-place editor import"
        };
        rename_or_ambiguity_findings.push(RenameOrAmbiguityFinding {
            kind: row.kind,
            name: name.into(),
            status: status.into(),
            reason: reason.into(),
        });
        unresolved_native_differences.push(UnresolvedNativeDifference {
            source: format!("object:{name}"),
            stream_path: row
                .before
                .as_ref()
                .map(|s| format!("/GameStg/GameItem{}", s.index)),
            evidence: status.into(),
            detail: reason.into(),
        });
        if scope.iter().any(|entry| {
            matches!(entry, ImportScope::Object { name: target, .. } if target.eq_ignore_ascii_case(name))
        }) {
            unsupported_selections.push(CandidateChange {
                selection_id: format!("object:{}:{}", row.match_name, status),
                category: "object_identity".into(),
                target: name.into(),
                field: None,
                before: Value::Null,
                after: Value::Null,
                scope_classification: "in_scope".into(),
                supported: false,
                unsupported_reason: Some(reason.into()),
                operation: None,
            });
        }
    }
    for row in &added_objects {
        let name = row
            .after
            .as_ref()
            .map(|s| s.name.as_str())
            .unwrap_or(row.match_name.as_str());
        let possible_rename = row.after.as_ref().is_some_and(|a| {
            removed_objects.iter().any(|r| {
                r.before
                    .as_ref()
                    .is_some_and(|slot| slot.item_type == a.item_type)
            })
        });
        let status = if possible_rename {
            "rename_ambiguity"
        } else {
            "added"
        };
        let reason = if possible_rename {
            "New object appeared while a same-type object disappeared; possible rename cannot be paired safely"
        } else {
            "Object addition is outside selective in-place editor import"
        };
        rename_or_ambiguity_findings.push(RenameOrAmbiguityFinding {
            kind: row.kind,
            name: name.into(),
            status: status.into(),
            reason: reason.into(),
        });
        unresolved_native_differences.push(UnresolvedNativeDifference {
            source: format!("object:{name}"),
            stream_path: row
                .after
                .as_ref()
                .map(|s| format!("/GameStg/GameItem{}", s.index)),
            evidence: status.into(),
            detail: reason.into(),
        });
        if scope.iter().any(|entry| {
            matches!(entry, ImportScope::Object { name: target, .. } if target.eq_ignore_ascii_case(name))
        }) {
            unsupported_selections.push(CandidateChange {
                selection_id: format!("object:{}:{}", row.match_name, status),
                category: "object_identity".into(),
                target: name.into(),
                field: None,
                before: Value::Null,
                after: Value::Null,
                scope_classification: "in_scope".into(),
                supported: false,
                unsupported_reason: Some(reason.into()),
                operation: None,
            });
        }
    }

    // Check asset changes (always unsupported for selective editor import unless excluded cleanly;
    // any in-scope asset selection is explicitly rejected).
    for row in &asset_rows {
        let name = row
            .before
            .as_ref()
            .map(|s| s.name.as_str())
            .or_else(|| row.after.as_ref().map(|s| s.name.as_str()))
            .unwrap_or(row.match_name.as_str());
        if row.status == "ambiguous" {
            rename_or_ambiguity_findings.push(RenameOrAmbiguityFinding {
                kind: row.kind,
                name: name.into(),
                status: "ambiguous".into(),
                reason: "Duplicate or empty asset identity cannot be paired safely".into(),
            });
        }
        let in_scope = scope.iter().any(|entry| match (entry, row.kind) {
            (ImportScope::Image { name: target }, named_diff::Kind::Image)
            | (ImportScope::Sound { name: target }, named_diff::Kind::Sound) => {
                target.eq_ignore_ascii_case(name)
            }
            (
                ImportScope::Subsystem {
                    subsystem: Subsystem::Audio,
                },
                named_diff::Kind::Sound,
            ) => true,
            _ => false,
        });
        let candidate = CandidateChange {
            selection_id: format!("asset:{:?}:{}", row.kind, row.match_name),
            category: "asset".into(),
            target: name.into(),
            field: None,
            before: Value::Null,
            after: Value::Null,
            scope_classification: if in_scope {
                "in_scope".into()
            } else {
                "out_of_scope".into()
            },
            supported: false,
            unsupported_reason: Some(
                "Binary asset changes in editor saves require explicit asset replacement tooling rather than selective property import".into(),
            ),
            operation: None,
        };
        if in_scope {
            unsupported_selections.push(candidate);
        } else {
            proven_incidental_changes.push(candidate);
        }
    }

    // Validate requested object/field scopes against observed objects when explicitly named.
    for entry in scope {
        if let ImportScope::Object { name, fields } = entry
            && let Some(fields) = fields
            && matched_modified_objects.contains(&name.to_ascii_lowercase())
        {
            for requested_field in fields {
                let seen = selected_candidates
                    .iter()
                    .chain(unsupported_selections.iter())
                    .any(|c| {
                        c.target.eq_ignore_ascii_case(name)
                            && c.field.as_deref() == Some(requested_field.as_str())
                    });
                if !seen {
                    // Verify if field is valid on that object type at all or unchanged.
                    let items = vpx::open(&base_vpx)?.read_gameitems()?;
                    if let Some(item) = items.iter().find(|i| i.name().eq_ignore_ascii_case(name)) {
                        let props = crate::object_properties::properties(0, item);
                        if props.properties_supported {
                            let mapped = map_object_field(
                                &props.item_type,
                                requested_field,
                                Some(&Value::from(0.0)),
                                Some(&Value::from(1.0)),
                            );
                            if matches!(mapped, MappedObjectField::Unsupported(_)) {
                                unsupported_selections.push(CandidateChange {
                                    selection_id: format!(
                                        "object:{}:{}:unsupported_scope",
                                        name, requested_field
                                    ),
                                    category: "object_field".into(),
                                    target: name.clone(),
                                    field: Some(requested_field.clone()),
                                    before: Value::Null,
                                    after: Value::Null,
                                    scope_classification: "in_scope".into(),
                                    supported: false,
                                    unsupported_reason: Some(format!(
                                        "Requested field {requested_field} on {} is unsupported",
                                        props.item_type
                                    )),
                                    operation: None,
                                });
                            }
                        }
                    }
                }
            }
        }
    }

    // Table global settings from semantic_diff.
    for change in &semantic.setting_changes {
        let in_scope = scope_matches_setting(scope, &change.field);
        if let Some(prop) = map_table_setting_property(&change.field) {
            let (Some(old_val), Some(new_val)) = (
                json_f32(Some(&change.before)),
                json_f32(Some(&change.after)),
            ) else {
                let candidate = CandidateChange {
                    selection_id: format!("setting:{}:unsupported", change.field),
                    category: "table_property".into(),
                    target: change.field.clone(),
                    field: Some(change.field.clone()),
                    before: change.before.clone(),
                    after: change.after.clone(),
                    scope_classification: if in_scope {
                        "in_scope".into()
                    } else {
                        "out_of_scope".into()
                    },
                    supported: false,
                    unsupported_reason: Some("Table setting is non-numeric or non-finite".into()),
                    operation: None,
                };
                if in_scope {
                    unsupported_selections.push(candidate);
                } else {
                    proven_incidental_changes.push(candidate);
                }
                continue;
            };
            let edit = table_plan::Edit {
                expected_source_sha256: manifest.base_table.sha256.clone(),
                property: prop,
                expected_value: old_val,
                new_value: new_val,
            };
            match table_plan::plan(&base_vpx, BASE_VPX_NAME, &edit) {
                Ok(plan) => {
                    let candidate = CandidateChange {
                        selection_id: format!("setting:{}", change.field),
                        category: "table_property".into(),
                        target: change.field.clone(),
                        field: Some(change.field.clone()),
                        before: change.before.clone(),
                        after: change.after.clone(),
                        scope_classification: if in_scope {
                            "in_scope".into()
                        } else {
                            "out_of_scope".into()
                        },
                        supported: true,
                        unsupported_reason: None,
                        operation: Some(ImportOperation::TableProperty(plan)),
                    };
                    if in_scope {
                        selected_candidates.push(candidate);
                    } else {
                        proven_incidental_changes.push(candidate);
                    }
                }
                Err(err) => {
                    let candidate = CandidateChange {
                        selection_id: format!("setting:{}:unsupported", change.field),
                        category: "table_property".into(),
                        target: change.field.clone(),
                        field: Some(change.field.clone()),
                        before: change.before.clone(),
                        after: change.after.clone(),
                        scope_classification: if in_scope {
                            "in_scope".into()
                        } else {
                            "out_of_scope".into()
                        },
                        supported: false,
                        unsupported_reason: Some(err.to_string()),
                        operation: None,
                    };
                    if in_scope {
                        unsupported_selections.push(candidate);
                    } else {
                        proven_incidental_changes.push(candidate);
                    }
                }
            }
        } else {
            let candidate = CandidateChange {
                selection_id: format!("setting:{}:unsupported", change.field),
                category: "table_setting".into(),
                target: change.field.clone(),
                field: Some(change.field.clone()),
                before: change.before.clone(),
                after: change.after.clone(),
                scope_classification: if in_scope {
                    "in_scope".into()
                } else {
                    "out_of_scope".into()
                },
                supported: false,
                unsupported_reason: Some(format!(
                    "Table setting '{}' is outside the supported table_plan allowlist",
                    change.field
                )),
                operation: None,
            };
            if in_scope {
                unsupported_selections.push(candidate);
            } else {
                proven_incidental_changes.push(candidate);
            }
        }
    }

    // Embedded script change.
    if semantic.script.changed {
        let in_scope = scope_matches_script(scope);
        let base_script = vpx::open(&base_vpx)?.read_gamedata()?.code.string;
        let edited_script = vpx::open(edited_vpx)?.read_gamedata()?.code.string;
        let plan_result = if base_script.len() <= 8192 && edited_script.len() <= 8192 {
            change_plan::plan_full(
                &base_vpx,
                BASE_VPX_NAME,
                &change_plan::FullEdit {
                    expected_source_sha256: manifest.base_table.sha256.clone(),
                    expected_script_sha256: change_plan::sha(base_script.as_bytes()),
                    new_text: edited_script.clone(),
                },
            )
        } else {
            change_plan::plan(
                &base_vpx,
                BASE_VPX_NAME,
                &change_plan::Edit {
                    expected_source_sha256: manifest.base_table.sha256.clone(),
                    old_text: base_script.clone(),
                    new_text: edited_script.clone(),
                },
            )
        };
        let before_summary = serde_json::json!({
            "sha256": change_plan::sha(base_script.as_bytes()),
            "bytes": base_script.len(),
        });
        let after_summary = serde_json::json!({
            "sha256": change_plan::sha(edited_script.as_bytes()),
            "bytes": edited_script.len(),
        });
        match plan_result {
            Ok(plan) => {
                let candidate = CandidateChange {
                    selection_id: "script:embedded".into(),
                    category: "script".into(),
                    target: "embedded_script".into(),
                    field: None,
                    before: before_summary,
                    after: after_summary,
                    scope_classification: if in_scope {
                        "in_scope".into()
                    } else {
                        "out_of_scope".into()
                    },
                    supported: true,
                    unsupported_reason: None,
                    operation: Some(ImportOperation::Script(plan)),
                };
                if in_scope {
                    selected_candidates.push(candidate);
                } else {
                    proven_incidental_changes.push(candidate);
                }
            }
            Err(err) => {
                let candidate = CandidateChange {
                    selection_id: "script:embedded:unsupported".into(),
                    category: "script".into(),
                    target: "embedded_script".into(),
                    field: None,
                    before: before_summary,
                    after: after_summary,
                    scope_classification: if in_scope {
                        "in_scope".into()
                    } else {
                        "out_of_scope".into()
                    },
                    supported: false,
                    unsupported_reason: Some(err.to_string()),
                    operation: None,
                };
                if in_scope {
                    unsupported_selections.push(candidate);
                } else {
                    proven_incidental_changes.push(candidate);
                }
            }
        }
    }

    // Check explicit unsupported settings requested in scope.
    for entry in scope {
        if let ImportScope::Setting { name } = entry
            && map_table_setting_property(name).is_none()
            && semantic.setting_changes.iter().all(|c| &c.field != name)
        {
            unsupported_selections.push(CandidateChange {
                selection_id: format!("setting:{name}:unsupported_scope"),
                category: "table_setting".into(),
                target: name.clone(),
                field: Some(name.clone()),
                before: Value::Null,
                after: Value::Null,
                scope_classification: "in_scope".into(),
                supported: false,
                unsupported_reason: Some(format!(
                    "Requested setting '{name}' is outside the supported table_plan allowlist"
                )),
                operation: None,
            });
        }
    }

    // Correlate native stream findings from project_preservation with accounted streams.
    for finding in &preservation.evidence.stream_findings {
        let Some(stream_change) = semantic.changes.get(finding.stream_index) else {
            continue;
        };
        if finding
            .categories
            .contains(&project_preservation::Category::VerifiedNormalization)
        {
            verified_normalizations.push(VerifiedNormalization {
                stream_path: stream_change.path.clone(),
                rule: finding.evidence.clone(),
            });
            continue;
        }
        if finding
            .categories
            .contains(&project_preservation::Category::Metadata)
        {
            metadata_changes.push(stream_change.path.clone());
            continue;
        }
        if stream_change.path == "/GameStg/GameData" {
            if let Some(gd) = &preservation.evidence.game_data
                && gd.unknown_remainder
            {
                unresolved_native_differences.push(UnresolvedNativeDifference {
                    source: "gamedata".into(),
                    stream_path: Some("/GameStg/GameData".into()),
                    evidence: "gamedata_unknown_remainder".into(),
                    detail: format!(
                        "Unexplained GameData records: removed={}, unexplained_tags={:?}, sequence_changed={}",
                        gd.removed_records, gd.unexplained_tags, gd.tag_sequence_changed
                    ),
                });
            }
            continue;
        }
        if finding
            .categories
            .contains(&project_preservation::Category::Asset)
        {
            continue;
        }
        if accounted_edited_item_streams.contains(&stream_change.path) {
            continue;
        }
        if finding.unknown_remainder
            || finding
                .categories
                .contains(&project_preservation::Category::Loss)
            || finding
                .categories
                .contains(&project_preservation::Category::Unknown)
        {
            unresolved_native_differences.push(UnresolvedNativeDifference {
                source: "native_stream".into(),
                stream_path: Some(stream_change.path.clone()),
                evidence: finding.evidence.clone(),
                detail: format!(
                    "Native stream {} ({}) has unresolved differences",
                    stream_change.path, stream_change.change
                ),
            });
        }
    }
    if preservation.evidence.unassessed_streams > 0 {
        unresolved_native_differences.push(UnresolvedNativeDifference {
            source: "native_streams".into(),
            stream_path: None,
            evidence: "unassessed_streams".into(),
            detail: format!(
                "{} changed native streams were beyond the preservation detail page",
                preservation.evidence.unassessed_streams
            ),
        });
    }

    // Gather bounded dependency evidence for targets touching selected/incidental edits.
    let target_names: BTreeSet<String> = selected_candidates
        .iter()
        .chain(proven_incidental_changes.iter())
        .map(|c| c.target.clone())
        .collect();
    let base_refs = references::unified(
        &base_vpx,
        &references::UnifiedQuery {
            limit: Some(PAGE_SIZE),
            ..Default::default()
        },
    )?;
    let matching_edges: Vec<references::UnifiedEdge> = base_refs
        .edges
        .into_iter()
        .filter(|edge| {
            target_names.iter().any(|name| {
                edge.source_name.eq_ignore_ascii_case(name)
                    || edge.target_name.eq_ignore_ascii_case(name)
            })
        })
        .take(50)
        .collect();
    let dependency_evidence = DependencyEvidenceSummary {
        base_total_edges: base_refs.total_edges,
        truncated: base_refs.next_index.is_some(),
        target_names: target_names.into_iter().collect(),
        matching_edges,
    };

    if !unsupported_selections.is_empty() {
        blockers.push(format!(
            "{} unsupported selection(s) must be removed or excluded before export",
            unsupported_selections.len()
        ));
    }
    if !unresolved_native_differences.is_empty() {
        blockers.push(format!(
            "{} unresolved native difference(s) present; inspect and explicitly acknowledge before exporting",
            unresolved_native_differences.len()
        ));
    }
    if selected_candidates.is_empty() {
        blockers.push("No supported in-scope changes were found to import".into());
    }
    if selected_candidates.len() > MAX_IMPORT_OPS {
        blockers.push(format!(
            "Selected changes ({}) exceed the {MAX_IMPORT_OPS}-operation import limit",
            selected_candidates.len()
        ));
    }

    let ready_for_export = blockers.is_empty();
    let limitations = vec![
        "Static editor-save review only; table scripts and VPX runtime are never executed.".into(),
        "Renamed, added, removed, or duplicate-named objects cannot be selectively paired.".into(),
        "Unmodeled native records remain visible and cannot be silently dropped.".into(),
    ];

    let mut report = ImportPlanReport {
        schema_version: 1,
        plan_id: String::new(),
        project: manifest.project,
        working_copy_id: manifest.working_copy_id,
        base_table: manifest.base_table,
        edited_table: edited_fp,
        exact_table_match: semantic.exact_file_match,
        scope: scope.to_vec(),
        selected_candidates,
        unsupported_selections,
        proven_incidental_changes,
        rename_or_ambiguity_findings,
        verified_normalizations,
        metadata_changes,
        unresolved_native_differences,
        sidecar_findings,
        dependency_evidence,
        ready_for_export,
        blockers,
        limitations,
    };
    let mut id_bytes = b"vpx-mcp-editor-import-plan-v1\0".to_vec();
    id_bytes.extend(serde_json::to_vec(&report)?);
    report.plan_id = change_plan::sha(&id_bytes);
    Ok(report)
}

#[allow(clippy::too_many_arguments)]
pub fn select_and_export(
    projects: &ProjectWorkspace,
    project_path: &str,
    working_copy_dir: &Path,
    edited_vpx: &Path,
    scope: &[ImportScope],
    selected_ids: Option<&[String]>,
    excluded_ids: &[String],
    acknowledge_unresolved_native: bool,
    description: String,
    profile_override: Option<&Profile>,
    roots: &ScriptRoots,
) -> Result<SelectionReport> {
    validate_description(&description)?;
    let plan = plan_import(
        projects,
        project_path,
        working_copy_dir,
        edited_vpx,
        scope,
        profile_override,
        roots,
    )?;

    // Reject unsupported selections explicitly!
    if !plan.unsupported_selections.is_empty() {
        let reasons: Vec<String> = plan
            .unsupported_selections
            .iter()
            .map(|c| {
                format!(
                    "{}: {}",
                    c.selection_id,
                    c.unsupported_reason
                        .as_deref()
                        .unwrap_or("unsupported selection")
                )
            })
            .collect();
        bail!(
            "Unsupported editor-import selection(s) rejected: {}",
            reasons.join("; ")
        );
    }

    // Block silent exclusion of unresolved native differences unless explicitly acknowledged.
    if !plan.unresolved_native_differences.is_empty() && !acknowledge_unresolved_native {
        let summary: Vec<String> = plan
            .unresolved_native_differences
            .iter()
            .map(|u| format!("{} ({})", u.source, u.evidence))
            .collect();
        bail!(
            "Unresolved native differences block silent exclusion; inspect and acknowledge explicitly: {}",
            summary.join("; ")
        );
    }

    let base_vpx = working_copy_dir.join(BASE_VPX_NAME);
    let excluded_set: BTreeSet<&str> = excluded_ids.iter().map(String::as_str).collect();
    if let Some(requested) = selected_ids {
        let available: BTreeMap<&str, &CandidateChange> = plan
            .selected_candidates
            .iter()
            .map(|c| (c.selection_id.as_str(), c))
            .collect();
        for id in requested {
            if !available.contains_key(id.as_str()) {
                if let Some(unsup) = plan
                    .unsupported_selections
                    .iter()
                    .find(|c| &c.selection_id == id)
                {
                    bail!(
                        "Requested selection '{}' is unsupported: {}",
                        id,
                        unsup.unsupported_reason.as_deref().unwrap_or("unsupported")
                    );
                }
                bail!("Requested selection ID '{id}' is not among eligible in-scope changes");
            }
            if excluded_set.contains(id.as_str()) {
                bail!("Selection ID '{id}' cannot be both selected and excluded");
            }
        }
    }

    let mut chosen = Vec::new();
    let mut newly_excluded = plan.proven_incidental_changes.clone();
    let requested_set: Option<BTreeSet<&str>> =
        selected_ids.map(|ids| ids.iter().map(String::as_str).collect());
    for candidate in plan.selected_candidates {
        let keep = !excluded_set.contains(candidate.selection_id.as_str())
            && requested_set
                .as_ref()
                .is_none_or(|set| set.contains(candidate.selection_id.as_str()));
        if keep {
            chosen.push(candidate);
        } else {
            let mut moved = candidate;
            moved.scope_classification = "excluded_by_selection".into();
            newly_excluded.push(moved);
        }
    }

    if chosen.is_empty() {
        bail!("Selection produced zero approved operations");
    }
    if chosen.len() > MAX_IMPORT_OPS {
        bail!(
            "Selected operations ({}) exceed the {MAX_IMPORT_OPS}-operation portability limit",
            chosen.len()
        );
    }

    let mut operations = Vec::with_capacity(chosen.len());
    for item in &chosen {
        let Some(op) = &item.operation else {
            bail!(
                "Selected change '{}' has no typed operation",
                item.selection_id
            );
        };
        op.validate_against(&base_vpx, BASE_VPX_NAME)?;
        operations.push(op.clone());
    }

    // Also attach standard schema-v1 portable changeset when operations fit batch_plan (2..=8 ops).
    let portable_changeset = if (2..=8).contains(&operations.len()) {
        let batch_ops: Vec<batch_plan::Operation> = operations
            .iter()
            .map(ImportOperation::to_batch_operation)
            .collect();
        batch_plan::plan(&base_vpx, BASE_VPX_NAME, &batch_ops)
            .ok()
            .and_then(|batch| {
                changeset::create(&base_vpx, BASE_VPX_NAME, description.clone(), batch).ok()
            })
    } else {
        None
    };

    let wc_manifest = load_working_copy(working_copy_dir)?;
    let mut changeset = ImportChangeSet {
        schema_version: 1,
        import_id: String::new(),
        description,
        project: plan.project,
        working_copy_id: plan.working_copy_id,
        base_table: plan.base_table,
        edited_table: plan.edited_table,
        effective_script: wc_manifest.effective_script,
        scope: plan.scope,
        selected_changes: chosen,
        excluded_changes: newly_excluded,
        verified_normalizations: plan.verified_normalizations,
        metadata_changes: plan.metadata_changes,
        unresolved_native_differences: plan.unresolved_native_differences,
        sidecar_findings: plan.sidecar_findings,
        dependency_evidence: plan.dependency_evidence,
        operations,
        portable_changeset,
        apply_enabled: false,
    };
    changeset.import_id = import_id(&changeset)?;

    Ok(SelectionReport {
        schema_version: 1,
        import_id: changeset.import_id.clone(),
        selected_count: changeset.selected_changes.len(),
        excluded_count: changeset.excluded_changes.len(),
        unresolved_native_count: changeset.unresolved_native_differences.len(),
        portable_changeset_included: changeset.portable_changeset.is_some(),
        changeset,
    })
}

pub fn validate_import_changeset_envelope(changeset: &ImportChangeSet) -> Result<()> {
    validate_description(&changeset.description)?;
    if changeset.schema_version != 1
        || changeset.apply_enabled
        || changeset.operations.is_empty()
        || changeset.operations.len() > MAX_IMPORT_OPS
        || !is_sha256(&changeset.import_id)
        || !is_sha256(&changeset.working_copy_id)
    {
        bail!("Unsupported, empty, or apply-enabled import change set");
    }
    if import_id(changeset)? != changeset.import_id {
        bail!("Import change-set contents do not match import_id");
    }
    if let Some(portable) = &changeset.portable_changeset {
        changeset::inspect(portable)?;
        if portable.plan.source != changeset.base_table {
            bail!("Embedded portable changeset base differs from import base_table");
        }
    }
    Ok(())
}

fn validate_staged_candidate(
    base_vpx: &Path,
    stage_vpx: &Path,
    operations: &[ImportOperation],
) -> Result<()> {
    let mut item_ops = BTreeMap::<usize, Vec<&ImportOperation>>::new();
    let mut table_ops = Vec::new();
    let mut script_op: Option<&change_plan::Plan> = None;

    for op in operations {
        match op {
            ImportOperation::ObjectProperty(p) => item_ops.entry(p.index).or_default().push(op),
            ImportOperation::TypedProperty(p) => item_ops.entry(p.index).or_default().push(op),
            ImportOperation::TableProperty(p) => table_ops.push(p),
            ImportOperation::Script(p) => {
                if script_op.is_some() {
                    bail!("Duplicate script operation in import change set");
                }
                script_op = Some(p);
            }
        }
    }

    // Verify per-item final stream bytes equal sequential BIFF patching of base's item bytes.
    for (index, ops) in &item_ops {
        let mut expected_raw = apply_property::read_item_at(base_vpx, *index)?;
        for op in ops {
            match op {
                ImportOperation::ObjectProperty(p) => {
                    expected_raw = apply_property::patched(&expected_raw, p)?;
                }
                ImportOperation::TypedProperty(p) => {
                    expected_raw = typed_property::patch(&expected_raw, p)?;
                }
                _ => {}
            }
        }
        let actual_raw = apply_property::read_item_at(stage_vpx, *index)?;
        if actual_raw != expected_raw {
            bail!("Published item {index} differs from expected approved BIFF bytes");
        }
        let decoded = vpin::vpx::gameitem::read(&actual_raw)?;
        for op in ops {
            match op {
                ImportOperation::ObjectProperty(p) => {
                    if !apply_property::matches_plan(stage_vpx, p)? {
                        bail!("Object property readback mismatch on item {}", p.item_name);
                    }
                }
                ImportOperation::TypedProperty(p) => {
                    typed_property::verify_item(&decoded, p, p.new_value)?;
                }
                _ => {}
            }
        }
    }

    // Verify GameData stream equals patching all table properties + script on base's GameData.
    let (base_data, base_streams) = apply_plan::snapshot(base_vpx)?;
    let (stage_data, stage_streams) = apply_plan::snapshot(stage_vpx)?;
    let mut expected_data = base_data;
    for tp in table_ops {
        expected_data = table_plan::patch(&expected_data, tp.property, tp.old_value, tp.new_value)?;
    }
    if let Some(sp) = script_op {
        let stage_script = vpx::open(stage_vpx)?.read_gamedata()?.code.string;
        if change_plan::sha(stage_script.as_bytes()) != sp.proposed_script_sha256
            || stage_script.len() != sp.proposed_script_bytes
        {
            bail!("Stage script does not match approved script change");
        }
        apply_plan::check_only_code(&expected_data, &stage_data)?;
    } else if stage_data != expected_data {
        bail!("Stage GameData differs from expected approved table property patches");
    }

    // Verify all unrelated streams are byte-for-byte identical to base_vpx.
    let expected_changed: BTreeSet<PathBuf> = item_ops
        .keys()
        .map(|idx| crate::item_create::item_path(*idx))
        .collect();
    if base_streams.len() != stage_streams.len() {
        bail!("Unexpected stream count change in candidate");
    }
    for (path, fp) in &base_streams {
        if expected_changed.contains(path) {
            continue;
        }
        if stage_streams.get(path) != Some(fp) {
            bail!("Unrelated stream {} changed unexpectedly", path.display());
        }
    }
    Ok(())
}

pub(crate) fn apply_operations_to_stage(
    base_vpx: &Path,
    stage_vpx: &Path,
    operations: &[ImportOperation],
) -> Result<()> {
    copy_file_noclobber(base_vpx, stage_vpx)?;
    let (original_data, mut expected_streams) = apply_plan::snapshot(stage_vpx)?;
    let mut expected_data = original_data;
    let mut changed_items = BTreeMap::<usize, Vec<u8>>::new();
    let mut script_plan: Option<change_plan::Plan> = None;

    for op in operations {
        op.validate_against(base_vpx, op.source_path())?;
        match op {
            ImportOperation::ObjectProperty(p) => {
                let raw = match changed_items.remove(&p.index) {
                    Some(raw) => raw,
                    None => {
                        let slot = crate::item_create::item_path(p.index);
                        let raw = apply_property::read_item_at(stage_vpx, p.index)?;
                        if expected_streams.get(&slot)
                            != Some(&(raw.len() as u64, change_plan::sha(&raw)))
                        {
                            bail!("Base item snapshot mismatch");
                        }
                        raw
                    }
                };
                let next = apply_property::patched(&raw, p)?;
                changed_items.insert(p.index, next);
            }
            ImportOperation::TypedProperty(p) => {
                let raw = match changed_items.remove(&p.index) {
                    Some(raw) => raw,
                    None => {
                        let slot = crate::item_create::item_path(p.index);
                        let raw = apply_property::read_item_at(stage_vpx, p.index)?;
                        if expected_streams.get(&slot)
                            != Some(&(raw.len() as u64, change_plan::sha(&raw)))
                        {
                            bail!("Base item snapshot mismatch");
                        }
                        raw
                    }
                };
                let next = typed_property::patch(&raw, p)?;
                changed_items.insert(p.index, next);
            }
            ImportOperation::TableProperty(p) => {
                expected_data =
                    table_plan::patch(&expected_data, p.property, p.old_value, p.new_value)?;
            }
            ImportOperation::Script(p) => {
                if script_plan.is_some() {
                    bail!("At most one script operation per editor import");
                }
                script_plan = Some(p.clone());
            }
        }
    }

    {
        let mut compound = cfb::open_rw(stage_vpx)?;
        for (index, raw) in &changed_items {
            let slot = crate::item_create::item_path(*index);
            compound.create_stream(&slot)?.write_all(raw)?;
            expected_streams.insert(slot, (raw.len() as u64, change_plan::sha(raw)));
        }
        if script_plan.is_none() {
            compound
                .create_stream("/GameStg/GameData")?
                .write_all(&expected_data)?;
        }
        compound.flush()?;
    }

    if let Some(sp) = &script_plan {
        // Apply table properties first if any, then apply script replacement via apply_plan.
        if expected_data != apply_plan::snapshot(stage_vpx)?.0 {
            let mut compound = cfb::open_rw(stage_vpx)?;
            compound
                .create_stream("/GameStg/GameData")?
                .write_all(&expected_data)?;
            compound.flush()?;
        }
        let current_fp = change_plan::fingerprint(stage_vpx)?;
        let current_script = vpx::open(stage_vpx)?.read_gamedata()?.code.string;
        let rebased = match sp.operation.as_str() {
            "exact_full_script_replace" => change_plan::plan_full(
                stage_vpx,
                BASE_VPX_NAME,
                &change_plan::FullEdit {
                    expected_source_sha256: current_fp.sha256,
                    expected_script_sha256: change_plan::sha(current_script.as_bytes()),
                    new_text: sp.new_text.clone(),
                },
            )?,
            _ => change_plan::plan(
                stage_vpx,
                BASE_VPX_NAME,
                &change_plan::Edit {
                    expected_source_sha256: current_fp.sha256,
                    old_text: sp.old_text.clone(),
                    new_text: sp.new_text.clone(),
                },
            )?,
        };
        apply_plan::apply_stage(stage_vpx, &rebased)?;
    } else {
        let mac = vpx::open(stage_vpx)?.compute_mac()?;
        {
            let mut compound = cfb::open_rw(stage_vpx)?;
            compound.create_stream("/GameStg/MAC")?.write_all(&mac)?;
            compound.flush()?;
        }
    }

    apply_plan::require_mac(stage_vpx)?;
    validate_staged_candidate(base_vpx, stage_vpx, operations)?;
    let audit = structured_audit::audit(
        stage_vpx,
        &AuditQuery {
            limit: Some(1),
            ..Default::default()
        },
    )?;
    if audit.script_parse_status == ScriptParseStatus::ParserErrorReported {
        bail!("Staged candidate has an upstream script parser error; refusing publication");
    }
    Ok(())
}

fn persist_txn_json<T: Serialize>(dir: &Path, name: &str, value: &T) -> Result<()> {
    let data = serde_json::to_vec_pretty(value)?;
    if data.len() as u64 > MAX_TXN_JSON {
        bail!("Transaction record exceeds limit");
    }
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    temp.write_all(&data)?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(dir.join(name))
        .map_err(|e| e.error)?;
    Ok(())
}

fn read_txn_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let bytes = project::read_regular(path, MAX_TXN_JSON)?;
    Ok(serde_json::from_slice(&bytes)?)
}

fn optional_txn_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(Some(read_txn_json(path)?)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn txn_state_root(state_root: &Path, create: bool) -> Result<PathBuf> {
    let dir = state_root.join(TXN_STATE_DIR);
    if create {
        match fs::create_dir(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }
    let meta = fs::symlink_metadata(&dir).context("Transaction state directory missing")?;
    if !meta.is_dir() || project::is_reparse(&meta) || dunce::canonicalize(&dir)? != dir {
        bail!("Transaction state directory must be a regular canonical directory");
    }
    Ok(dir)
}

fn valid_txn_id(id: &str) -> bool {
    id.starts_with("imp-")
        && (10..=80).contains(&id.len())
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn validate_output_vpx_path(
    path: &Path,
    project_layout: &ProjectLayout,
    wc_dir: &Path,
) -> Result<()> {
    project::require_absent(path, "Candidate VPX output")?;
    let parent = path
        .parent()
        .context("Output VPX must have a parent directory")?;
    let canonical_parent = dunce::canonicalize(parent).with_context(|| {
        format!(
            "Output parent directory does not exist: {}",
            parent.display()
        )
    })?;
    let parent_meta = fs::symlink_metadata(&canonical_parent)?;
    if !parent_meta.is_dir() || project::is_reparse(&parent_meta) {
        bail!("Output parent must be a regular directory without links");
    }
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .context("Output VPX must have a valid Unicode filename")?;
    apply_plan::validate_output_name(file_name)?;
    let resolved = canonical_parent.join(file_name);
    let project_root = dunce::canonicalize(&project_layout.root)?;
    let wc_root = dunce::canonicalize(wc_dir)?;
    if resolved.starts_with(&project_root) || resolved.starts_with(&wc_root) {
        bail!("Candidate VPX destination must remain outside the project and working copy");
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub fn apply_import(
    projects: &ProjectWorkspace,
    project_path: &str,
    working_copy_dir: &Path,
    changeset: &ImportChangeSet,
    expected_import_id: &str,
    confirm_apply: bool,
    ttl_seconds: u64,
    state_root: &Path,
    output_vpx: &Path,
    candidate_source_dir: Option<&Path>,
    profile_override: Option<&Profile>,
    roots: &ScriptRoots,
    before_publish: impl FnOnce(&Fingerprint) -> Result<()>,
) -> Result<(ApplyImportReport, Option<tempfile::TempDir>)> {
    if env::var("VPX_ENABLE_WRITES").ok().as_deref() != Some("1") {
        bail!("Editor import application requires explicit VPX_ENABLE_WRITES=1");
    }
    apply_import_verified(
        projects,
        project_path,
        working_copy_dir,
        changeset,
        expected_import_id,
        confirm_apply,
        ttl_seconds,
        state_root,
        output_vpx,
        candidate_source_dir,
        profile_override,
        roots,
        before_publish,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_import_verified(
    projects: &ProjectWorkspace,
    project_path: &str,
    working_copy_dir: &Path,
    changeset: &ImportChangeSet,
    expected_import_id: &str,
    confirm_apply: bool,
    ttl_seconds: u64,
    state_root: &Path,
    output_vpx: &Path,
    candidate_source_dir: Option<&Path>,
    profile_override: Option<&Profile>,
    roots: &ScriptRoots,
    before_publish: impl FnOnce(&Fingerprint) -> Result<()>,
) -> Result<(ApplyImportReport, Option<tempfile::TempDir>)> {
    let _ = candidate_source_dir;
    if !confirm_apply {
        bail!("Editor import application requires confirm_apply=true");
    }
    if !(1..=MAX_TTL).contains(&ttl_seconds) {
        bail!("Approval lifetime must be 1–3600 seconds");
    }
    validate_import_changeset_envelope(changeset)?;
    if expected_import_id != changeset.import_id {
        bail!("Expected import ID does not match the supplied import change set");
    }
    if changeset.project.path != project_path.replace('\\', "/") {
        bail!("Import change set targets a different project path");
    }

    let (wc_manifest, base_vpx, _, _) = revalidate_base(
        projects,
        project_path,
        working_copy_dir,
        Some(&changeset.project),
        Some(&changeset.base_table),
        changeset.effective_script.as_ref(),
        profile_override,
        roots,
    )?;
    if wc_manifest.working_copy_id != changeset.working_copy_id {
        bail!("Import change set working_copy_id differs from the active working copy");
    }

    let layout = projects.layout(project_path)?;
    validate_output_vpx_path(output_vpx, &layout, working_copy_dir)?;
    if let Some(source_dest) = candidate_source_dir {
        ensure_safe_new_directory(source_dest, &layout)?;
        let wc_root = dunce::canonicalize(working_copy_dir)?;
        let source_parent = dunce::canonicalize(
            source_dest
                .parent()
                .context("Candidate source destination missing parent")?,
        )?;
        let proposed = source_parent.join(
            source_dest
                .file_name()
                .context("Candidate source destination missing name")?,
        );
        if proposed.starts_with(&wc_root) || wc_root.starts_with(&proposed) {
            bail!("Candidate source destination must stay outside the working copy");
        }
    }

    let state_parent = dunce::canonicalize(state_root)?;
    let state_dir = txn_state_root(&state_parent, true)?;
    let txn_dir = tempfile::Builder::new()
        .prefix("imp-")
        .rand_bytes(16)
        .tempdir_in(&state_dir)?;
    let txn_id = txn_dir
        .path()
        .file_name()
        .and_then(|s| s.to_str())
        .context("Invalid transaction ID")?
        .to_owned();
    let approved_at = now_secs()?;
    let expires_at = approved_at + ttl_seconds;
    let approval = ApprovalRecord {
        schema_version: 1,
        transaction_id: txn_id.clone(),
        import_id: changeset.import_id.clone(),
        working_copy_id: changeset.working_copy_id.clone(),
        output_vpx: output_vpx.to_path_buf(),
        candidate_source_dir: candidate_source_dir.map(Path::to_path_buf),
        approved_at,
        expires_at,
    };
    persist_txn_json(txn_dir.path(), "approval.json", &approval)?;
    let txn_path = txn_dir.keep();

    execute_import_transaction(
        &txn_path,
        &approval,
        projects,
        project_path,
        working_copy_dir,
        &base_vpx,
        changeset,
        profile_override,
        roots,
        before_publish,
    )
    .map(|report| (report, None))
}

#[allow(clippy::too_many_arguments)]
fn execute_import_transaction(
    txn_path: &Path,
    approval: &ApprovalRecord,
    projects: &ProjectWorkspace,
    project_path: &str,
    working_copy_dir: &Path,
    base_vpx: &Path,
    changeset: &ImportChangeSet,
    profile_override: Option<&Profile>,
    roots: &ScriptRoots,
    before_publish: impl FnOnce(&Fingerprint) -> Result<()>,
) -> Result<ApplyImportReport> {
    let now = now_secs()?;
    if now < approval.approved_at || now >= approval.expires_at {
        bail!("Import approval expired before claim");
    }
    let mut claim = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(txn_path.join("claim.json"))
        .context("Import transaction already consumed or cannot be claimed")?;
    serde_json::to_writer(
        &mut claim,
        &ClaimRecord {
            action: "apply".into(),
            claimed_at: now,
        },
    )?;
    claim.sync_all()?;

    let outcome: Result<ApplyImportReport> = (|| {
        let output_parent = dunce::canonicalize(
            approval
                .output_vpx
                .parent()
                .context("Output VPX missing parent")?,
        )?;
        let stage_dir = tempfile::Builder::new()
            .prefix(".vpx-editor-import-stage-")
            .tempdir_in(&output_parent)?;
        let staged_vpx = stage_dir.path().join("candidate.vpx");

        apply_operations_to_stage(base_vpx, &staged_vpx, &changeset.operations)?;
        let output_fp = change_plan::fingerprint(&staged_vpx)?;

        // Check TTL, candidate record, external stability, and cancellation before publication.
        let check_now = now_secs()?;
        if check_now < approval.approved_at || check_now >= approval.expires_at {
            bail!("Import approval expired before publication");
        }
        persist_txn_json(
            txn_path,
            "candidate.json",
            &CandidateRecord {
                schema_version: 1,
                transaction_id: approval.transaction_id.clone(),
                import_id: changeset.import_id.clone(),
                output: output_fp.clone(),
            },
        )?;
        revalidate_base(
            projects,
            project_path,
            working_copy_dir,
            Some(&changeset.project),
            Some(&changeset.base_table),
            changeset.effective_script.as_ref(),
            profile_override,
            roots,
        )?;
        before_publish(&output_fp)?;

        // Move staged candidate into the fresh destination without overwrite.
        let mut temp_out = tempfile::NamedTempFile::new_in(&output_parent)?;
        {
            let mut src = File::open(&staged_vpx)?;
            io::copy(&mut src, temp_out.as_file_mut())?;
            temp_out.as_file_mut().flush()?;
            temp_out.as_file().sync_all()?;
        }
        temp_out
            .persist_noclobber(&approval.output_vpx)
            .map_err(|e| e.error)
            .context("Cannot publish candidate VPX without overwrite")?;

        Ok(ApplyImportReport {
            schema_version: 1,
            transaction_id: approval.transaction_id.clone(),
            import_id: changeset.import_id.clone(),
            status: "published".into(),
            output_vpx: approval.output_vpx.to_string_lossy().into_owned(),
            output_fingerprint: output_fp,
            candidate_source_directory: None,
            candidate_source_summary: None,
            operations_applied: changeset.operations.len(),
            excluded_changes_preserved: changeset.excluded_changes.len(),
            mac_verified: true,
            runtime_tested: false,
        })
    })();

    match outcome {
        Ok(report) => {
            persist_txn_json(
                txn_path,
                "outcome.json",
                &OutcomeRecord {
                    status: "published".into(),
                    finished_at: now_secs()?,
                    detail: None,
                    report: Some(report.clone()),
                },
            )?;
            Ok(report)
        }
        Err(err) => {
            let msg = format!("{err:#}");
            let status = if msg.to_ascii_lowercase().contains("cancel") {
                "cancelled"
            } else {
                "failed"
            };
            let _ = persist_txn_json(
                txn_path,
                "outcome.json",
                &OutcomeRecord {
                    status: status.into(),
                    finished_at: now_secs()?,
                    detail: Some(msg),
                    report: None,
                },
            );
            Err(err)
        }
    }
}

pub async fn apply_import_with_optional_extract(
    projects: &ProjectWorkspace,
    project_path: &str,
    working_copy_dir: &Path,
    changeset: &ImportChangeSet,
    expected_import_id: &str,
    confirm_apply: bool,
    ttl_seconds: u64,
    state_root: &Path,
    output_vpx: &Path,
    candidate_source_dir: Option<&Path>,
    backend: Option<&Backend>,
    profile_override: Option<&Profile>,
    roots: &ScriptRoots,
    before_publish: impl FnOnce(&Fingerprint) -> Result<()> + Send + 'static,
) -> Result<ApplyImportReport> {
    if candidate_source_dir.is_some() && backend.is_none() {
        bail!("--vpxtool is required when extracting --candidate-source");
    }
    let projects_owned = projects.clone();
    let project_owned = project_path.to_owned();
    let wc_owned = working_copy_dir.to_owned();
    let cs_owned = changeset.clone();
    let expected_owned = expected_import_id.to_owned();
    let state_owned = state_root.to_owned();
    let out_owned = output_vpx.to_owned();
    let cand_src_owned = candidate_source_dir.map(Path::to_path_buf);
    let prof_owned = profile_override.cloned();
    let roots_map = script_roots_snapshot(roots);

    let (mut report, _) = tokio::task::spawn_blocking(move || {
        let roots = ScriptRoots::from_map(roots_map)?;
        apply_import(
            &projects_owned,
            &project_owned,
            &wc_owned,
            &cs_owned,
            &expected_owned,
            confirm_apply,
            ttl_seconds,
            &state_owned,
            &out_owned,
            cand_src_owned.as_deref(),
            prof_owned.as_ref(),
            &roots,
            before_publish,
        )
    })
    .await??;

    if let (Some(dest_dir), Some(backend)) = (candidate_source_dir, backend) {
        let layout = projects.layout(project_path)?;
        ensure_safe_new_directory(dest_dir, &layout)?;
        let stage = tempfile::Builder::new()
            .prefix(".vpx-editor-extract-")
            .tempdir_in(
                dest_dir
                    .parent()
                    .context("Missing candidate source parent")?,
            )?;
        let extracted_table = stage.path().join("table");
        let extracted = backend
            .run(
                BackendOp::Extract,
                &[extracted_table.clone(), output_vpx.to_path_buf()],
            )
            .await?;
        table_review::require_command_success(&extracted, "extract")?;
        let manifest_path = layout.root.join(project::MANIFEST_FILE);
        let dest_owned = dest_dir.to_owned();
        let output_vpx_owned = output_vpx.to_path_buf();
        let summary = tokio::task::spawn_blocking(move || -> Result<DirectorySummary> {
            let _keep = stage;
            project::verify_script_bytes(&output_vpx_owned, &extracted_table)?;
            let summary = project::validated_source(&extracted_table)?;
            fs::create_dir(&dest_owned)?;
            let res: Result<()> = (|| {
                let manifest_bytes = project::read_regular(&manifest_path, 1024 * 1024)?;
                let mut mf = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(dest_owned.join(project::MANIFEST_FILE))?;
                mf.write_all(&manifest_bytes)?;
                mf.sync_all()?;
                let src_root = dest_owned.join("src");
                fs::create_dir(&src_root)?;
                let table_dest = src_root.join("table");
                copy_tree_noclobber(&extracted_table, &table_dest)?;
                if project::validated_source(&table_dest)? != summary {
                    bail!("Published candidate source tree differs from validated extraction");
                }
                Ok(())
            })();
            if let Err(err) = res {
                let _ = fs::remove_dir_all(&dest_owned);
                return Err(err);
            }
            Ok(summary)
        })
        .await??;
        report.candidate_source_directory = Some(dest_dir.to_string_lossy().into_owned());
        report.candidate_source_summary = Some(summary);
    }

    Ok(report)
}

fn copy_tree_noclobber(source: &Path, destination: &Path) -> Result<()> {
    fs::create_dir(destination)?;
    for entry in walkdir::WalkDir::new(source)
        .follow_links(false)
        .sort_by_file_name()
    {
        let entry = entry?;
        if entry.path() == source {
            continue;
        }
        let meta = fs::symlink_metadata(entry.path())?;
        if project::is_reparse(&meta) {
            bail!("Refusing symlink/reparse point during extraction copy");
        }
        let rel = entry.path().strip_prefix(source)?;
        let target = destination.join(rel);
        if entry.file_type().is_dir() {
            fs::create_dir(&target)?;
        } else if entry.file_type().is_file() {
            copy_file_noclobber(entry.path(), &target)?;
        } else {
            bail!("Unsupported filesystem entry during extraction copy");
        }
    }
    Ok(())
}

pub fn transaction_status(state_root: &Path, txn_id: &str) -> Result<TransactionStatusReport> {
    if !valid_txn_id(txn_id) {
        bail!("Invalid editor-import transaction ID");
    }
    let state_dir = txn_state_root(&dunce::canonicalize(state_root)?, false)?;
    let dir = state_dir.join(txn_id);
    let meta = fs::symlink_metadata(&dir)?;
    if !meta.is_dir() || project::is_reparse(&meta) || dunce::canonicalize(&dir)? != dir {
        bail!("Invalid transaction directory");
    }
    let approval: ApprovalRecord = read_txn_json(&dir.join("approval.json"))?;
    if approval.schema_version != 1 || approval.transaction_id != txn_id {
        bail!("Approval record mismatch");
    }
    let claim: Option<ClaimRecord> = optional_txn_json(&dir.join("claim.json"))?;
    let candidate: Option<CandidateRecord> = optional_txn_json(&dir.join("candidate.json"))?;
    let outcome: Option<OutcomeRecord> = optional_txn_json(&dir.join("outcome.json"))?;

    let status = if let Some(out) = &outcome {
        out.status.clone()
    } else if let Some(cl) = &claim {
        if cl.action == "discard" {
            "discarded".into()
        } else {
            "claimed_outcome_unknown".into()
        }
    } else if now_secs()? < approval.expires_at {
        "approved".into()
    } else {
        "expired".into()
    };

    let output_exists = fs::symlink_metadata(&approval.output_vpx).is_ok();
    let (output_matches_candidate, mac_verified) =
        if output_exists && let Ok(fp) = change_plan::fingerprint(&approval.output_vpx) {
            (
                candidate.as_ref().map(|c| c.output == fp),
                Some(apply_plan::require_mac(&approval.output_vpx).is_ok()),
            )
        } else {
            (None, None)
        };

    Ok(TransactionStatusReport {
        schema_version: 1,
        transaction_id: txn_id.into(),
        import_id: approval.import_id,
        status,
        approved_at: approval.approved_at,
        expires_at: approval.expires_at,
        output_exists,
        output_matches_candidate,
        mac_verified,
        detail: outcome.and_then(|o| o.detail),
        advisory: "Single-use transaction state; never replay a consumed or cancelled transaction."
            .into(),
    })
}

pub fn discard_transaction(state_root: &Path, txn_id: &str) -> Result<TransactionStatusReport> {
    if env::var("VPX_ENABLE_WRITES").ok().as_deref() != Some("1") {
        bail!("Discarding an import transaction requires VPX_ENABLE_WRITES=1");
    }
    if !valid_txn_id(txn_id) {
        bail!("Invalid editor-import transaction ID");
    }
    let state_dir = txn_state_root(&dunce::canonicalize(state_root)?, false)?;
    let dir = state_dir.join(txn_id);
    let approval: ApprovalRecord = read_txn_json(&dir.join("approval.json"))?;
    let mut claim = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dir.join("claim.json"))
        .context("Transaction already consumed")?;
    serde_json::to_writer(
        &mut claim,
        &ClaimRecord {
            action: "discard".into(),
            claimed_at: now_secs()?,
        },
    )?;
    claim.sync_all()?;
    persist_txn_json(
        &dir,
        "outcome.json",
        &OutcomeRecord {
            status: "discarded".into(),
            finished_at: now_secs()?,
            detail: None,
            report: None,
        },
    )?;
    transaction_status(state_root, &approval.transaction_id)
}

/// Independently rebuild from base.vpx + ImportChangeSet, compare against the
/// published candidate VPX, verify intended changes are present, excluded changes
/// remain unchanged, and zero extra semantic edits exist.
pub fn verify_import(
    projects: &ProjectWorkspace,
    project_path: &str,
    working_copy_dir: &Path,
    changeset: &ImportChangeSet,
    candidate_vpx: &Path,
    profile_override: Option<&Profile>,
    roots: &ScriptRoots,
) -> Result<VerifyImportReport> {
    validate_import_changeset_envelope(changeset)?;
    let (_, base_vpx, _, _) = revalidate_base(
        projects,
        project_path,
        working_copy_dir,
        Some(&changeset.project),
        Some(&changeset.base_table),
        changeset.effective_script.as_ref(),
        profile_override,
        roots,
    )?;

    let cand_meta = fs::symlink_metadata(candidate_vpx)
        .with_context(|| format!("Candidate VPX not found: {}", candidate_vpx.display()))?;
    if !cand_meta.is_file() || project::is_reparse(&cand_meta) {
        bail!("Candidate VPX must be a regular file");
    }
    apply_plan::require_mac(candidate_vpx)?;
    let candidate_fp = change_plan::fingerprint(candidate_vpx)?;

    let rebuild_dir = tempfile::Builder::new()
        .prefix(".vpx-editor-import-verify-")
        .tempdir()?;
    let rebuilt_vpx = rebuild_dir.path().join("rebuilt.vpx");
    apply_operations_to_stage(&base_vpx, &rebuilt_vpx, &changeset.operations)?;
    let rebuilt_fp = change_plan::fingerprint(&rebuilt_vpx)?;

    let logical_state_matches_rebuild =
        sequence_plan::state(candidate_vpx)? == sequence_plan::state(&rebuilt_vpx)?;
    let exact_binary_matches_rebuild = candidate_fp == rebuilt_fp;
    if !logical_state_matches_rebuild {
        bail!("Published candidate logical stream state differs from independent rebuild");
    }
    validate_staged_candidate(&base_vpx, candidate_vpx, &changeset.operations)?;

    // Verify excluded changes remained unchanged vs base.vpx and zero unexpected changes exist.
    let mut unexpected_changes = Vec::new();
    let cand_semantic = collect_all_streams(&base_vpx, candidate_vpx)?;
    let approved_settings: BTreeSet<&str> = changeset
        .operations
        .iter()
        .filter_map(|op| match op {
            ImportOperation::TableProperty(p) => Some(match p.property {
                table_plan::Property::GravityInternal => "gravity",
                table_plan::Property::Friction => "friction",
                table_plan::Property::Elasticity => "elasticity",
                table_plan::Property::ElasticFalloff => "elastic_falloff",
                table_plan::Property::SlopeMinDeg => "angle_tilt_min",
                table_plan::Property::SlopeMaxDeg => "angle_tilt_max",
                table_plan::Property::GlobalDifficulty => "global_difficulty",
            }),
            _ => None,
        })
        .collect();
    for sc in &cand_semantic.setting_changes {
        if !approved_settings.contains(sc.field.as_str()) {
            unexpected_changes.push(format!("setting:{}", sc.field));
        }
    }
    let script_approved = changeset
        .operations
        .iter()
        .any(|op| matches!(op, ImportOperation::Script(_)));
    if cand_semantic.script.changed && !script_approved {
        unexpected_changes.push("script:embedded".into());
    }

    let object_rows = collect_all_named(&base_vpx, candidate_vpx, &[named_diff::Kind::Object])?;
    let mut approved_obj_fields = BTreeMap::<String, BTreeSet<String>>::new();
    for ch in &changeset.selected_changes {
        if let Some(field) = &ch.field
            && matches!(ch.category.as_str(), "object_property" | "typed_property")
        {
            approved_obj_fields
                .entry(ch.target.to_ascii_lowercase())
                .or_default()
                .insert(field.clone());
        }
    }
    for row in &object_rows {
        let name = row
            .before
            .as_ref()
            .map(|s| s.name.as_str())
            .or_else(|| row.after.as_ref().map(|s| s.name.as_str()))
            .unwrap_or(row.match_name.as_str());
        let Some(allowed_fields) = approved_obj_fields.get(&row.match_name) else {
            unexpected_changes.push(format!("object:{name} ({})", row.status));
            continue;
        };
        let fdiff = collect_all_fields(&base_vpx, candidate_vpx, name)?;
        for fc in &fdiff.changes {
            if !allowed_fields.contains(&fc.field) {
                unexpected_changes.push(format!("object:{name}:{}", fc.field));
            }
        }
    }

    if !unexpected_changes.is_empty() {
        bail!(
            "Candidate contains unexpected edits outside approved intent: {}",
            unexpected_changes.join(", ")
        );
    }

    Ok(VerifyImportReport {
        schema_version: 1,
        import_id: changeset.import_id.clone(),
        status: "verified".into(),
        candidate_fingerprint: candidate_fp,
        rebuilt_fingerprint: rebuilt_fp,
        logical_state_matches_rebuild,
        exact_binary_matches_rebuild,
        mac_verified: true,
        intended_changes_verified: changeset.operations.len(),
        excluded_changes_unchanged: changeset.excluded_changes.len(),
        unexpected_changes,
        source_rebuild_verified: None,
        source_rebuild_unexpected_changes: Vec::new(),
        runtime_tested: false,
    })
}

pub async fn verify_import_with_optional_source(
    projects: &ProjectWorkspace,
    project_path: &str,
    working_copy_dir: &Path,
    changeset: &ImportChangeSet,
    candidate_vpx: &Path,
    candidate_source_dir: Option<&Path>,
    backend: Option<&Backend>,
    toolchain: Option<&ToolIdentity>,
    profile_override: Option<&Profile>,
    roots: &ScriptRoots,
) -> Result<VerifyImportReport> {
    if candidate_source_dir.is_some() && (backend.is_none() || toolchain.is_none()) {
        bail!("--vpxtool is required when verifying --candidate-source");
    }
    let projects_owned = projects.clone();
    let project_owned = project_path.to_owned();
    let wc_owned = working_copy_dir.to_owned();
    let cs_owned = changeset.clone();
    let cand_owned = candidate_vpx.to_path_buf();
    let prof_owned = profile_override.cloned();
    let roots_map = script_roots_snapshot(roots);
    let mut report = tokio::task::spawn_blocking(move || {
        let roots = ScriptRoots::from_map(roots_map)?;
        verify_import(
            &projects_owned,
            &project_owned,
            &wc_owned,
            &cs_owned,
            &cand_owned,
            prof_owned.as_ref(),
            &roots,
        )
    })
    .await??;

    if let (Some(src_project_dir), Some(backend), Some(toolchain)) =
        (candidate_source_dir, backend, toolchain)
    {
        let (cand_ws, cand_name) = ProjectWorkspace::from_project_root(src_project_dir)?;
        let (cand_layout, cand_manifest, _) = cand_ws.snapshot(&cand_name)?;
        if cand_manifest.toolchain.vpx_target != changeset.project.target
            || cand_manifest.toolchain.vpxtool != toolchain.vpxtool_version
        {
            bail!("Candidate source manifest target or VPXTool version mismatch");
        }
        let stage = tempfile::Builder::new()
            .prefix(".vpx-editor-verify-src-")
            .tempdir()?;
        let staged_source = stage.path().join("source");
        let built_from_source = stage.path().join("built-from-source.vpx");
        let src_dir = cand_layout.source_directory.clone();
        let staged_for_copy = staged_source.clone();
        tokio::task::spawn_blocking(move || project::stage_source(&src_dir, &staged_for_copy))
            .await??;

        let assembled = backend
            .run(
                BackendOp::Assemble,
                &[staged_source.clone(), built_from_source.clone()],
            )
            .await?;
        table_review::require_command_success(&assembled, "assemble")?;
        let verification = backend
            .run(BackendOp::Verify, std::slice::from_ref(&built_from_source))
            .await?;
        table_review::require_command_success(&verification, "verify")?;
        let built_fp = change_plan::fingerprint(&built_from_source)?;
        let built_clone = built_from_source.clone();
        tokio::task::spawn_blocking(move || {
            StructuralVerification::verify(&built_clone, &verification.stdout, &built_fp)
        })
        .await??;

        let base_vpx = working_copy_dir.join(BASE_VPX_NAME);
        let cs_clone = changeset.clone();
        let extra = tokio::task::spawn_blocking(move || -> Result<Vec<String>> {
            let _keep = stage;
            // Verify every approved operation matches in the source-rebuilt VPX,
            // and allow only verified empty-CustomInfoTags normalization on native streams.
            validate_staged_candidate(&base_vpx, &built_from_source, &cs_clone.operations)?;
            let mut unexpected = Vec::new();
            let preservation = project_preservation::compare(
                &base_vpx,
                &built_from_source,
                project::VPXTOOL_PINNED_VERSION,
            )?;
            let semantic = collect_all_streams(&base_vpx, &built_from_source)?;
            for finding in &preservation.evidence.stream_findings {
                let Some(sc) = semantic.changes.get(finding.stream_index) else {
                    continue;
                };
                if finding
                    .categories
                    .contains(&project_preservation::Category::VerifiedNormalization)
                {
                    continue;
                }
                if sc.path == "/GameStg/GameData"
                    && preservation
                        .evidence
                        .game_data
                        .as_ref()
                        .is_none_or(|g| !g.unknown_remainder)
                {
                    continue;
                }
                if sc.path.starts_with("/GameStg/GameItem") {
                    continue;
                }
                if finding.unknown_remainder
                    || finding
                        .categories
                        .contains(&project_preservation::Category::Loss)
                {
                    unexpected.push(format!("stream:{}", sc.path));
                }
            }
            if !unexpected.is_empty() {
                bail!(
                    "Source-rebuilt candidate contains unexpected native differences: {}",
                    unexpected.join(", ")
                );
            }
            Ok(unexpected)
        })
        .await??;
        report.source_rebuild_verified = Some(true);
        report.source_rebuild_unexpected_changes = extra;
    }

    Ok(report)
}

/// Generate a reversible rollback ImportChangeSet from an applied candidate VPX
/// back to base.vpx's exact values.
pub fn reverse_import(
    projects: &ProjectWorkspace,
    project_path: &str,
    working_copy_dir: &Path,
    changeset: &ImportChangeSet,
    applied_candidate_vpx: &Path,
    profile_override: Option<&Profile>,
    roots: &ScriptRoots,
) -> Result<ImportChangeSet> {
    validate_import_changeset_envelope(changeset)?;
    let (wc_manifest, base_vpx, _, _) = revalidate_base(
        projects,
        project_path,
        working_copy_dir,
        Some(&changeset.project),
        Some(&changeset.base_table),
        changeset.effective_script.as_ref(),
        profile_override,
        roots,
    )?;

    let cand_meta = fs::symlink_metadata(applied_candidate_vpx)?;
    if !cand_meta.is_file() || project::is_reparse(&cand_meta) {
        bail!("Applied candidate must be a regular file");
    }
    apply_plan::require_mac(applied_candidate_vpx)?;
    validate_staged_candidate(&base_vpx, applied_candidate_vpx, &changeset.operations)?;
    let cand_fp = change_plan::fingerprint(applied_candidate_vpx)?;

    let cand_name = applied_candidate_vpx
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("candidate.vpx");

    let mut inverse_ops = Vec::with_capacity(changeset.operations.len());
    let mut inverse_changes = Vec::with_capacity(changeset.selected_changes.len());
    for (idx, op) in changeset.operations.iter().rev().enumerate() {
        let inv = match op {
            ImportOperation::TableProperty(p) => ImportOperation::TableProperty(table_plan::plan(
                applied_candidate_vpx,
                cand_name,
                &table_plan::Edit {
                    expected_source_sha256: cand_fp.sha256.clone(),
                    property: p.property,
                    expected_value: p.new_value,
                    new_value: p.old_value,
                },
            )?),
            ImportOperation::ObjectProperty(p) => {
                ImportOperation::ObjectProperty(property_plan::plan(
                    applied_candidate_vpx,
                    cand_name,
                    &property_plan::Edit {
                        expected_source_sha256: cand_fp.sha256.clone(),
                        index: p.index,
                        expected_name: p.item_name.clone(),
                        property: p.property,
                        expected_value: p.new_value,
                        new_value: p.old_value,
                    },
                )?)
            }
            ImportOperation::TypedProperty(p) => {
                ImportOperation::TypedProperty(typed_property::plan(
                    applied_candidate_vpx,
                    cand_name,
                    &typed_property::Edit {
                        expected_source_sha256: cand_fp.sha256.clone(),
                        index: p.index,
                        expected_name: p.item_name.clone(),
                        field: p.field,
                        expected_value: p.new_value,
                        new_value: p.old_value,
                    },
                )?)
            }
            ImportOperation::Script(p) => {
                let current_script = vpx::open(applied_candidate_vpx)?
                    .read_gamedata()?
                    .code
                    .string;
                let inv_script = if p.operation == "exact_full_script_replace" {
                    change_plan::plan_full(
                        applied_candidate_vpx,
                        cand_name,
                        &change_plan::FullEdit {
                            expected_source_sha256: cand_fp.sha256.clone(),
                            expected_script_sha256: p.proposed_script_sha256.clone(),
                            new_text: p.old_text.clone(),
                        },
                    )?
                } else {
                    if current_script.len() <= 8192 {
                        let start = p.match_byte_offset;
                        let end = start + p.new_text.len();
                        let mut orig = String::new();
                        orig.push_str(&current_script[..start]);
                        orig.push_str(&p.old_text);
                        orig.push_str(&current_script[end..]);
                        change_plan::plan_full(
                            applied_candidate_vpx,
                            cand_name,
                            &change_plan::FullEdit {
                                expected_source_sha256: cand_fp.sha256.clone(),
                                expected_script_sha256: p.proposed_script_sha256.clone(),
                                new_text: orig,
                            },
                        )?
                    } else {
                        change_plan::plan(
                            applied_candidate_vpx,
                            cand_name,
                            &change_plan::Edit {
                                expected_source_sha256: cand_fp.sha256.clone(),
                                old_text: p.new_text.clone(),
                                new_text: p.old_text.clone(),
                            },
                        )?
                    }
                };
                ImportOperation::Script(inv_script)
            }
        };
        inverse_changes.push(CandidateChange {
            selection_id: format!("rollback:{idx}:{}", inv.id()),
            category: inv.kind_name().into(),
            target: "rollback".into(),
            field: None,
            before: Value::Null,
            after: Value::Null,
            scope_classification: "rollback".into(),
            supported: true,
            unsupported_reason: None,
            operation: Some(inv.clone()),
        });
        inverse_ops.push(inv);
    }

    let portable_changeset = if (2..=8).contains(&inverse_ops.len()) {
        let batch_ops: Vec<batch_plan::Operation> = inverse_ops
            .iter()
            .map(ImportOperation::to_batch_operation)
            .collect();
        batch_plan::plan(applied_candidate_vpx, cand_name, &batch_ops)
            .ok()
            .and_then(|batch| {
                changeset::create(
                    applied_candidate_vpx,
                    cand_name,
                    format!("Rollback: {}", changeset.description),
                    batch,
                )
                .ok()
            })
    } else {
        None
    };

    let mut rollback = ImportChangeSet {
        schema_version: 1,
        import_id: String::new(),
        description: format!("Rollback: {}", changeset.description),
        project: changeset.project.clone(),
        working_copy_id: wc_manifest.working_copy_id,
        base_table: cand_fp,
        edited_table: changeset.base_table.clone(),
        effective_script: changeset.effective_script.clone(),
        scope: changeset.scope.clone(),
        selected_changes: inverse_changes,
        excluded_changes: Vec::new(),
        verified_normalizations: Vec::new(),
        metadata_changes: Vec::new(),
        unresolved_native_differences: Vec::new(),
        sidecar_findings: Vec::new(),
        dependency_evidence: DependencyEvidenceSummary {
            base_total_edges: 0,
            truncated: false,
            target_names: Vec::new(),
            matching_edges: Vec::new(),
        },
        operations: inverse_ops,
        portable_changeset,
        apply_enabled: false,
    };
    rollback.import_id = import_id(&rollback)?;
    Ok(rollback)
}

// ---------------------------------------------------------------------------
// Headless CLI entry point (`--editor-import <subcommand> ...`)
// ---------------------------------------------------------------------------

enum CliError {
    Invalid(String),
    StaleOrBlocked(String),
    Execution(anyhow::Error),
}

pub async fn cli(args: Vec<OsString>) -> u8 {
    match run_cli(args).await {
        Ok(code) => code,
        Err(CliError::Invalid(msg)) => {
            eprintln!("VPX_EDITOR_IMPORT_INVALID_INPUT: {msg}");
            2
        }
        Err(CliError::StaleOrBlocked(msg)) => {
            eprintln!("VPX_EDITOR_IMPORT_STALE_OR_BLOCKED: {msg}");
            3
        }
        Err(CliError::Execution(err)) => {
            eprintln!("VPX_EDITOR_IMPORT_EXECUTION_ERROR: {err:#}");
            4
        }
    }
}

fn parse_cli_args(
    args: Vec<OsString>,
) -> std::result::Result<(String, BTreeMap<String, Vec<String>>, BTreeSet<String>), CliError> {
    let mut iter = args.into_iter();
    let subcommand = iter
        .next()
        .and_then(|v| v.into_string().ok())
        .ok_or_else(|| CliError::Invalid("missing --editor-import subcommand".into()))?;

    let multi = ["scope", "select", "exclude"];
    let flags = ["confirm-apply", "acknowledge-unresolved-native"];
    let mut values = BTreeMap::<String, Vec<String>>::new();
    let mut set_flags = BTreeSet::<String>::new();

    while let Some(raw_key) = iter.next() {
        let key_str = raw_key
            .into_string()
            .map_err(|_| CliError::Invalid("options must be Unicode".into()))?;
        let Some(key) = key_str.strip_prefix("--") else {
            return Err(CliError::Invalid(format!("unexpected argument {key_str}")));
        };
        if key.is_empty() {
            return Err(CliError::Invalid("empty option".into()));
        }
        if flags.contains(&key) {
            if !set_flags.insert(key.into()) {
                return Err(CliError::Invalid(format!("duplicate flag --{key}")));
            }
            continue;
        }
        let val = iter
            .next()
            .and_then(|v| v.into_string().ok())
            .ok_or_else(|| CliError::Invalid(format!("--{key} requires a value")))?;
        if !multi.contains(&key) && values.contains_key(key) {
            return Err(CliError::Invalid(format!("duplicate option --{key}")));
        }
        values.entry(key.into()).or_default().push(val);
    }

    let allowed: &[&str] = match subcommand.as_str() {
        "create-working-copy" => &[
            "project",
            "vpxtool",
            "target",
            "working-copy",
            "profile-id",
            "player-build",
            "platform",
            "app-root",
            "prefs-root",
            "json",
        ],
        "plan-import" => &[
            "project",
            "working-copy",
            "edited",
            "scope",
            "profile-id",
            "player-build",
            "platform",
            "app-root",
            "prefs-root",
            "json",
        ],
        "export-changeset" => &[
            "project",
            "working-copy",
            "edited",
            "scope",
            "select",
            "exclude",
            "description",
            "profile-id",
            "player-build",
            "platform",
            "app-root",
            "prefs-root",
            "out",
            "json",
        ],
        "apply" => &[
            "project",
            "working-copy",
            "changeset",
            "expected-import-id",
            "ttl-seconds",
            "state-dir",
            "output-vpx",
            "candidate-source",
            "vpxtool",
            "profile-id",
            "player-build",
            "platform",
            "app-root",
            "prefs-root",
            "json",
        ],
        "verify" => &[
            "project",
            "working-copy",
            "changeset",
            "candidate-vpx",
            "candidate-source",
            "vpxtool",
            "profile-id",
            "player-build",
            "platform",
            "app-root",
            "prefs-root",
            "json",
        ],
        "status" | "discard" => &["state-dir", "transaction-id", "json"],
        _ => {
            return Err(CliError::Invalid(
                "expected subcommand: create-working-copy, plan-import, export-changeset, apply, verify, status, discard".into(),
            ));
        }
    };

    for key in values.keys().chain(set_flags.iter()) {
        if !allowed.contains(&key.as_str()) && !flags.contains(&key.as_str()) {
            return Err(CliError::Invalid(format!("unknown option --{key}")));
        }
        if flags.contains(&key.as_str())
            && !matches!(
                (subcommand.as_str(), key.as_str()),
                ("export-changeset", "acknowledge-unresolved-native") | ("apply", "confirm-apply")
            )
        {
            return Err(CliError::Invalid(format!(
                "flag --{key} is not valid for {subcommand}"
            )));
        }
    }

    Ok((subcommand, values, set_flags))
}

fn cli_req<'a>(
    values: &'a BTreeMap<String, Vec<String>>,
    key: &str,
) -> std::result::Result<&'a str, CliError> {
    values
        .get(key)
        .and_then(|v| v.first())
        .map(String::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| CliError::Invalid(format!("--{key} is required")))
}

fn cli_opt<'a>(values: &'a BTreeMap<String, Vec<String>>, key: &str) -> Option<&'a str> {
    values
        .get(key)
        .and_then(|v| v.first())
        .map(String::as_str)
        .filter(|s| !s.is_empty())
}

fn parse_cli_profile_and_roots(
    values: &BTreeMap<String, Vec<String>>,
) -> std::result::Result<(Option<Profile>, ScriptRoots), CliError> {
    let mut roots_map = BTreeMap::new();
    let app_alias = if let Some(dir) = cli_opt(values, "app-root") {
        let abs = dunce::canonicalize(dir)
            .map_err(|e| CliError::Invalid(format!("invalid --app-root: {e}")))?;
        roots_map.insert("app".into(), abs);
        Some("app".into())
    } else {
        None
    };
    let prefs_alias = if let Some(dir) = cli_opt(values, "prefs-root") {
        let abs = dunce::canonicalize(dir)
            .map_err(|e| CliError::Invalid(format!("invalid --prefs-root: {e}")))?;
        roots_map.insert("prefs".into(), abs);
        Some("prefs".into())
    } else {
        None
    };
    let roots = if roots_map.is_empty() {
        ScriptRoots::from_env().map_err(|e| CliError::Invalid(e.to_string()))?
    } else {
        ScriptRoots::from_map(roots_map).map_err(|e| CliError::Invalid(e.to_string()))?
    };

    let has_any = ["profile-id", "player-build", "platform"]
        .iter()
        .any(|k| values.contains_key(*k));
    if !has_any {
        return Ok((None, roots));
    }
    let id = cli_req(values, "profile-id")?;
    let build: u32 = cli_req(values, "player-build")?
        .parse()
        .map_err(|_| CliError::Invalid("--player-build must be a positive integer".into()))?;
    if build == 0 {
        return Err(CliError::Invalid(
            "--player-build must be a positive integer".into(),
        ));
    }
    let platform = match cli_req(values, "platform")? {
        "windows" => Platform::Windows,
        "linux" => Platform::Linux,
        "macos" => Platform::Macos,
        _ => {
            return Err(CliError::Invalid(
                "--platform must be windows, linux, or macos".into(),
            ));
        }
    };
    Ok((
        Some(Profile {
            id: id.into(),
            player_build: build,
            platform,
            application_root: app_alias,
            preferences_root: prefs_alias,
        }),
        roots,
    ))
}

pub(crate) fn parse_scope_token(raw: &str) -> Result<ImportScope> {
    if raw == "script" || raw == "script:embedded" {
        return Ok(ImportScope::Script);
    }
    if let Some(sub) = raw.strip_prefix("subsystem:") {
        let subsystem = match sub {
            "lighting" => Subsystem::Lighting,
            "physics" => Subsystem::Physics,
            "script" => Subsystem::Script,
            "rendering" => Subsystem::Rendering,
            "geometry" => Subsystem::Geometry,
            "audio" => Subsystem::Audio,
            "timers" => Subsystem::Timers,
            _ => bail!("Unknown subsystem scope '{sub}'"),
        };
        return Ok(ImportScope::Subsystem { subsystem });
    }
    if let Some(setting) = raw.strip_prefix("setting:") {
        return Ok(ImportScope::Setting {
            name: setting.into(),
        });
    }
    if let Some(img) = raw
        .strip_prefix("image:")
        .or_else(|| raw.strip_prefix("asset:image:"))
    {
        return Ok(ImportScope::Image { name: img.into() });
    }
    if let Some(snd) = raw
        .strip_prefix("sound:")
        .or_else(|| raw.strip_prefix("asset:sound:"))
    {
        return Ok(ImportScope::Sound { name: snd.into() });
    }
    if let Some(rest) = raw.strip_prefix("object:") {
        if let Some((name, field_list)) = rest.split_once(':') {
            let fields: Vec<String> = field_list
                .split(',')
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect();
            return Ok(ImportScope::Object {
                name: name.into(),
                fields: Some(fields),
            });
        }
        return Ok(ImportScope::Object {
            name: rest.into(),
            fields: None,
        });
    }
    bail!("Invalid scope specification '{raw}'")
}

fn write_json_noclobber<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    project::require_absent(path, "JSON output destination")?;
    let bytes = serde_json::to_vec_pretty(value)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .with_context(|| format!("Cannot create JSON output {}", path.display()))?;
    file.write_all(&bytes)?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    Ok(())
}

fn classify_err(err: anyhow::Error) -> CliError {
    let msg = format!("{err:#}");
    let lower = msg.to_ascii_lowercase();
    if lower.contains("stale")
        || lower.contains("shadowed")
        || lower.contains("unresolved native")
        || lower.contains("sidecar")
        || lower.contains("effective script")
    {
        CliError::StaleOrBlocked(msg)
    } else if lower.contains("unsupported")
        || lower.contains("expected")
        || lower.contains("invalid")
        || lower.contains("confirm_apply")
        || lower.contains("vpx_enable_writes")
        || lower.contains("already exists")
        || lower.contains("consumed")
    {
        CliError::Invalid(msg)
    } else {
        CliError::Execution(err)
    }
}

async fn run_cli(args: Vec<OsString>) -> std::result::Result<u8, CliError> {
    let (cmd, values, flags) = parse_cli_args(args)?;
    let (profile, roots) = parse_cli_profile_and_roots(&values)?;

    match cmd.as_str() {
        "create-working-copy" => {
            let project_root = PathBuf::from(cli_req(&values, "project")?);
            let vpxtool_path = PathBuf::from(cli_req(&values, "vpxtool")?);
            let target = cli_req(&values, "target")?;
            let wc_dir = PathBuf::from(cli_req(&values, "working-copy")?);
            let json_path = PathBuf::from(cli_req(&values, "json")?);
            project::require_absent(&json_path, "JSON output destination")
                .map_err(|e| CliError::Invalid(e.to_string()))?;
            let (projects, project_name) =
                ProjectWorkspace::from_project_root(&project_root).map_err(classify_err)?;
            let (backend, toolchain) = table_review::trusted_backend(&vpxtool_path)
                .await
                .map_err(CliError::Execution)?;
            let report = create_working_copy_with_vpxtool(
                &projects,
                &project_name,
                &wc_dir,
                &backend,
                &toolchain,
                target,
                profile,
                &roots,
                || Ok(()),
            )
            .await
            .map_err(classify_err)?;
            write_json_noclobber(&json_path, &report).map_err(CliError::Execution)?;
            Ok(0)
        }
        "plan-import" => {
            let project_root = PathBuf::from(cli_req(&values, "project")?);
            let wc_dir = PathBuf::from(cli_req(&values, "working-copy")?);
            let edited = cli_opt(&values, "edited")
                .map(PathBuf::from)
                .unwrap_or_else(|| wc_dir.join(EDITOR_COPY_NAME));
            let json_path = PathBuf::from(cli_req(&values, "json")?);
            project::require_absent(&json_path, "JSON output destination")
                .map_err(|e| CliError::Invalid(e.to_string()))?;
            let raw_scopes = values
                .get("scope")
                .ok_or_else(|| CliError::Invalid("--scope is required".into()))?;
            let scopes: Vec<ImportScope> = raw_scopes
                .iter()
                .map(|s| parse_scope_token(s))
                .collect::<Result<_>>()
                .map_err(|e| CliError::Invalid(e.to_string()))?;
            let (projects, project_name) =
                ProjectWorkspace::from_project_root(&project_root).map_err(classify_err)?;
            let report = plan_import(
                &projects,
                &project_name,
                &wc_dir,
                &edited,
                &scopes,
                profile.as_ref(),
                &roots,
            )
            .map_err(classify_err)?;
            write_json_noclobber(&json_path, &report).map_err(CliError::Execution)?;
            Ok(0)
        }
        "export-changeset" => {
            let project_root = PathBuf::from(cli_req(&values, "project")?);
            let wc_dir = PathBuf::from(cli_req(&values, "working-copy")?);
            let edited = cli_opt(&values, "edited")
                .map(PathBuf::from)
                .unwrap_or_else(|| wc_dir.join(EDITOR_COPY_NAME));
            let out_path = PathBuf::from(cli_req(&values, "out")?);
            let json_opt = cli_opt(&values, "json").map(PathBuf::from);
            project::require_absent(&out_path, "Changeset output destination")
                .map_err(|e| CliError::Invalid(e.to_string()))?;
            if let Some(jp) = &json_opt {
                if jp == &out_path {
                    return Err(CliError::Invalid(
                        "--out and --json must name distinct files".into(),
                    ));
                }
                project::require_absent(jp, "JSON output destination")
                    .map_err(|e| CliError::Invalid(e.to_string()))?;
            }
            let raw_scopes = values
                .get("scope")
                .ok_or_else(|| CliError::Invalid("--scope is required".into()))?;
            let scopes: Vec<ImportScope> = raw_scopes
                .iter()
                .map(|s| parse_scope_token(s))
                .collect::<Result<_>>()
                .map_err(|e| CliError::Invalid(e.to_string()))?;
            let selected = values.get("select").map(|v| v.as_slice());
            let excluded = values.get("exclude").cloned().unwrap_or_default();
            let ack = flags.contains("acknowledge-unresolved-native");
            let description = cli_req(&values, "description")?.to_owned();
            let (projects, project_name) =
                ProjectWorkspace::from_project_root(&project_root).map_err(classify_err)?;
            let selection = select_and_export(
                &projects,
                &project_name,
                &wc_dir,
                &edited,
                &scopes,
                selected,
                &excluded,
                ack,
                description,
                profile.as_ref(),
                &roots,
            )
            .map_err(classify_err)?;
            write_json_noclobber(&out_path, &selection.changeset).map_err(CliError::Execution)?;
            if let Some(jp) = json_opt {
                write_json_noclobber(&jp, &selection).map_err(CliError::Execution)?;
            }
            Ok(0)
        }
        "apply" => {
            let project_root = PathBuf::from(cli_req(&values, "project")?);
            let wc_dir = PathBuf::from(cli_req(&values, "working-copy")?);
            let cs_path = PathBuf::from(cli_req(&values, "changeset")?);
            let expected_id = cli_req(&values, "expected-import-id")?.to_owned();
            let output_vpx = PathBuf::from(cli_req(&values, "output-vpx")?);
            let json_path = PathBuf::from(cli_req(&values, "json")?);
            project::require_absent(&json_path, "JSON output destination")
                .map_err(|e| CliError::Invalid(e.to_string()))?;
            let ttl: u64 = cli_opt(&values, "ttl-seconds")
                .unwrap_or("600")
                .parse()
                .map_err(|_| CliError::Invalid("--ttl-seconds must be 1–3600".into()))?;
            let confirm = flags.contains("confirm-apply");
            let state_root = cli_opt(&values, "state-dir")
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    output_vpx
                        .parent()
                        .unwrap_or_else(|| Path::new("."))
                        .to_path_buf()
                });
            let cand_source = cli_opt(&values, "candidate-source").map(PathBuf::from);
            let backend = if let Some(vpxtool_raw) = cli_opt(&values, "vpxtool") {
                Some(
                    table_review::trusted_backend(Path::new(vpxtool_raw))
                        .await
                        .map_err(CliError::Execution)?
                        .0,
                )
            } else {
                None
            };
            let cs_bytes =
                project::read_regular(&cs_path, MAX_IMPORT_BYTES as u64).map_err(classify_err)?;
            let changeset: ImportChangeSet =
                serde_json::from_slice(&cs_bytes).map_err(|e| CliError::Invalid(e.to_string()))?;
            let (projects, project_name) =
                ProjectWorkspace::from_project_root(&project_root).map_err(classify_err)?;
            let report = apply_import_with_optional_extract(
                &projects,
                &project_name,
                &wc_dir,
                &changeset,
                &expected_id,
                confirm,
                ttl,
                &state_root,
                &output_vpx,
                cand_source.as_deref(),
                backend.as_ref(),
                profile.as_ref(),
                &roots,
                |_| Ok(()),
            )
            .await
            .map_err(classify_err)?;
            write_json_noclobber(&json_path, &report).map_err(CliError::Execution)?;
            Ok(0)
        }
        "verify" => {
            let project_root = PathBuf::from(cli_req(&values, "project")?);
            let wc_dir = PathBuf::from(cli_req(&values, "working-copy")?);
            let cs_path = PathBuf::from(cli_req(&values, "changeset")?);
            let candidate_vpx = PathBuf::from(cli_req(&values, "candidate-vpx")?);
            let json_path = PathBuf::from(cli_req(&values, "json")?);
            project::require_absent(&json_path, "JSON output destination")
                .map_err(|e| CliError::Invalid(e.to_string()))?;
            let cand_source = cli_opt(&values, "candidate-source").map(PathBuf::from);
            let (backend, toolchain) = if let Some(vpxtool_raw) = cli_opt(&values, "vpxtool") {
                let (b, t) = table_review::trusted_backend(Path::new(vpxtool_raw))
                    .await
                    .map_err(CliError::Execution)?;
                (Some(b), Some(t))
            } else {
                (None, None)
            };
            let cs_bytes =
                project::read_regular(&cs_path, MAX_IMPORT_BYTES as u64).map_err(classify_err)?;
            let changeset: ImportChangeSet =
                serde_json::from_slice(&cs_bytes).map_err(|e| CliError::Invalid(e.to_string()))?;
            let (projects, project_name) =
                ProjectWorkspace::from_project_root(&project_root).map_err(classify_err)?;
            let report = verify_import_with_optional_source(
                &projects,
                &project_name,
                &wc_dir,
                &changeset,
                &candidate_vpx,
                cand_source.as_deref(),
                backend.as_ref(),
                toolchain.as_ref(),
                profile.as_ref(),
                &roots,
            )
            .await
            .map_err(classify_err)?;
            write_json_noclobber(&json_path, &report).map_err(CliError::Execution)?;
            Ok(0)
        }
        "status" => {
            let state_dir = PathBuf::from(cli_req(&values, "state-dir")?);
            let txn_id = cli_req(&values, "transaction-id")?;
            let json_path = PathBuf::from(cli_req(&values, "json")?);
            project::require_absent(&json_path, "JSON output destination")
                .map_err(|e| CliError::Invalid(e.to_string()))?;
            let report = transaction_status(&state_dir, txn_id).map_err(classify_err)?;
            write_json_noclobber(&json_path, &report).map_err(CliError::Execution)?;
            Ok(0)
        }
        "discard" => {
            let state_dir = PathBuf::from(cli_req(&values, "state-dir")?);
            let txn_id = cli_req(&values, "transaction-id")?;
            let json_path = PathBuf::from(cli_req(&values, "json")?);
            project::require_absent(&json_path, "JSON output destination")
                .map_err(|e| CliError::Invalid(e.to_string()))?;
            let report = discard_transaction(&state_dir, txn_id).map_err(classify_err)?;
            write_json_noclobber(&json_path, &report).map_err(CliError::Execution)?;
            Ok(0)
        }
        _ => unreachable!(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vpin::vpx::gameitem::{GameItemEnum, flasher::Flasher, flipper::Flipper, light::Light};

    fn write_test_project(root: &Path, table: &Path) -> Result<(ProjectWorkspace, String)> {
        let proj = root.join("Demo");
        fs::create_dir_all(proj.join("src/table"))?;
        fs::write(
            proj.join(project::MANIFEST_FILE),
            r#"[project]
name = "Demo"
version = "1.0.0"
schema_version = 1

[source]
directory = "src/table"
format = "vpxtool"

[build]
directory = "build"
filename = "Demo.vpx"

[toolchain]
vpxtool = "0.40.6"
vpx_target = "10.9"

[validation]
verify_structure = true
audit_references = true
check_missing_assets = true
check_script_dependencies = true

[safety]
allow_source_overwrite = false
require_backup = true
"#,
        )?;
        let src = proj.join("src/table");
        let code = vpx::open(table)?.read_gamedata()?.code.string;
        fs::write(src.join("script.vbs"), code.as_bytes())?;
        fs::write(src.join("version.txt"), b"1072")?;
        fs::write(src.join("gamedata.json"), br#"{"friction":0.075}"#)?;
        fs::write(src.join("gameitems.json"), b"[]")?;
        fs::write(src.join("info.json"), b"{}")?;
        ProjectWorkspace::from_project_root(&proj)
    }

    fn build_lighting_fixture_vpx(path: &Path) -> Result<()> {
        vpx::new_minimal_vpx(path)?;
        let mut table = vpx::read(path)?;
        table.version = vpin::vpx::version::Version::new(1072);
        table.set_script("Option Explicit\r\nSub GI_01_Hit():End Sub\r\n".into());
        table.gamedata.friction = 0.075;
        for i in 1..=24 {
            let mut light = Light::default();
            light.name = format!("GI_{i:02}");
            light.intensity = 1.0;
            light.drag_points.clear();
            table.add_game_item(GameItemEnum::Light(light));
        }
        for i in 1..=8 {
            let mut flasher = Flasher::default();
            flasher.name = format!("Flasher_{i:02}");
            flasher.height = 50.0;
            flasher.drag_points.clear();
            table.add_game_item(GameItemEnum::Flasher(flasher));
        }
        let mut flipper = Flipper::default();
        flipper.name = "FlipperLeft".into();
        flipper.strength = 2200.0;
        table.add_game_item(GameItemEnum::Flipper(flipper));
        vpx::write(path, &table)?;
        Ok(())
    }

    #[test]
    fn lighting_only_import_retains_24_gi_8_flashers_and_original_physics() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let base_build = dir.path().join("assembled.vpx");
        build_lighting_fixture_vpx(&base_build)?;
        let (projects, project_name) = write_test_project(dir.path(), &base_build)?;

        let app_root = dir.path().join("app");
        let prefs_root = dir.path().join("prefs");
        fs::create_dir_all(app_root.join("scripts"))?;
        fs::create_dir_all(&prefs_root)?;
        let roots = ScriptRoots::from_map(BTreeMap::from([
            ("app".into(), app_root),
            ("prefs".into(), prefs_root),
        ]))?;
        let profile = Profile {
            id: "desktop-7328".into(),
            player_build: 7328,
            platform: Platform::Windows,
            application_root: Some("app".into()),
            preferences_root: Some("prefs".into()),
        };

        let wc_dir = dir.path().join("working-copy");
        let wc = create_working_copy_from_vpx(
            &projects,
            &project_name,
            &wc_dir,
            &base_build,
            "10.9",
            None,
            Some(profile.clone()),
            &roots,
            || Ok(()),
        )?;
        assert!(wc_dir.join(BASE_VPX_NAME).is_file());
        let editor_vpx = wc_dir.join(EDITOR_COPY_NAME);
        assert!(editor_vpx.is_file());

        // Refuses creating over an existing working copy or inside tracked project root.
        assert!(
            create_working_copy_from_vpx(
                &projects,
                &project_name,
                &wc_dir,
                &base_build,
                "10.9",
                None,
                None,
                &roots,
                || Ok(()),
            )
            .is_err()
        );
        assert!(
            create_working_copy_from_vpx(
                &projects,
                &project_name,
                &dir.path().join("Demo/wc"),
                &base_build,
                "10.9",
                None,
                None,
                &roots,
                || Ok(()),
            )
            .is_err()
        );

        // Simulate VPX Editor saving 24 GI intensities + 8 flasher heights + 2 unintended physics fields.
        let mut edited = vpx::read(&editor_vpx)?;
        edited.gamedata.friction = 0.120;
        for item in &mut edited.gameitems {
            match item {
                GameItemEnum::Light(l) if l.name.starts_with("GI_") => l.intensity = 4.5,
                GameItemEnum::Flasher(f) if f.name.starts_with("Flasher_") => f.height = 85.0,
                GameItemEnum::Flipper(fl) if fl.name == "FlipperLeft" => fl.strength = 2600.0,
                _ => {}
            }
        }
        vpx::write(&editor_vpx, &edited)?;

        let scope = vec![ImportScope::Subsystem {
            subsystem: Subsystem::Lighting,
        }];
        let plan = plan_import(
            &projects,
            &project_name,
            &wc_dir,
            &editor_vpx,
            &scope,
            Some(&profile),
            &roots,
        )?;
        assert_eq!(plan.selected_candidates.len(), 32);
        assert_eq!(plan.proven_incidental_changes.len(), 2);
        assert!(plan.unsupported_selections.is_empty());
        assert!(plan.unresolved_native_differences.is_empty());
        assert!(plan.ready_for_export);

        let selection = select_and_export(
            &projects,
            &project_name,
            &wc_dir,
            &editor_vpx,
            &scope,
            None,
            &[],
            false,
            "Approve 24 GI + 8 flasher lighting edits only".into(),
            Some(&profile),
            &roots,
        )?;
        assert_eq!(selection.selected_count, 32);
        assert_eq!(selection.excluded_count, 2);
        assert_eq!(selection.changeset.working_copy_id, wc.working_copy_id);

        let out_root = dir.path().join("outputs");
        fs::create_dir_all(&out_root)?;
        let candidate_vpx = out_root.join("candidate.vpx");

        // Verify public entrypoint refuses without VPX_ENABLE_WRITES=1 when unset.
        if env::var("VPX_ENABLE_WRITES").ok().as_deref() != Some("1") {
            assert!(
                apply_import(
                    &projects,
                    &project_name,
                    &wc_dir,
                    &selection.changeset,
                    &selection.import_id,
                    true,
                    600,
                    &out_root,
                    &candidate_vpx,
                    None,
                    Some(&profile),
                    &roots,
                    |_| Ok(()),
                )
                .is_err()
            );
        }

        let (apply_report, _) = apply_import_verified(
            &projects,
            &project_name,
            &wc_dir,
            &selection.changeset,
            &selection.import_id,
            true,
            600,
            &out_root,
            &candidate_vpx,
            None,
            Some(&profile),
            &roots,
            |_| Ok(()),
        )?;
        assert_eq!(apply_report.operations_applied, 32);
        assert!(apply_report.mac_verified);

        let verify_report = verify_import(
            &projects,
            &project_name,
            &wc_dir,
            &selection.changeset,
            &candidate_vpx,
            Some(&profile),
            &roots,
        )?;
        assert_eq!(verify_report.status, "verified");
        assert!(verify_report.logical_state_matches_rebuild);
        assert!(verify_report.exact_binary_matches_rebuild);
        assert_eq!(verify_report.intended_changes_verified, 32);
        assert_eq!(verify_report.excluded_changes_unchanged, 2);
        assert!(verify_report.unexpected_changes.is_empty());

        let final_table = vpx::read(&candidate_vpx)?;
        assert!((final_table.gamedata.friction - 0.075).abs() < 1e-6);
        for item in &final_table.gameitems {
            match item {
                GameItemEnum::Light(l) => assert!((l.intensity - 4.5).abs() < 1e-6),
                GameItemEnum::Flasher(f) => assert!((f.height - 85.0).abs() < 1e-6),
                GameItemEnum::Flipper(fl) => assert!((fl.strength - 2200.0).abs() < 1e-6),
                _ => {}
            }
        }

        // Rollback via reverse_import restores original lighting and exact logical state.
        let rollback_cs = reverse_import(
            &projects,
            &project_name,
            &wc_dir,
            &selection.changeset,
            &candidate_vpx,
            Some(&profile),
            &roots,
        )?;
        let restored_vpx = out_root.join("restored.vpx");
        apply_operations_to_stage(&candidate_vpx, &restored_vpx, &rollback_cs.operations)?;
        assert_eq!(
            sequence_plan::state(&restored_vpx)?,
            sequence_plan::state(&wc_dir.join(BASE_VPX_NAME))?
        );

        // No-clobber & replay check.
        assert!(
            apply_import_verified(
                &projects,
                &project_name,
                &wc_dir,
                &selection.changeset,
                &selection.import_id,
                true,
                600,
                &out_root,
                &candidate_vpx,
                None,
                Some(&profile),
                &roots,
                |_| Ok(()),
            )
            .is_err()
        );
        let status = transaction_status(&out_root, &apply_report.transaction_id)?;
        assert_eq!(status.status, "published");
        assert_eq!(status.output_matches_candidate, Some(true));
        Ok(())
    }

    #[test]
    fn rename_ambiguity_and_unsupported_fields_are_refused() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let base_build = dir.path().join("base.vpx");
        build_lighting_fixture_vpx(&base_build)?;
        let (projects, project_name) = write_test_project(dir.path(), &base_build)?;
        let roots = ScriptRoots::default();
        let wc_dir = dir.path().join("wc");
        create_working_copy_from_vpx(
            &projects,
            &project_name,
            &wc_dir,
            &base_build,
            "10.9",
            None,
            None,
            &roots,
            || Ok(()),
        )?;

        let editor_vpx = wc_dir.join(EDITOR_COPY_NAME);
        let mut edited = vpx::read(&editor_vpx)?;
        // Rename GI_01 -> GI_01_Renamed and edit unsupported Flasher_01.alpha.
        for item in &mut edited.gameitems {
            match item {
                GameItemEnum::Light(l) if l.name == "GI_01" => l.name = "GI_01_Renamed".into(),
                GameItemEnum::Flasher(f) if f.name == "Flasher_01" => f.alpha = 123,
                _ => {}
            }
        }
        vpx::write(&editor_vpx, &edited)?;

        let scope = vec![
            ImportScope::Object {
                name: "GI_01".into(),
                fields: None,
            },
            ImportScope::Object {
                name: "Flasher_01".into(),
                fields: Some(vec!["rendering.alpha".into()]),
            },
        ];
        let plan = plan_import(
            &projects,
            &project_name,
            &wc_dir,
            &editor_vpx,
            &scope,
            None,
            &roots,
        )?;
        assert!(!plan.rename_or_ambiguity_findings.is_empty());
        assert!(
            plan.rename_or_ambiguity_findings
                .iter()
                .any(|f| f.status == "rename_ambiguity")
        );
        assert!(plan.unsupported_selections.len() >= 2);
        assert!(
            select_and_export(
                &projects,
                &project_name,
                &wc_dir,
                &editor_vpx,
                &scope,
                None,
                &[],
                false,
                "Should fail".into(),
                None,
                &roots,
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn verified_normalization_passes_while_unknown_streams_block_silent_exclusion() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let base_build = dir.path().join("base.vpx");
        build_lighting_fixture_vpx(&base_build)?;
        // Ensure base_build matches a pre-VPXTool 1072 table without /GameStg/CustomInfoTags.
        {
            let mut c = cfb::open_rw(&base_build)?;
            if c.exists("/GameStg/CustomInfoTags") {
                c.remove_stream("/GameStg/CustomInfoTags")?;
                c.flush()?;
            }
        }
        let mac = vpx::open(&base_build)?.compute_mac()?;
        {
            let mut c = cfb::open_rw(&base_build)?;
            c.create_stream("/GameStg/MAC")?.write_all(&mac)?;
            c.flush()?;
        }
        let (projects, project_name) = write_test_project(dir.path(), &base_build)?;
        let roots = ScriptRoots::default();
        let wc_dir = dir.path().join("wc");
        create_working_copy_from_vpx(
            &projects,
            &project_name,
            &wc_dir,
            &base_build,
            "10.9",
            None,
            None,
            &roots,
            || Ok(()),
        )?;

        let editor_vpx = wc_dir.join(EDITOR_COPY_NAME);
        let mut edited = vpx::read(&editor_vpx)?;
        for item in &mut edited.gameitems {
            if let GameItemEnum::Light(l) = item
                && l.name == "GI_01"
            {
                l.intensity = 3.0;
            }
        }
        vpx::write(&editor_vpx, &edited)?;

        // Add exact empty CustomInfoTags normalization for 1072 VPXTool 0.40.6.
        {
            let mut c = cfb::open_rw(&editor_vpx)?;
            c.create_stream("/GameStg/CustomInfoTags")?
                .write_all(b"\x04\x00\x00\x00ENDB")?;
            c.flush()?;
        }
        let mac = vpx::open(&editor_vpx)?.compute_mac()?;
        {
            let mut c = cfb::open_rw(&editor_vpx)?;
            c.create_stream("/GameStg/MAC")?.write_all(&mac)?;
            c.flush()?;
        }

        let scope = vec![ImportScope::Object {
            name: "GI_01".into(),
            fields: Some(vec!["rendering.intensity".into()]),
        }];
        let plan = plan_import(
            &projects,
            &project_name,
            &wc_dir,
            &editor_vpx,
            &scope,
            None,
            &roots,
        )?;
        assert_eq!(plan.verified_normalizations.len(), 1);
        assert!(plan.unresolved_native_differences.is_empty());
        assert!(plan.ready_for_export);

        // Now add an unmodeled unknown stream; silent exclusion must be blocked.
        {
            let mut c = cfb::open_rw(&editor_vpx)?;
            c.create_stream("/GameStg/UnknownExtra")?
                .write_all(b"abc")?;
            c.flush()?;
        }
        let blocked_plan = plan_import(
            &projects,
            &project_name,
            &wc_dir,
            &editor_vpx,
            &scope,
            None,
            &roots,
        )?;
        assert!(!blocked_plan.unresolved_native_differences.is_empty());
        assert!(!blocked_plan.ready_for_export);
        assert!(
            select_and_export(
                &projects,
                &project_name,
                &wc_dir,
                &editor_vpx,
                &scope,
                None,
                &[],
                false,
                "Blocked".into(),
                None,
                &roots,
            )
            .is_err()
        );
        // Explicit acknowledgment unblocks export while retaining unresolved record visibly.
        let acked = select_and_export(
            &projects,
            &project_name,
            &wc_dir,
            &editor_vpx,
            &scope,
            None,
            &[],
            true,
            "Acknowledged".into(),
            None,
            &roots,
        )?;
        assert_eq!(acked.unresolved_native_count, 1);
        Ok(())
    }

    #[test]
    fn stale_source_sidecar_shadowing_and_cancellation_fail_closed() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let base_build = dir.path().join("base.vpx");
        build_lighting_fixture_vpx(&base_build)?;
        let (projects, project_name) = write_test_project(dir.path(), &base_build)?;

        let app_root = dir.path().join("app");
        let prefs_root = dir.path().join("prefs");
        fs::create_dir_all(app_root.join("scripts"))?;
        fs::create_dir_all(&prefs_root)?;
        let roots = ScriptRoots::from_map(BTreeMap::from([
            ("app".into(), app_root),
            ("prefs".into(), prefs_root),
        ]))?;
        let profile = Profile {
            id: "desktop-7328".into(),
            player_build: 7328,
            platform: Platform::Windows,
            application_root: Some("app".into()),
            preferences_root: Some("prefs".into()),
        };

        let wc_dir = dir.path().join("wc");
        create_working_copy_from_vpx(
            &projects,
            &project_name,
            &wc_dir,
            &base_build,
            "10.9",
            None,
            Some(profile.clone()),
            &roots,
            || Ok(()),
        )?;

        let editor_vpx = wc_dir.join(EDITOR_COPY_NAME);
        let mut edited = vpx::read(&editor_vpx)?;
        for item in &mut edited.gameitems {
            if let GameItemEnum::Light(l) = item
                && l.name == "GI_01"
            {
                l.intensity = 2.0;
            }
        }
        vpx::write(&editor_vpx, &edited)?;

        let scope = vec![ImportScope::Subsystem {
            subsystem: Subsystem::Lighting,
        }];
        let selection = select_and_export(
            &projects,
            &project_name,
            &wc_dir,
            &editor_vpx,
            &scope,
            None,
            &[],
            false,
            "Light edit".into(),
            Some(&profile),
            &roots,
        )?;

        let out_root = dir.path().join("out");
        fs::create_dir_all(&out_root)?;

        // 1) Cancellation before publish aborts cleanly and writes no candidate VPX.
        let cancelled_vpx = out_root.join("cancelled.vpx");
        let err = apply_import_verified(
            &projects,
            &project_name,
            &wc_dir,
            &selection.changeset,
            &selection.import_id,
            true,
            600,
            &out_root,
            &cancelled_vpx,
            None,
            Some(&profile),
            &roots,
            |_| bail!("Cancelled before publication"),
        )
        .unwrap_err();
        assert!(err.to_string().contains("Cancelled"));
        assert!(!cancelled_vpx.exists());

        // 2) Sidecar shadowing base.vpx invalidates effective-script baseline (even with unchanged VPX bytes).
        let sidecar = wc_dir.join("base.vbs");
        fs::write(&sidecar, b"' shadowing override\r\n")?;
        assert!(
            apply_import_verified(
                &projects,
                &project_name,
                &wc_dir,
                &selection.changeset,
                &selection.import_id,
                true,
                600,
                &out_root,
                &out_root.join("shadowed.vpx"),
                None,
                Some(&profile),
                &roots,
                |_| Ok(()),
            )
            .is_err()
        );
        fs::remove_file(&sidecar)?;

        // 3) Stale project source rejects stale approval.
        fs::write(
            dir.path().join("Demo/src/table/gamedata.json"),
            br#"{"friction":0.09}"#,
        )?;
        assert!(
            apply_import_verified(
                &projects,
                &project_name,
                &wc_dir,
                &selection.changeset,
                &selection.import_id,
                true,
                600,
                &out_root,
                &out_root.join("stale.vpx"),
                None,
                Some(&profile),
                &roots,
                |_| Ok(()),
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn selective_ids_duplicate_ambiguity_and_shared_folder_sidecar_checks() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let base_build = dir.path().join("base.vpx");
        build_lighting_fixture_vpx(&base_build)?;
        let (projects, project_name) = write_test_project(dir.path(), &base_build)?;

        let app_root = dir.path().join("app");
        let prefs_root = dir.path().join("prefs");
        fs::create_dir_all(app_root.join("scripts"))?;
        fs::create_dir_all(&prefs_root)?;
        let roots = ScriptRoots::from_map(BTreeMap::from([
            ("app".into(), app_root),
            ("prefs".into(), prefs_root),
        ]))?;
        let profile = Profile {
            id: "desktop-7328".into(),
            player_build: 7328,
            platform: Platform::Windows,
            application_root: Some("app".into()),
            preferences_root: Some("prefs".into()),
        };

        let wc_dir = dir.path().join("wc");
        create_working_copy_from_vpx(
            &projects,
            &project_name,
            &wc_dir,
            &base_build,
            "10.9",
            None,
            Some(profile.clone()),
            &roots,
            || Ok(()),
        )?;

        let editor_vpx = wc_dir.join(EDITOR_COPY_NAME);
        let mut edited = vpx::read(&editor_vpx)?;
        for item in &mut edited.gameitems {
            match item {
                GameItemEnum::Light(l) if l.name == "GI_01" => l.intensity = 2.5,
                GameItemEnum::Light(l) if l.name == "GI_02" => l.intensity = 3.5,
                GameItemEnum::Flasher(f) if f.name == "Flasher_01" => f.height = 75.0,
                _ => {}
            }
        }
        vpx::write(&editor_vpx, &edited)?;

        // Select only GI_01 and Flasher_01; exclude GI_02 explicitly; verify portable_changeset is attached (2 ops).
        let scope = vec![ImportScope::Subsystem {
            subsystem: Subsystem::Lighting,
        }];
        let selection = select_and_export(
            &projects,
            &project_name,
            &wc_dir,
            &editor_vpx,
            &scope,
            Some(&[
                "object:GI_01:rendering.intensity:LightIntensity".into(),
                "object:Flasher_01:geometry.height:FlasherHeight".into(),
            ]),
            &[],
            false,
            "Selective 2-op export".into(),
            Some(&profile),
            &roots,
        )?;
        assert_eq!(selection.selected_count, 2);
        assert_eq!(selection.excluded_count, 1);
        assert!(selection.portable_changeset_included);
        let portable = selection.changeset.portable_changeset.as_ref().unwrap();
        changeset::validate(&wc_dir.join(BASE_VPX_NAME), BASE_VPX_NAME, portable)?;

        // Tampered ImportChangeSet fails validation.
        let mut tampered = selection.changeset.clone();
        tampered.description.push('!');
        assert!(validate_import_changeset_envelope(&tampered).is_err());

        // Shared folder script (wc.vbs in working-copy folder) affects both base.vpx and editor-copy.vpx.
        let folder_sidecar = wc_dir.join("wc.vbs");
        fs::write(&folder_sidecar, b"' shared folder script\r\n")?;
        let blocked = plan_import(
            &projects,
            &project_name,
            &wc_dir,
            &editor_vpx,
            &scope,
            Some(&profile),
            &roots,
        );
        assert!(blocked.is_err());
        fs::remove_file(&folder_sidecar)?;

        // Duplicate name in edited table produces ambiguity finding.
        let mut dup = vpx::read(&editor_vpx)?;
        let mut extra = Light::default();
        extra.name = "GI_03".into();
        dup.add_game_item(GameItemEnum::Light(extra));
        vpx::write(&editor_vpx, &dup)?;
        let dup_plan = plan_import(
            &projects,
            &project_name,
            &wc_dir,
            &editor_vpx,
            &[ImportScope::Object {
                name: "GI_03".into(),
                fields: None,
            }],
            Some(&profile),
            &roots,
        )?;
        assert!(
            dup_plan
                .rename_or_ambiguity_findings
                .iter()
                .any(|f| f.status == "ambiguous" && f.name.eq_ignore_ascii_case("GI_03"))
        );
        assert!(!dup_plan.unsupported_selections.is_empty());
        Ok(())
    }

    #[test]
    fn script_import_rejects_unapproved_gamedata_setting_tampering() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let base_build = dir.path().join("base.vpx");
        build_lighting_fixture_vpx(&base_build)?;
        let (projects, project_name) = write_test_project(dir.path(), &base_build)?;
        let roots = ScriptRoots::default();
        let wc_dir = dir.path().join("wc");
        create_working_copy_from_vpx(
            &projects,
            &project_name,
            &wc_dir,
            &base_build,
            "10.9",
            None,
            None,
            &roots,
            || Ok(()),
        )?;

        let editor_vpx = wc_dir.join(EDITOR_COPY_NAME);
        let mut edited = vpx::read(&editor_vpx)?;
        edited
            .set_script("Option Explicit\r\nSub GI_01_Hit():PlaySound \"Hit\":End Sub\r\n".into());
        edited.gamedata.friction = 0.120;
        vpx::write(&editor_vpx, &edited)?;

        let selection = select_and_export(
            &projects,
            &project_name,
            &wc_dir,
            &editor_vpx,
            &[ImportScope::Script],
            None,
            &[],
            false,
            "Script only".into(),
            None,
            &roots,
        )?;
        assert_eq!(selection.selected_count, 1);
        assert_eq!(selection.excluded_count, 1);

        let out_root = dir.path().join("out");
        fs::create_dir_all(&out_root)?;
        let cand_vpx = out_root.join("cand.vpx");
        apply_import_verified(
            &projects,
            &project_name,
            &wc_dir,
            &selection.changeset,
            &selection.import_id,
            true,
            600,
            &out_root,
            &cand_vpx,
            None,
            None,
            &roots,
            |_| Ok(()),
        )?;
        verify_import(
            &projects,
            &project_name,
            &wc_dir,
            &selection.changeset,
            &cand_vpx,
            None,
            &roots,
        )?;

        // Tamper cand.vpx with an unapproved friction change alongside the script edit.
        let mut tampered = vpx::read(&cand_vpx)?;
        tampered.gamedata.friction = 0.120;
        vpx::write(&cand_vpx, &tampered)?;
        assert!(
            verify_import(
                &projects,
                &project_name,
                &wc_dir,
                &selection.changeset,
                &cand_vpx,
                None,
                &roots,
            )
            .is_err()
        );
        Ok(())
    }
}
