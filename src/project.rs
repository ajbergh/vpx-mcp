//! Project discovery, staged authoring helpers, and file/tree comparison.
//! Path validation does not defend against adversarial filesystem races.

use crate::project_provenance::{self, BuildEvidence, ReceiptReport};
use anyhow::{Context, Result, bail};
use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    cell::Cell,
    env, fs,
    io::{Read, Write},
    path::{Component, Path, PathBuf},
};
use tempfile::NamedTempFile;
use walkdir::WalkDir;

pub const MANIFEST_FILE: &str = "vpx-project.toml";
pub const EXTRACTION_RECEIPT_FILE: &str = ".vpx-extraction.json";
pub const VPXTOOL_PINNED_VERSION: &str = "0.40.6";
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
const MAX_ENTRIES: usize = 10_000;
const MAX_PROJECT_ENTRIES: usize = 100_000;
const MAX_TREE_BYTES: u64 = 16 * 1024 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct ProjectWorkspace {
    root: PathBuf,
}

#[derive(Clone, Debug)]
pub struct ProjectLayout {
    pub relative_path: String,
    pub root: PathBuf,
    pub source_directory: PathBuf,
    pub build_output: PathBuf,
}

#[derive(Debug)]
pub struct PreparedBuild {
    pending: NamedTempFile,
    workspace: ProjectWorkspace,
    layout: ProjectLayout,
    evidence: BuildEvidence,
}

impl PreparedBuild {
    pub fn publish(self, before_publish: impl FnOnce() -> Result<()>) -> Result<()> {
        let (layout, manifest, manifest_sha256) =
            self.workspace.snapshot(&self.layout.relative_path)?;
        if manifest_sha256 != self.evidence.manifest_sha256
            || manifest.toolchain.vpx_target != self.evidence.vpx_target
            || layout.root != self.layout.root
        {
            bail!("Project or manifest changed during assembly");
        }
        require_absent(&layout.build_output, "Project build destination")?;
        let receipt = project_provenance::receipt_path(&layout);
        let metadata = fs::symlink_metadata(self.pending.path())?;
        if !metadata.is_file()
            || is_reparse(&metadata)
            || crate::change_plan::fingerprint(self.pending.path())? != self.evidence.output
        {
            bail!("Prepared candidate changed before publication");
        }
        if directory_summary(&layout.source_directory)? != self.evidence.source {
            bail!("Project source changed during assembly");
        }
        verify_script_bytes(self.pending.path(), &layout.source_directory)?;
        if crate::change_plan::fingerprint(&layout.source_directory.join("script.vbs"))?.sha256
            != self.evidence.embedded_script_sha256
        {
            bail!("Embedded source script changed during assembly");
        }
        if read_manifest_snapshot(&layout.root)?.1 != manifest_sha256 {
            bail!("Manifest or Git revision changed before build publication");
        }
        if let (Some(expected_repository), Some(expected_project)) = (
            self.evidence.repository_sha.as_ref(),
            (!self.evidence.project_path.is_empty()).then_some(&self.evidence.project_path),
        ) {
            let (repository_sha, project_path) =
                project_provenance::project_identity(&layout.root)?;
            if repository_sha != *expected_repository || project_path != **expected_project {
                bail!("Repository or project path changed before build publication");
            }
        }
        let receipt_bytes =
            serde_json::to_vec_pretty(&project_provenance::BuildReceipt::new(self.evidence)?)?;
        before_publish()?;
        publish_bytes(&layout.root, &receipt, &receipt_bytes)?;
        if let Err(error) = self.pending.persist_noclobber(&layout.build_output) {
            // The receipt reserves this build name for cooperating publishers.
            if read_regular(&receipt, project_provenance::MAX_RECEIPT_BYTES)
                .is_ok_and(|current| current == receipt_bytes)
            {
                fs::remove_file(&receipt).context("Cannot remove incomplete build receipt")?;
            }
            return Err(error.error).context("Cannot publish project build without overwrite");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DirectorySummary {
    pub file_count: usize,
    pub total_bytes: u64,
    pub sha256: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DirectoryDifference {
    pub index: usize,
    pub path: String,
    pub change: String,
    pub before_is_directory: Option<bool>,
    pub before_bytes: Option<u64>,
    pub before_sha256: Option<String>,
    pub after_is_directory: Option<bool>,
    pub after_bytes: Option<u64>,
    pub after_sha256: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DirectoryComparison {
    pub exact_match: bool,
    pub before: DirectorySummary,
    pub after: DirectorySummary,
    pub total_differences: usize,
    pub added_entries: usize,
    pub removed_entries: usize,
    pub modified_entries: usize,
    pub differences: Vec<DirectoryDifference>,
    pub next_index: Option<usize>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ProjectArtifactReport {
    pub schema_version: u32,
    pub operation: String,
    pub project_path: String,
    pub input_path: String,
    pub output_path: String,
    pub vpxtool_version: String,
    pub file_count: usize,
    pub total_bytes: u64,
    pub sha256: String,
    pub verification: String,
    pub provenance_path: String,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExtractionEvidence {
    pub schema_version: u32,
    pub source_path: String,
    pub source: DirectorySummary,
    pub input: crate::change_plan::Fingerprint,
    pub vpxtool_version: String,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct TreeEntry {
    is_directory: bool,
    bytes: u64,
    sha256: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectManifest {
    pub project: Project,
    pub source: Source,
    pub build: Build,
    pub toolchain: Toolchain,
    pub validation: Validation,
    pub safety: Safety,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub name: String,
    pub version: String,
    pub schema_version: u32,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub directory: String,
    pub format: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Build {
    pub directory: String,
    pub filename: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Toolchain {
    pub vpxtool: String,
    pub vpx_target: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Validation {
    pub verify_structure: bool,
    pub audit_references: bool,
    pub check_missing_assets: bool,
    pub check_script_dependencies: bool,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Safety {
    pub allow_source_overwrite: bool,
    pub require_backup: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ProjectInfo {
    pub path: String,
    pub manifest: ProjectManifest,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ProjectCheck {
    pub code: String,
    pub status: String,
    pub summary: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ProjectBuildSummary {
    pub path: String,
    pub fingerprint: crate::change_plan::Fingerprint,
    pub vpx_format_version: Option<u32>,
    pub mac_verified: bool,
    pub references: Option<ProjectReferenceSummary>,
    pub script_findings: Option<ProjectFindingSummary>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ProjectReferenceSummary {
    pub total_edges: usize,
    pub stored_edges: usize,
    pub lexical_edges: usize,
    pub omitted_api_candidates: usize,
    pub unique_resolutions: usize,
    pub ambiguous_resolutions: usize,
    pub not_found_resolutions: usize,
    pub catalog_unavailable_resolutions: usize,
    pub external_not_checked: usize,
    pub edge_details_included: bool,
    pub summary_complete: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ProjectFindingSummary {
    pub total: usize,
    pub errors: usize,
    pub warnings: usize,
    pub suggestions: usize,
    pub finding_details_included: bool,
    pub summary_complete: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ProjectCheckReport {
    pub schema_version: u32,
    pub status: String,
    pub build_state: BuildState,
    pub project_path: String,
    pub project_name: String,
    pub project_version: String,
    pub tool_versions: ProjectToolVersions,
    pub source: Option<DirectorySummary>,
    pub build: Option<ProjectBuildSummary>,
    pub lifecycle: ProjectLifecycle,
    pub extraction: Option<ExtractionEvidence>,
    pub provenance: ReceiptReport,
    pub runtime_tested: bool,
    pub checks: Vec<ProjectCheck>,
    pub markdown: String,
}

#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BuildState {
    MissingSource,
    InvalidSource,
    MissingBuild,
    InvalidBuild,
    UnknownProvenance,
    StaleBuild,
    Incomplete,
    Verified,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProjectLifecycle {
    Initialized,
    Extracted,
    Modified,
    Built,
    Validated,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ProjectToolVersions {
    pub vpx_mcp: String,
    pub vpxtool_required: String,
    pub vpxtool_manifest: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ProjectSummary {
    pub path: String,
    pub name: String,
    pub version: String,
    pub schema_version: u32,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ProjectIssue {
    pub path: String,
    pub code: &'static str,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ProjectList {
    pub projects: Vec<ProjectSummary>,
    pub invalid_projects: Vec<ProjectIssue>,
    pub truncated: bool,
    pub skipped_entries: usize,
}

impl ProjectWorkspace {
    pub fn from_project_root(root: &Path) -> Result<(Self, String)> {
        let root = canonical_directory(root, "project root")?;
        let name = root
            .file_name()
            .and_then(|name| name.to_str())
            .context("Project root must have a Unicode directory name")?
            .to_owned();
        let parent = root
            .parent()
            .context("Project root must not be a filesystem root")?;
        Ok((
            Self {
                root: parent.to_owned(),
            },
            name,
        ))
    }

    pub fn from_env(table_root: &Path) -> Result<Self> {
        let configured_root = env::var_os("VPX_PROJECTS_ROOT")
            .context("Set VPX_PROJECTS_ROOT to an existing project directory")?;
        let root = canonical_directory(&PathBuf::from(configured_root), "VPX_PROJECTS_ROOT")?;
        ensure_disjoint_roots(&root, "VPX_TABLES_ROOT", table_root)?;
        for name in ["VPX_ASSETS_ROOT", "VPX_OUTPUT_ROOT"] {
            if let Some(value) = env::var_os(name) {
                let path = canonical_directory(&PathBuf::from(value), name)?;
                ensure_disjoint_roots(&root, name, &path)?;
            }
        }
        Ok(Self { root })
    }

    pub fn open(&self, input: &str) -> Result<ProjectInfo> {
        let project_path = self.resolve(input)?;
        let manifest = read_manifest(&project_path)?;
        validate_declared_directories(&project_path, &manifest)?;
        Ok(ProjectInfo {
            path: input.replace('\\', "/"),
            manifest,
        })
    }

    pub fn init(
        &self,
        input: &str,
        name: String,
        version: String,
        build_filename: Option<String>,
    ) -> Result<ProjectInfo> {
        let relative = safe_relative_path(input, "project path")?;
        let root = self.root.join(&relative);
        let mut manifest: ProjectManifest = toml::from_str(include_str!(
            "../examples/table-project-template/vpx-project.toml"
        ))?;
        manifest.build.filename = build_filename.unwrap_or_else(|| format!("{name}.vpx"));
        manifest.project.name = name;
        manifest.project.version = version;
        validate_manifest(&manifest)?;
        ensure_project_parent(&self.root, &root)?;
        validate_declared_directories(&root, &manifest)?;
        require_absent(&root.join(&manifest.source.directory), "Project source")?;
        require_absent(
            &root.join(&manifest.build.directory),
            "Project build directory",
        )?;
        require_absent(
            &root.join(EXTRACTION_RECEIPT_FILE),
            "Project extraction receipt",
        )?;
        publish_bytes(
            &root,
            &root.join(MANIFEST_FILE),
            toml::to_string_pretty(&manifest)?.as_bytes(),
        )?;
        Ok(ProjectInfo {
            path: relative_text(&relative)?,
            manifest,
        })
    }

    pub fn check(
        &self,
        input: &str,
        toolchain: Option<&project_provenance::ToolIdentity>,
    ) -> Result<ProjectCheckReport> {
        let (layout, manifest, manifest_sha256) = self.snapshot(input)?;
        let info = ProjectInfo {
            path: layout.relative_path.clone(),
            manifest,
        };
        let (source, mut checks) = match fs::symlink_metadata(&layout.source_directory) {
            Ok(_) => match validated_source(&layout.source_directory) {
                Ok(summary) => (
                    Some(summary),
                    vec![ProjectCheck {
                        code: "source_inventory".into(),
                        status: "pass".into(),
                        summary: "Source inventory and expanded metadata preflight completed."
                            .into(),
                    }],
                ),
                Err(_) => (
                    None,
                    vec![ProjectCheck {
                        code: "invalid_source".into(),
                        status: "error".into(),
                        summary: "Source inventory or expanded metadata preflight failed.".into(),
                    }],
                ),
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (
                None,
                vec![ProjectCheck {
                    code: "source_missing".into(),
                    status: "warning".into(),
                    summary: "No source directory exists; source inventory is unavailable.".into(),
                }],
            ),
            Err(error) => return Err(error.into()),
        };
        checks.insert(
            0,
            ProjectCheck {
                code: "manifest_valid".into(),
                status: "pass".into(),
                summary: "Schema-v1 manifest and workspace boundaries are valid.".into(),
            },
        );
        if info.manifest.toolchain.vpxtool != VPXTOOL_PINNED_VERSION {
            checks.push(ProjectCheck {
                code: "vpxtool_pin_mismatch".into(),
                status: "warning".into(),
                summary: format!(
                    "Manifest declares VPXTool {}; this project workflow requires {}. The manifest value is informational and is never executed.",
                    info.manifest.toolchain.vpxtool, VPXTOOL_PINNED_VERSION
                ),
            });
        }
        let build_relative_path = format!(
            "{}/{}",
            info.manifest.build.directory, info.manifest.build.filename
        );
        let build = match fs::symlink_metadata(&layout.build_output) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                checks.push(ProjectCheck {
                    code: "build_missing".into(),
                    status: "warning".into(),
                    summary: "No build output exists; table-specific checks were not run.".into(),
                });
                None
            }
            Err(error) => return Err(error.into()),
            Ok(metadata) if is_reparse(&metadata) || !metadata.file_type().is_file() => {
                checks.push(ProjectCheck {
                    code: "build_not_regular_file".into(),
                    status: "error".into(),
                    summary: "The configured build output is not a regular file.".into(),
                });
                None
            }
            Ok(_) => Some(Self::check_build_output(
                &layout.build_output,
                &build_relative_path,
                &mut checks,
            )?),
        };
        if let Some(build) = &build
            && source.is_some()
            && build.vpx_format_version.is_some()
            && verify_script_bytes(&layout.build_output, &layout.source_directory).is_err()
        {
            checks.push(ProjectCheck {
                code: "script_bytes_unverified".into(),
                status: "error".into(),
                summary: "Cannot confirm exact embedded CODE against source script.vbs.".into(),
            });
        }
        let provenance = project_provenance::verify(
            &layout,
            &info.manifest,
            &manifest_sha256,
            source.as_ref(),
            build.as_ref(),
            toolchain,
        );
        let build_provenance_status = if provenance.issues.is_empty() {
            "pass"
        } else if build.is_some() {
            "error"
        } else {
            "warning"
        };
        checks.push(ProjectCheck {
            code: "build_provenance".into(),
            status: build_provenance_status.into(),
            summary: if provenance.issues.is_empty() {
                "Receipt matches the current build, manifest, source and toolchain.".into()
            } else {
                provenance.issues.join(", ")
            },
        });
        if let Some(source_before) = &source {
            let stable = directory_summary(&layout.source_directory)
                .is_ok_and(|after| after == *source_before);
            checks.push(ProjectCheck {
                code: "source_inventory_stable".into(),
                status: if stable { "pass" } else { "error" }.into(),
                summary: if stable {
                    "Source inventory remained unchanged during the check.".into()
                } else {
                    "Source inventory changed during the check; report evidence may be stale."
                        .into()
                },
            });
        }
        if !read_manifest_snapshot(&layout.root).is_ok_and(|(_, sha256)| sha256 == manifest_sha256)
        {
            checks.push(ProjectCheck {
                code: "manifest_changed_during_check".into(),
                status: "error".into(),
                summary: "Project manifest changed during validation.".into(),
            });
        }
        if let Some(build) = &build {
            let receipt_stable = provenance.receipt_sha256.as_deref().is_none_or(|digest| {
                read_regular(
                    &project_provenance::receipt_path(&layout),
                    project_provenance::MAX_RECEIPT_BYTES,
                )
                .is_ok_and(|bytes| crate::change_plan::sha(&bytes) == digest)
            });
            let output_stable = fs::symlink_metadata(&layout.build_output)
                .is_ok_and(|metadata| metadata.is_file() && !is_reparse(&metadata))
                && crate::change_plan::fingerprint(&layout.build_output)
                    .is_ok_and(|current| current == build.fingerprint);
            if !receipt_stable || !output_stable {
                checks.push(ProjectCheck {
                    code: "build_evidence_changed_during_check".into(),
                    status: "error".into(),
                    summary: "Build output or provenance changed during validation.".into(),
                });
            }
        }
        let status = if checks.iter().any(|check| check.status == "error") {
            "failed"
        } else if checks.iter().any(|check| check.status == "warning") {
            "incomplete"
        } else {
            "passed"
        };
        let extraction = read_regular(
            &layout.root.join(EXTRACTION_RECEIPT_FILE),
            project_provenance::MAX_RECEIPT_BYTES,
        )
        .ok()
        .and_then(|bytes| serde_json::from_slice::<ExtractionEvidence>(&bytes).ok())
        .filter(|evidence| {
            evidence.schema_version == 1
                && evidence.source_path == info.manifest.source.directory
                && project_provenance::is_sha256(&evidence.source.sha256)
        });
        let changed_since_extraction = extraction
            .as_ref()
            .is_some_and(|evidence| source.as_ref() != Some(&evidence.source));
        let lifecycle = if status == "passed" {
            ProjectLifecycle::Validated
        } else if provenance.issues.contains(&"source_changed")
            || (provenance.receipt.is_some() && source.is_none())
            || (build.is_none() && changed_since_extraction)
        {
            ProjectLifecycle::Modified
        } else if build.is_some() {
            ProjectLifecycle::Built
        } else if source.is_some() {
            ProjectLifecycle::Extracted
        } else if checks.iter().any(|check| check.code == "invalid_source") {
            ProjectLifecycle::Modified
        } else {
            ProjectLifecycle::Initialized
        };
        let build_state = if checks.iter().any(|check| check.code == "invalid_source") {
            BuildState::InvalidSource
        } else if source.is_none() {
            BuildState::MissingSource
        } else if build.is_none() {
            BuildState::MissingBuild
        } else if build
            .as_ref()
            .is_some_and(|build| !build.mac_verified || build.vpx_format_version.is_none())
        {
            BuildState::InvalidBuild
        } else if provenance.status == "stale_build" {
            BuildState::StaleBuild
        } else if provenance.status == "unknown_provenance" {
            BuildState::UnknownProvenance
        } else if status == "passed" {
            BuildState::Verified
        } else {
            BuildState::Incomplete
        };
        let mut report = ProjectCheckReport {
            schema_version: 2,
            status: status.into(),
            build_state,
            project_path: info.path,
            project_name: info.manifest.project.name,
            project_version: info.manifest.project.version,
            tool_versions: ProjectToolVersions {
                vpx_mcp: env!("CARGO_PKG_VERSION").into(),
                vpxtool_required: VPXTOOL_PINNED_VERSION.into(),
                vpxtool_manifest: info.manifest.toolchain.vpxtool,
            },
            source,
            build,
            lifecycle,
            extraction,
            provenance,
            runtime_tested: false,
            checks,
            markdown: String::new(),
        };
        report.markdown = Self::render_check_markdown(&report);
        Ok(report)
    }

    pub fn layout(&self, input: &str) -> Result<ProjectLayout> {
        Ok(self.snapshot(input)?.0)
    }

    pub fn snapshot(&self, input: &str) -> Result<(ProjectLayout, ProjectManifest, String)> {
        let root = self.resolve(input)?;
        let (manifest, sha256) = read_manifest_snapshot(&root)?;
        validate_declared_directories(&root, &manifest)?;
        let layout = ProjectLayout {
            relative_path: input.replace('\\', "/"),
            source_directory: root.join(&manifest.source.directory),
            build_output: root
                .join(&manifest.build.directory)
                .join(&manifest.build.filename),
            root,
        };
        Ok((layout, manifest, sha256))
    }

    pub fn prepare_build(
        &self,
        layout: &ProjectLayout,
        candidate: &Path,
        evidence: BuildEvidence,
    ) -> Result<PreparedBuild> {
        let pending = prepare_assembled_file(
            &layout.root,
            candidate,
            &layout.build_output,
            &evidence.output,
        )?;
        let receipt_path = project_provenance::receipt_path(layout);
        require_absent(&receipt_path, "Build receipt")?;
        require_absent(&layout.build_output, "Project build destination")?;
        Ok(PreparedBuild {
            pending,
            workspace: self.clone(),
            layout: layout.clone(),
            evidence,
        })
    }

    pub fn publish_extraction(
        &self,
        layout: &ProjectLayout,
        staged: &Path,
        manifest_sha256: &str,
        input: crate::change_plan::Fingerprint,
        vpxtool_version: String,
        before_publish: impl FnOnce() -> Result<()>,
    ) -> Result<DirectorySummary> {
        let summary = validated_source(staged)?;
        let (current, manifest, current_sha256) = self.snapshot(&layout.relative_path)?;
        if current_sha256 != manifest_sha256 || current.source_directory != layout.source_directory
        {
            bail!("Project manifest changed during extraction");
        }
        require_absent(&layout.source_directory, "Project extraction destination")?;
        let receipt = layout.root.join(EXTRACTION_RECEIPT_FILE);
        let evidence = ExtractionEvidence {
            schema_version: 1,
            source_path: manifest.source.directory,
            source: summary,
            input,
            vpxtool_version,
        };
        let bytes = serde_json::to_vec_pretty(&evidence)?;
        before_publish()?;
        publish_bytes(&layout.root, &receipt, &bytes)?;
        match publish_extracted_directory(
            &layout.root,
            staged,
            &layout.source_directory,
            &evidence.source,
        ) {
            Ok(summary) => Ok(summary),
            Err(error) => {
                if read_regular(&receipt, project_provenance::MAX_RECEIPT_BYTES)
                    .is_ok_and(|current| current == bytes)
                {
                    fs::remove_file(&receipt)
                        .context("Cannot remove incomplete extraction receipt")?;
                }
                Err(error)
            }
        }
    }

    fn check_build_output(
        path: &Path,
        relative_path: &str,
        checks: &mut Vec<ProjectCheck>,
    ) -> Result<ProjectBuildSummary> {
        let fingerprint = crate::change_plan::fingerprint(path)?;
        let parsed = (|| -> Result<u32> {
            let mut table = vpin::vpx::open(path)?;
            table.read_gamedata()?;
            Ok(table.read_version()?.u32())
        })();
        let vpx_format_version = match parsed {
            Ok(version) => {
                checks.push(ProjectCheck {
                    code: "build_parse".into(),
                    status: "pass".into(),
                    summary: format!("VPX structure parsed; native format version {version}."),
                });
                Some(version)
            }
            Err(_) => {
                checks.push(ProjectCheck {
                    code: "build_parse_failed".into(),
                    status: "error".into(),
                    summary: "The build output could not be parsed as a VPX table.".into(),
                });
                None
            }
        };
        let mac_verified = crate::apply_plan::require_mac(path).is_ok();
        checks.push(ProjectCheck {
            code: "build_mac".into(),
            status: if mac_verified { "pass" } else { "error" }.into(),
            summary: if mac_verified {
                "VPX MAC verification passed.".into()
            } else {
                "VPX MAC verification failed.".into()
            },
        });

        let (references, script_findings) = if vpx_format_version.is_some() {
            let reference = crate::references::unified(
                path,
                &crate::references::UnifiedQuery {
                    limit: Some(1),
                    ..Default::default()
                },
            );
            let findings = crate::structured_audit::audit(
                path,
                &crate::structured_audit::AuditQuery {
                    limit: Some(1),
                    ..Default::default()
                },
            );
            let references = match reference {
                Ok(report) => {
                    let unresolved = report.not_found_resolutions > 0
                        || report.ambiguous_resolutions > 0
                        || report.catalog_unavailable_resolutions > 0;
                    checks.push(ProjectCheck {
                        code: "reference_audit".into(),
                        status: if unresolved { "warning" } else { "pass" }.into(),
                        summary: format!(
                            "{} reference candidates: {} unresolved, {} ambiguous, {} catalogs unavailable; {} dynamic or unsupported API candidates omitted.",
                            report.total_edges,
                            report.not_found_resolutions,
                            report.ambiguous_resolutions,
                            report.catalog_unavailable_resolutions,
                            report.omitted_api_candidates,
                        ),
                    });
                    Some(ProjectReferenceSummary {
                        total_edges: report.total_edges,
                        stored_edges: report.stored_edges,
                        lexical_edges: report.lexical_edges,
                        omitted_api_candidates: report.omitted_api_candidates,
                        unique_resolutions: report.unique_resolutions,
                        ambiguous_resolutions: report.ambiguous_resolutions,
                        not_found_resolutions: report.not_found_resolutions,
                        catalog_unavailable_resolutions: report.catalog_unavailable_resolutions,
                        external_not_checked: report.external_not_checked,
                        edge_details_included: false,
                        summary_complete: true,
                    })
                }
                Err(_) => {
                    checks.push(ProjectCheck {
                        code: "reference_audit_failed".into(),
                        status: "error".into(),
                        summary: "Static reference analysis could not complete.".into(),
                    });
                    None
                }
            };
            let script_findings = match findings {
                Ok(report) => {
                    let counts = &report.total_counts;
                    let status = if counts.error > 0 { "error" } else { "pass" };
                    checks.push(ProjectCheck {
                        code: "script_audit".into(),
                        status: status.into(),
                        summary: format!(
                            "{} static findings: {} errors, {} warnings, {} suggestions; this is not runtime validation.",
                            report.total_findings, counts.error, counts.warning, counts.suggestion
                        ),
                    });
                    Some(ProjectFindingSummary {
                        total: report.total_findings,
                        errors: counts.error,
                        warnings: counts.warning,
                        suggestions: counts.suggestion,
                        finding_details_included: false,
                        summary_complete: true,
                    })
                }
                Err(_) => {
                    checks.push(ProjectCheck {
                        code: "script_audit_failed".into(),
                        status: "error".into(),
                        summary: "Static script analysis could not complete.".into(),
                    });
                    None
                }
            };
            (references, script_findings)
        } else {
            (None, None)
        };
        if crate::change_plan::fingerprint(path)? != fingerprint {
            checks.push(ProjectCheck {
                code: "build_stability".into(),
                status: "error".into(),
                summary: "Build output changed during validation.".into(),
            });
        } else {
            checks.push(ProjectCheck {
                code: "build_stability".into(),
                status: "pass".into(),
                summary: "Build output remained unchanged during validation.".into(),
            });
        }
        Ok(ProjectBuildSummary {
            path: relative_path.into(),
            fingerprint,
            vpx_format_version,
            mac_verified,
            references,
            script_findings,
        })
    }

    fn render_check_markdown(report: &ProjectCheckReport) -> String {
        let source_inventory = report.source.as_ref().map_or_else(
            || "not available".into(),
            |source| {
                format!(
                    "{} files, {} bytes, SHA-256 `{}`",
                    source.file_count, source.total_bytes, source.sha256
                )
            },
        );
        let mut markdown = format!(
            "# VPX project CI report\n\n- Status: **{}**\n- Schema version: {}\n- Project: {}\n- Project version: {}\n- Project path: `{}`\n- Source inventory: {}\n- Runtime tested: no\n- VPX MCP: {}\n- VPXTool required: {}\n- VPXTool declared by manifest: {}\n",
            report.status,
            report.schema_version,
            Self::markdown_cell(&report.project_name),
            Self::markdown_cell(&report.project_version),
            Self::markdown_cell(&report.project_path),
            source_inventory,
            report.tool_versions.vpx_mcp,
            report.tool_versions.vpxtool_required,
            Self::markdown_cell(&report.tool_versions.vpxtool_manifest),
        );
        markdown.push_str("\n## Checks\n\n| Check | Status | Summary |\n| --- | --- | --- |\n");
        for check in &report.checks {
            markdown.push_str(&format!(
                "| {} | {} | {} |\n",
                check.code,
                check.status,
                Self::markdown_cell(&check.summary)
            ));
        }
        if let Some(build) = &report.build {
            markdown.push_str(&format!(
                "\n## Build evidence\n\n- File: `{}`\n- SHA-256: `{}`\n- Native VPX format version: {}\n- MAC verified: {}\n- Runtime tested: no\n",
                Self::markdown_cell(&build.path),
                build.fingerprint.sha256,
                build
                    .vpx_format_version
                    .map_or_else(|| "unavailable".into(), |version| version.to_string()),
                build.mac_verified,
            ));
            if let Some(references) = &build.references {
                markdown.push_str(&format!(
                    "- References: {} total ({} stored, {} lexical); {} unique, {} ambiguous, {} not found, {} catalogs unavailable, {} external unchecked; {} API candidates omitted; summary complete: {}; edge details included: {}\n",
                    references.total_edges,
                    references.stored_edges,
                    references.lexical_edges,
                    references.unique_resolutions,
                    references.ambiguous_resolutions,
                    references.not_found_resolutions,
                    references.catalog_unavailable_resolutions,
                    references.external_not_checked,
                    references.omitted_api_candidates,
                    references.summary_complete,
                    references.edge_details_included
                ));
            }
            if let Some(findings) = &build.script_findings {
                markdown.push_str(&format!(
                    "- Static script findings: {} total ({} errors, {} warnings, {} suggestions); summary complete: {}; finding details included: {}\n",
                    findings.total,
                    findings.errors,
                    findings.warnings,
                    findings.suggestions,
                    findings.summary_complete,
                    findings.finding_details_included
                ));
            }
        }
        markdown.push_str(
            "\nThis report contains static evidence only. It does not execute table scripts or certify editor, gameplay, cabinet, or runtime behavior.\n",
        );
        markdown
    }

    fn markdown_cell(value: &str) -> String {
        value
            .replace('\\', "\\\\")
            .replace('|', "\\|")
            .replace('\r', " ")
            .replace('\n', " ")
    }

    pub fn resolve_file(&self, input: &str) -> Result<PathBuf> {
        let relative = safe_relative_path(input, "project file path")?;
        let mut current = self.root.clone();
        for component in relative.components() {
            let Component::Normal(component) = component else {
                bail!("Project file path must remain within VPX_PROJECTS_ROOT");
            };
            current.push(component);
            let metadata = fs::symlink_metadata(&current).context("Project file not found")?;
            if is_reparse(&metadata) {
                bail!("Project file paths through symlinks or reparse points are refused");
            }
        }
        let path = dunce::canonicalize(&current).context("Project file not found")?;
        let metadata = fs::symlink_metadata(&path)?;
        if !path.starts_with(&self.root) || !metadata.is_file() || is_reparse(&metadata) {
            bail!("Expected a regular project file within VPX_PROJECTS_ROOT");
        }
        Ok(path)
    }

    pub fn relative_file_path(&self, path: &Path) -> Result<String> {
        let canonical = dunce::canonicalize(path)?;
        if !canonical.starts_with(&self.root) {
            bail!("Project file is outside VPX_PROJECTS_ROOT");
        }
        let relative = canonical.strip_prefix(&self.root)?;
        let text = relative_text(relative)?;
        safe_relative_path(&text, "project file path")?;
        Ok(text)
    }

    pub fn discover(&self, max_depth: usize, limit: usize) -> Result<ProjectList> {
        if !(1..=8).contains(&max_depth) || !(1..=1000).contains(&limit) {
            bail!("max_depth must be 1–8 and limit must be 1–1000");
        }

        let mut projects = Vec::new();
        let mut invalid_projects = Vec::new();
        let mut skipped_entries = 0;
        let skipped_linked_entries = Cell::new(0);
        let mut truncated = false;
        for (index, entry) in WalkDir::new(&self.root)
            .follow_links(false)
            .max_depth(max_depth)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|entry| {
                if entry.depth() == 0 {
                    return true;
                }
                if entry.file_type().is_symlink() {
                    skipped_linked_entries.set(skipped_linked_entries.get() + 1);
                    return false;
                }
                if !entry.file_type().is_dir() {
                    return true;
                }
                match fs::symlink_metadata(entry.path()) {
                    Ok(metadata) if !is_reparse(&metadata) => true,
                    _ => {
                        skipped_linked_entries.set(skipped_linked_entries.get() + 1);
                        false
                    }
                }
            })
            .enumerate()
        {
            if index >= MAX_ENTRIES {
                truncated = true;
                break;
            }
            let Ok(entry) = entry else {
                skipped_entries += 1;
                continue;
            };
            if entry.depth() == 0 {
                continue;
            }
            if entry.file_type().is_symlink() {
                skipped_entries += 1;
                continue;
            }
            if !entry.file_type().is_dir() {
                continue;
            }
            let Ok(metadata) = fs::symlink_metadata(entry.path()) else {
                skipped_entries += 1;
                continue;
            };
            if is_reparse(&metadata) {
                skipped_entries += 1;
                continue;
            }
            let relative = match entry.path().strip_prefix(&self.root) {
                Ok(path) => match relative_text(path) {
                    Ok(path) => path,
                    Err(_) => {
                        skipped_entries += 1;
                        continue;
                    }
                },
                Err(_) => {
                    skipped_entries += 1;
                    continue;
                }
            };
            let manifest_path = entry.path().join(MANIFEST_FILE);
            match fs::symlink_metadata(&manifest_path) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => {
                    skipped_entries += 1;
                    continue;
                }
                Ok(_) => {}
            }
            if projects.len() + invalid_projects.len() >= limit {
                truncated = true;
                break;
            }
            match self.open(&relative) {
                Ok(info) => projects.push(ProjectSummary {
                    path: info.path,
                    name: info.manifest.project.name,
                    version: info.manifest.project.version,
                    schema_version: info.manifest.project.schema_version,
                }),
                Err(_) => invalid_projects.push(ProjectIssue {
                    path: relative,
                    code: "PROJECT_MANIFEST_INVALID",
                }),
            }
        }
        Ok(ProjectList {
            projects,
            invalid_projects,
            truncated,
            skipped_entries: skipped_entries + skipped_linked_entries.get(),
        })
    }

    pub(crate) fn studio_root(&self, input: &str) -> Result<PathBuf> {
        self.resolve(input)
    }

    fn resolve(&self, input: &str) -> Result<PathBuf> {
        let relative = safe_relative_path(input, "project path")?;
        let mut current = self.root.clone();
        for component in relative.components() {
            let Component::Normal(component) = component else {
                bail!("Project path must remain within VPX_PROJECTS_ROOT");
            };
            current.push(component);
            let metadata = fs::symlink_metadata(&current).context("Project path not found")?;
            if is_reparse(&metadata) {
                bail!("Project paths through symlinks or reparse points are refused");
            }
        }
        let path = dunce::canonicalize(&current).context("Project path not found")?;
        if !path.starts_with(&self.root) || !path.is_dir() {
            bail!("Expected a project directory within VPX_PROJECTS_ROOT");
        }
        Ok(path)
    }
}

pub fn directory_summary(path: &Path) -> Result<DirectorySummary> {
    let entries = directory_inventory(path)?;
    Ok(summarize_inventory(&entries))
}

fn summarize_inventory(
    entries: &std::collections::BTreeMap<String, TreeEntry>,
) -> DirectorySummary {
    let mut digest = Sha256::new();
    let mut total_bytes = 0u64;
    let mut file_count = 0;
    for (name, entry) in entries {
        digest.update(name.as_bytes());
        digest.update([0]);
        digest.update([u8::from(entry.is_directory)]);
        digest.update(entry.bytes.to_le_bytes());
        digest.update(entry.sha256.as_bytes());
        if !entry.is_directory {
            file_count += 1;
            total_bytes = total_bytes.saturating_add(entry.bytes);
        }
    }
    DirectorySummary {
        file_count,
        total_bytes,
        sha256: format!("{:x}", digest.finalize()),
    }
}

pub fn compare_inventories(
    before_entries: &std::collections::BTreeMap<String, TreeEntry>,
    after_entries: &std::collections::BTreeMap<String, TreeEntry>,
    start_index: usize,
    limit: usize,
) -> Result<DirectoryComparison> {
    if !(1..=100).contains(&limit) {
        bail!("limit must be 1–100");
    }
    let before_summary = summarize_inventory(before_entries);
    let after_summary = summarize_inventory(after_entries);
    let paths: std::collections::BTreeSet<_> =
        before_entries.keys().chain(after_entries.keys()).collect();
    let mut total_differences = 0usize;
    let (mut added_entries, mut removed_entries, mut modified_entries) = (0, 0, 0);
    let mut differences = Vec::new();
    let mut next_index = None;
    for path in paths {
        let left = before_entries.get(path);
        let right = after_entries.get(path);
        if left == right {
            continue;
        }
        let index = total_differences;
        total_differences += 1;
        let change = match (left, right) {
            (None, Some(_)) => {
                added_entries += 1;
                "added"
            }
            (Some(_), None) => {
                removed_entries += 1;
                "removed"
            }
            _ => {
                modified_entries += 1;
                "modified"
            }
        };
        if index < start_index {
            continue;
        }
        if differences.len() >= limit {
            next_index.get_or_insert(index);
            continue;
        }
        differences.push(DirectoryDifference {
            index,
            path: path.clone(),
            change: change.into(),
            before_is_directory: left.map(|entry| entry.is_directory),
            before_bytes: left.map(|entry| entry.bytes),
            before_sha256: left.map(|entry| entry.sha256.clone()),
            after_is_directory: right.map(|entry| entry.is_directory),
            after_bytes: right.map(|entry| entry.bytes),
            after_sha256: right.map(|entry| entry.sha256.clone()),
        });
    }
    Ok(DirectoryComparison {
        exact_match: before_entries == after_entries,
        before: before_summary,
        after: after_summary,
        total_differences,
        added_entries,
        removed_entries,
        modified_entries,
        differences,
        next_index,
    })
}

pub(crate) fn publish_extracted_directory(
    project_root: &Path,
    staged_directory: &Path,
    destination: &Path,
    expected: &DirectorySummary,
) -> Result<DirectorySummary> {
    ensure_project_parent(
        project_root,
        destination
            .parent()
            .context("Missing project output parent")?,
    )?;
    match fs::symlink_metadata(destination) {
        Ok(_) => bail!("Project extraction destination already exists"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    fs::create_dir(destination)
        .context("Cannot reserve project extraction destination without overwrite")?;
    let result = (|| {
        copy_directory_contents(staged_directory, destination)?;
        let published = directory_summary(destination)?;
        if &published != expected {
            bail!("Published extraction differs from its validated staging tree");
        }
        Ok(published)
    })();
    if result.is_err() {
        // A collaborator may have written into the reserved directory. An empty
        // directory is safe to remove. Preserve any partial content for review.
        let _ = fs::remove_dir(destination);
    }
    result
        .context("Extraction publication failed; inspect any remaining destination before retrying")
}

fn prepare_assembled_file(
    project_root: &Path,
    staged_file: &Path,
    destination: &Path,
    expected: &crate::change_plan::Fingerprint,
) -> Result<NamedTempFile> {
    ensure_project_parent(
        project_root,
        destination
            .parent()
            .context("Missing project output parent")?,
    )?;
    match fs::symlink_metadata(destination) {
        Ok(_) => bail!("Project build destination already exists"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let staged_metadata =
        fs::symlink_metadata(staged_file).context("VPXTool assembly output is missing")?;
    if !staged_metadata.is_file() || is_reparse(&staged_metadata) {
        bail!("VPXTool assembly output must be a regular file");
    }
    let mut staged = fs::File::open(staged_file).context("VPXTool assembly output is missing")?;
    let mut temporary =
        NamedTempFile::new_in(destination.parent().context("Missing build directory")?)?;
    let mut digest = Sha256::new();
    let mut bytes = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let count = staged.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        temporary.write_all(&buffer[..count])?;
        digest.update(&buffer[..count]);
        bytes = bytes.saturating_add(count as u64);
        if bytes > expected.bytes {
            bail!("Verified candidate grew before publication");
        }
    }
    let sha256 = format!("{:x}", digest.finalize());
    if expected.bytes != bytes || expected.sha256 != sha256 {
        bail!("Verified candidate changed before publication");
    }
    temporary.as_file().sync_all()?;
    Ok(temporary)
}

pub(crate) fn publish_bytes(root: &Path, destination: &Path, bytes: &[u8]) -> Result<()> {
    let parent = destination.parent().context("Missing publication parent")?;
    ensure_project_parent(root, parent)?;
    let mut file = NamedTempFile::new_in(parent)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist_noclobber(destination)
        .map_err(|error| error.error)
        .context("Cannot publish project metadata without overwrite")?;
    Ok(())
}

pub fn require_absent(path: &Path, label: &str) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(_) => bail!("{label} already exists"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn ensure_project_parent(project_root: &Path, parent: &Path) -> Result<()> {
    let relative = parent
        .strip_prefix(project_root)
        .context("Project output parent escaped the project root")?;
    if relative.as_os_str().is_empty() {
        return Ok(());
    }
    let relative_text = relative_text(relative)?;
    let safe = safe_relative_path(&relative_text, "project output directory")?;
    let mut current = project_root.to_path_buf();
    for component in safe.components() {
        let Component::Normal(component) = component else {
            bail!("Project output directory must remain within the project root");
        };
        current.push(component);
        match fs::symlink_metadata(&current) {
            Ok(metadata) if is_reparse(&metadata) || !metadata.is_dir() => {
                bail!("Project output path contains a link or non-directory")
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if let Err(error) = fs::create_dir(&current) {
                    let concurrently_created = error.kind() == std::io::ErrorKind::AlreadyExists
                        && fs::symlink_metadata(&current)
                            .is_ok_and(|metadata| metadata.is_dir() && !is_reparse(&metadata));
                    if !concurrently_created {
                        return Err(error).context("Cannot create project output directory");
                    }
                }
            }
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

fn copy_directory_contents(source: &Path, destination: &Path) -> Result<()> {
    let mut count = 0usize;
    let mut total = 0u64;
    for entry in WalkDir::new(source).follow_links(false).sort_by_file_name() {
        let entry = entry.context("Cannot inspect staged extraction tree")?;
        if entry.path() == source {
            continue;
        }
        count += 1;
        if count > MAX_PROJECT_ENTRIES {
            bail!("Staged extraction exceeds the project entry limit");
        }
        let metadata = fs::symlink_metadata(entry.path())?;
        if is_reparse(&metadata) {
            bail!("Staged extraction contains a link or reparse point");
        }
        let relative = entry.path().strip_prefix(source)?;
        let relative = relative_text(relative)?;
        let relative = safe_relative_path(&relative, "extracted path")?;
        let target = destination.join(relative);
        if entry.file_type().is_dir() {
            fs::create_dir(&target)?;
        } else if entry.file_type().is_file() {
            let mut input = fs::File::open(entry.path())?.take(MAX_TREE_BYTES - total + 1);
            let mut output = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(target)?;
            total += std::io::copy(&mut input, &mut output)?;
            if total > MAX_TREE_BYTES {
                bail!("Project copy exceeds the byte limit");
            }
            output.set_permissions(metadata.permissions())?;
        } else {
            bail!("Staged extraction contains an unsupported filesystem entry");
        }
    }
    Ok(())
}

pub(crate) fn directory_inventory(
    path: &Path,
) -> Result<std::collections::BTreeMap<String, TreeEntry>> {
    let metadata = fs::symlink_metadata(path).context("Project source directory is missing")?;
    if !metadata.is_dir() || is_reparse(&metadata) {
        bail!("Expected a regular project directory without links");
    }
    let mut entries = std::collections::BTreeMap::new();
    let mut total = 0u64;
    for entry in WalkDir::new(path).follow_links(false).sort_by_file_name() {
        let entry = entry.context("Cannot inspect project directory")?;
        if entry.path() == path {
            continue;
        }
        if entries.len() >= MAX_PROJECT_ENTRIES {
            bail!("Project directory exceeds the file entry limit");
        }
        let metadata = fs::symlink_metadata(entry.path())?;
        if is_reparse(&metadata) {
            bail!("Project directory contains a link or unsupported filesystem entry");
        }
        let relative = entry.path().strip_prefix(path)?;
        let name = relative_text(relative)?;
        safe_relative_path(&name, "project file path")?;
        if entry.file_type().is_dir() {
            entries.insert(
                name,
                TreeEntry {
                    is_directory: true,
                    bytes: 0,
                    sha256: String::new(),
                },
            );
            continue;
        }
        if !metadata.is_file() {
            bail!("Project directory contains an unsupported filesystem entry");
        }
        let mut file = fs::File::open(entry.path())?;
        let mut digest = Sha256::new();
        let mut bytes = 0u64;
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let count = file.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            digest.update(&buffer[..count]);
            bytes = bytes.saturating_add(count as u64);
            total = total.saturating_add(count as u64);
            if total > MAX_TREE_BYTES {
                bail!("Project tree exceeds the byte limit");
            }
        }
        entries.insert(
            name,
            TreeEntry {
                is_directory: false,
                bytes,
                sha256: format!("{:x}", digest.finalize()),
            },
        );
    }
    if !entries.values().any(|entry| !entry.is_directory) {
        bail!("Project directory contains no files");
    }
    Ok(entries)
}

fn canonical_directory(path: &Path, name: &str) -> Result<PathBuf> {
    let path = dunce::canonicalize(path).with_context(|| format!("Cannot resolve {name}"))?;
    if !path.is_dir() {
        bail!("{name} must be a directory");
    }
    Ok(path)
}

pub(crate) fn ensure_disjoint_roots(root: &Path, other_name: &str, other: &Path) -> Result<()> {
    if root.starts_with(other) || other.starts_with(root) {
        bail!("VPX_PROJECTS_ROOT must be separate from {other_name}");
    }
    Ok(())
}

fn read_manifest(project_path: &Path) -> Result<ProjectManifest> {
    Ok(read_manifest_snapshot(project_path)?.0)
}

pub(crate) fn read_manifest_snapshot(project_path: &Path) -> Result<(ProjectManifest, String)> {
    let contents = read_regular(&project_path.join(MANIFEST_FILE), MAX_MANIFEST_BYTES)
        .context("Project manifest is missing or unreadable")?;
    let sha256 = crate::change_plan::sha(&contents);
    let contents = String::from_utf8(contents).context("Project manifest is not readable UTF-8")?;
    let manifest: ProjectManifest =
        toml::from_str(&contents).context("Project manifest is invalid TOML")?;
    validate_manifest(&manifest)?;
    Ok((manifest, sha256))
}

pub(crate) fn read_regular(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || is_reparse(&metadata) || metadata.len() > limit {
        bail!("Expected a bounded regular file without links");
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 != metadata.len() {
        bail!("File size changed during inspection");
    }
    Ok(bytes)
}

pub fn stage_source(source: &Path, staged: &Path) -> Result<DirectorySummary> {
    let expected = validated_source(source)?;
    fs::create_dir(staged)?;
    copy_directory_contents(source, staged)?;
    if validated_source(staged)? != expected {
        bail!("Project source changed during staging");
    }
    Ok(expected)
}

pub fn verify_script_bytes(table: &Path, source: &Path) -> Result<()> {
    let code = crate::script_sources::embedded_code(table)?;
    if read_regular(&source.join("script.vbs"), code.len() as u64)? != code {
        bail!("Embedded CODE differs from expanded script.vbs");
    }
    Ok(())
}

pub fn validated_source(path: &Path) -> Result<DirectorySummary> {
    let entries = directory_inventory(path)?;
    if entries
        .get("script.vbs")
        .is_none_or(|entry| entry.is_directory)
    {
        bail!("Missing required expanded script.vbs");
    }
    let version = read_regular(&path.join("version.txt"), 32)?;
    if !entries
        .get("version.txt")
        .is_some_and(|entry| entry.sha256 == crate::change_plan::sha(&version))
    {
        bail!("Source version changed during validation");
    }
    std::str::from_utf8(&version)?
        .trim()
        .parse::<u32>()
        .context("Invalid version.txt")?;
    let mut required = ["gamedata.json", "gameitems.json", "info.json"]
        .into_iter()
        .collect::<std::collections::BTreeSet<_>>();
    for (name, entry) in &entries {
        if ["images.json", "sounds.json", "fonts.json", "gameitems.json"]
            .iter()
            .any(|&index| name != index && name.eq_ignore_ascii_case(index))
        {
            bail!("Expanded index filenames must use canonical lowercase spelling");
        }
        if entry.is_directory || !name.ends_with(".json") {
            continue;
        }
        let bytes = read_regular(&path.join(name), 16 * 1024 * 1024)?;
        let json: serde_json::Value =
            serde_json::from_slice(&bytes).with_context(|| format!("Invalid JSON: {name}"))?;
        if crate::change_plan::sha(&bytes) != entry.sha256 {
            bail!("Source metadata changed during validation");
        }
        match name.as_str() {
            "gamedata.json" | "info.json" if !json.is_object() => {
                bail!("Expected an object: {name}")
            }
            "gameitems.json" | "images.json" | "sounds.json" | "fonts.json" => {
                let rows = json
                    .as_array()
                    .with_context(|| format!("Expected an array: {name}"))?;
                for row in rows {
                    let field = if name == "gameitems.json" {
                        row.get("file_name")
                    } else {
                        row.get("name_dedup")
                            .filter(|v| !v.is_null())
                            .or_else(|| row.get("name"))
                    };
                    if let Some(field) = field {
                        let value = field.as_str().context("Expected an index filename")?;
                        if !value.is_empty() {
                            let file = safe_relative_path(value, "expanded index filename")?;
                            if file.components().count() != 1 || value.contains('/') {
                                bail!("Expanded index filename must be a single path component");
                            }
                        }
                    }
                    // The expanded reader builds filenames using the last
                    // dot-separated component of image and font paths.
                    if name != "gameitems.json"
                        && let Some(stored_path) =
                            row.get("path").and_then(serde_json::Value::as_str)
                    {
                        let tail = stored_path.rsplit('.').next().unwrap_or_default();
                        if !matches!(name.as_str(), "sounds.json")
                            && tail.contains(['/', '\\', ':'])
                        {
                            bail!("Expanded image or font extension contains a path separator");
                        }
                    }
                }
            }
            _ => {}
        }
        required.remove(name.as_str());
    }
    if let Some(missing) = required.first() {
        bail!("Required expanded metadata is missing: {missing}");
    }
    Ok(summarize_inventory(&entries))
}

fn validate_manifest(manifest: &ProjectManifest) -> Result<()> {
    if manifest.project.schema_version != 1 {
        bail!("Unsupported project manifest schema version");
    }
    if manifest.project.name.trim().is_empty()
        || manifest.project.name.len() > 128
        || manifest.project.name.chars().any(char::is_control)
        || manifest.project.version.trim().is_empty()
        || manifest.project.version.len() > 64
        || manifest.project.version.chars().any(char::is_control)
    {
        bail!("Project name or version is invalid");
    }
    if manifest.source.format != "vpxtool" {
        bail!("Unsupported project source format");
    }
    if manifest.toolchain.vpxtool.trim().is_empty()
        || manifest.toolchain.vpxtool.len() > 64
        || manifest.toolchain.vpxtool.chars().any(char::is_control)
        || manifest.toolchain.vpx_target.trim().is_empty()
        || manifest.toolchain.vpx_target.len() > 32
        || manifest.toolchain.vpx_target.chars().any(char::is_control)
    {
        bail!("Project toolchain versions must not be empty");
    }
    if manifest.safety.allow_source_overwrite || !manifest.safety.require_backup {
        bail!("Project manifests cannot relax host write and backup policy");
    }

    let source = safe_relative_path(&manifest.source.directory, "source directory")?;
    let build = safe_relative_path(&manifest.build.directory, "build directory")?;
    if paths_overlap(&source, &build) {
        bail!("Project source and build directories must be separate");
    }
    let filename = safe_relative_path(&manifest.build.filename, "build filename")?;
    if filename.components().count() != 1
        || !filename
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("vpx"))
    {
        bail!("Build filename must be a single .vpx filename");
    }
    Ok(())
}

fn validate_declared_directories(project_path: &Path, manifest: &ProjectManifest) -> Result<()> {
    for directory in [&manifest.source.directory, &manifest.build.directory] {
        let mut current = project_path.to_path_buf();
        let relative = safe_relative_path(directory, "project directory")?;
        for component in relative.components() {
            let Component::Normal(component) = component else {
                bail!("Project directories must remain within the project root");
            };
            current.push(component);
            match fs::symlink_metadata(&current) {
                Ok(metadata) if is_reparse(&metadata) => {
                    bail!("Project directories through symlinks or reparse points are refused")
                }
                Ok(metadata) if !metadata.is_dir() => {
                    bail!("Project source and build paths must be directories")
                }
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
                Err(error) => return Err(error.into()),
            }
        }
    }
    let output = project_path
        .join(&manifest.build.directory)
        .join(&manifest.build.filename);
    match fs::symlink_metadata(output) {
        Ok(metadata) if is_reparse(&metadata) => {
            bail!("Project build output cannot be a symlink or reparse point")
        }
        Ok(metadata) if !metadata.file_type().is_file() => {
            bail!("Existing project build output must be a regular file")
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

pub(crate) fn safe_relative_path(input: &str, description: &str) -> Result<PathBuf> {
    let path = Path::new(input);
    if input.is_empty()
        || input.chars().any(char::is_control)
        || input.len() > 1024
        || input.split('/').any(|part| matches!(part, "" | "." | ".."))
        || input.contains(['\\', ':', '*', '?', '[', ']', '<', '>', '|', '"'])
        || path.is_absolute()
        || path.components().any(|component| match component {
            Component::Normal(part) => part
                .to_str()
                .is_none_or(|part| is_unsafe_windows_component(part)),
            _ => true,
        })
    {
        bail!("{description} must be a safe relative path using forward slashes");
    }
    Ok(path.to_path_buf())
}

fn is_unsafe_windows_component(component: &str) -> bool {
    if component.eq_ignore_ascii_case(".git") || component.ends_with([' ', '.']) {
        return true;
    }
    let stem = component
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || (stem.len() == 4
        && (stem.starts_with("COM") || stem.starts_with("LPT"))
        && matches!(stem.as_bytes()[3], b'1'..=b'9'))
}

fn paths_overlap(left: &Path, right: &Path) -> bool {
    let left = normalized_components(left);
    let right = normalized_components(right);
    left.starts_with(&right) || right.starts_with(&left)
}

fn normalized_components(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|component| match component {
            Component::Normal(part) => {
                #[cfg(windows)]
                {
                    Some(part.to_string_lossy().to_lowercase())
                }
                #[cfg(not(windows))]
                {
                    Some(part.to_string_lossy().into_owned())
                }
            }
            _ => None,
        })
        .collect()
}

pub(crate) fn relative_text(path: &Path) -> Result<String> {
    #[cfg(not(windows))]
    if path.as_os_str().as_encoded_bytes().contains(&b'\\') {
        bail!("Backslashes in project filenames cannot be normalized unambiguously");
    }
    path.to_str()
        .map(|path| path.replace('\\', "/"))
        .context("Project path is not valid Unicode")
}

pub(crate) fn is_reparse(metadata: &fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const MANIFEST: &str = r#"
[project]
name = "Example Table"
version = "1.0.0"
schema_version = 1

[source]
directory = "src/table"
format = "vpxtool"

[build]
directory = "build"
filename = "Example Table.vpx"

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
"#;

    #[test]
    fn accepts_manifest_and_rejects_unsafe_layouts() -> Result<()> {
        let manifest: ProjectManifest = toml::from_str(MANIFEST)?;
        validate_manifest(&manifest)?;

        assert!(safe_relative_path("nested/.GiT/objects", "project path").is_err());
        let traversal = MANIFEST.replace("src/table", "../outside");
        let manifest: ProjectManifest = toml::from_str(&traversal)?;
        assert!(validate_manifest(&manifest).is_err());

        let overlap = MANIFEST.replace("directory = \"build\"", "directory = \"src/table/build\"");
        let manifest: ProjectManifest = toml::from_str(&overlap)?;
        assert!(validate_manifest(&manifest).is_err());

        let unsupported = MANIFEST.replace("schema_version = 1", "schema_version = 2");
        let manifest: ProjectManifest = toml::from_str(&unsupported)?;
        assert!(validate_manifest(&manifest).is_err());

        let unsafe_policy = MANIFEST.replace(
            "allow_source_overwrite = false",
            "allow_source_overwrite = true",
        );
        let manifest: ProjectManifest = toml::from_str(&unsafe_policy)?;
        assert!(validate_manifest(&manifest).is_err());
        assert!(safe_relative_path("build/NUL.vpx", "path").is_err());
        assert!(safe_relative_path("build/output.", "path").is_err());
        Ok(())
    }

    #[test]
    fn discovers_valid_and_reports_invalid_projects() -> Result<()> {
        let root = tempfile::tempdir()?;
        let project = root.path().join("valid");
        fs::create_dir_all(&project)?;
        fs::write(project.join(MANIFEST_FILE), MANIFEST)?;
        let invalid = root.path().join("invalid");
        fs::create_dir_all(&invalid)?;
        fs::write(
            invalid.join(MANIFEST_FILE),
            MANIFEST.replace("src/table", "../outside"),
        )?;

        let workspace = ProjectWorkspace {
            root: dunce::canonicalize(root.path())?,
        };
        let list = workspace.discover(3, 10)?;
        assert_eq!(list.projects.len(), 1);
        assert_eq!(list.projects[0].path, "valid");
        assert_eq!(list.invalid_projects.len(), 1);
        assert_eq!(list.invalid_projects[0].code, "PROJECT_MANIFEST_INVALID");
        assert!(workspace.open("../outside").is_err());
        Ok(())
    }

    #[test]
    fn project_check_reports_missing_artifacts_as_incomplete() -> Result<()> {
        let root = tempfile::tempdir()?;
        let project = root.path().join("valid");
        fs::create_dir_all(project.join("build"))?;
        fs::write(project.join(MANIFEST_FILE), MANIFEST)?;
        let workspace = ProjectWorkspace {
            root: dunce::canonicalize(root.path())?,
        };

        let report = workspace.check("valid", None)?;
        let repeat = workspace.check("valid", None)?;
        assert_eq!(report.schema_version, 2);
        assert_eq!(report.status, "incomplete");
        assert!(report.source.is_none());
        assert!(matches!(report.lifecycle, ProjectLifecycle::Initialized));
        assert!(report.build.is_none());
        assert!(
            report
                .checks
                .iter()
                .any(|check| check.code == "build_missing")
        );
        assert_eq!(report.markdown, repeat.markdown);
        assert!(report.markdown.contains("Runtime tested: no"));
        Ok(())
    }

    #[test]
    fn project_check_reports_native_build_and_static_coverage() -> Result<()> {
        let root = tempfile::tempdir()?;
        let project = root.path().join("valid");
        fs::create_dir_all(project.join("src/table"))?;
        fs::create_dir_all(project.join("build"))?;
        fs::write(project.join(MANIFEST_FILE), MANIFEST)?;
        fs::write(project.join("src/table/source.bin"), b"source")?;
        let table_path = project.join("build/Example Table.vpx");
        vpin::vpx::new_minimal_vpx(&table_path)?;
        let before = crate::change_plan::fingerprint(&table_path)?;
        let workspace = ProjectWorkspace {
            root: dunce::canonicalize(root.path())?,
        };

        let report = workspace.check("valid", None)?;
        let build = report.build.as_ref().unwrap();
        assert_eq!(report.status, "failed");
        assert!(report.provenance.issues.contains(&"provenance_missing"));
        assert_eq!(build.fingerprint, before);
        assert!(build.mac_verified);
        assert!(build.vpx_format_version.is_some());
        assert!(build.references.as_ref().unwrap().summary_complete);
        assert!(!build.references.as_ref().unwrap().edge_details_included);
        assert!(build.script_findings.as_ref().unwrap().summary_complete);
        assert!(
            !build
                .script_findings
                .as_ref()
                .unwrap()
                .finding_details_included
        );
        assert!(report.markdown.contains("Runtime tested: no"));
        assert_eq!(crate::change_plan::fingerprint(&table_path)?, before);
        Ok(())
    }

    #[test]
    fn project_check_returns_failed_report_for_invalid_build() -> Result<()> {
        let root = tempfile::tempdir()?;
        let project = root.path().join("valid");
        fs::create_dir_all(project.join("src/table"))?;
        fs::create_dir_all(project.join("build"))?;
        fs::write(project.join(MANIFEST_FILE), MANIFEST)?;
        fs::write(project.join("src/table/source.bin"), b"source")?;
        fs::write(project.join("build/Example Table.vpx"), b"not a VPX table")?;
        let workspace = ProjectWorkspace {
            root: dunce::canonicalize(root.path())?,
        };

        let report = workspace.check("valid", None)?;
        assert_eq!(report.status, "failed");
        assert!(
            report
                .checks
                .iter()
                .any(|check| { check.code == "build_parse_failed" && check.status == "error" })
        );
        assert!(
            report
                .checks
                .iter()
                .any(|check| { check.code == "build_mac" && check.status == "error" })
        );
        assert!(report.markdown.contains("build_parse_failed"));
        assert!(!report.markdown.contains("not a VPX table"));
        Ok(())
    }

    #[test]
    fn publishes_extracted_tree_only_to_an_absent_destination() -> Result<()> {
        let project = tempfile::tempdir()?;
        let staged = tempfile::tempdir()?;
        fs::create_dir_all(staged.path().join("Images"))?;
        fs::write(staged.path().join("Images").join("playfield.png"), b"image")?;
        let destination = project.path().join("src").join("table");

        let summary = publish_extracted_directory(
            project.path(),
            staged.path(),
            &destination,
            &directory_summary(staged.path())?,
        )?;
        assert_eq!(summary.file_count, 1);
        assert_eq!(summary.total_bytes, 5);
        assert_eq!(
            fs::read(destination.join("Images").join("playfield.png"))?,
            b"image"
        );

        fs::write(destination.join("keep.txt"), b"keep")?;
        assert!(
            publish_extracted_directory(project.path(), staged.path(), &destination, &summary)
                .is_err()
        );
        assert_eq!(fs::read(destination.join("keep.txt"))?, b"keep");
        Ok(())
    }

    #[test]
    fn publishes_assembled_file_without_overwrite() -> Result<()> {
        let project = tempfile::tempdir()?;
        let staging = tempfile::tempdir()?;
        let candidate = staging.path().join("candidate.vpx");
        fs::write(&candidate, b"verified VPX bytes")?;
        let destination = project.path().join("build").join("Example.vpx");

        let fingerprint = crate::change_plan::fingerprint(&candidate)?;
        let pending =
            prepare_assembled_file(project.path(), &candidate, &destination, &fingerprint)?;
        pending.persist_noclobber(&destination)?;
        assert_eq!(fingerprint.bytes, 18);
        assert_eq!(
            fingerprint.sha256,
            crate::change_plan::sha(b"verified VPX bytes")
        );
        assert_eq!(fs::read(&destination)?, b"verified VPX bytes");

        assert!(
            prepare_assembled_file(project.path(), &candidate, &destination, &fingerprint).is_err()
        );
        assert_eq!(fs::read(destination)?, b"verified VPX bytes");
        Ok(())
    }

    #[test]
    fn extraction_copy_preserves_content_created_in_a_reserved_destination() -> Result<()> {
        let stage = tempfile::tempdir()?;
        let reserved = tempfile::tempdir()?;
        fs::write(stage.path().join("same.txt"), b"staged")?;
        let existing = reserved.path().join("same.txt");
        fs::write(&existing, b"existing content")?;
        assert!(copy_directory_contents(stage.path(), reserved.path()).is_err());
        assert_eq!(fs::read(existing)?, b"existing content");
        Ok(())
    }

    #[test]
    fn initialization_is_no_clobber_and_leaves_extraction_destination_absent() -> Result<()> {
        let root = tempfile::tempdir()?;
        let workspace = ProjectWorkspace {
            root: dunce::canonicalize(root.path())?,
        };
        let project = workspace.root.join("new");
        fs::create_dir(&project)?;
        fs::write(project.join("README.md"), "keep")?;
        workspace.init("new", "Example".into(), "1.0".into(), None)?;
        assert!(!project.join("src/table").exists());
        assert_eq!(fs::read_to_string(project.join("README.md"))?, "keep");
        assert!(
            workspace
                .init("new", "Other".into(), "1.0".into(), None)
                .is_err()
        );
        assert_eq!(workspace.open("new")?.manifest.project.name, "Example");
        assert!(
            workspace
                .init("../outside", "Example".into(), "1.0".into(), None)
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn extraction_cancellation_and_exact_script_validation() -> Result<()> {
        let root = tempfile::tempdir()?;
        let workspace = ProjectWorkspace {
            root: dunce::canonicalize(root.path())?,
        };
        workspace.init("new", "Generated".into(), "1".into(), None)?;
        let (layout, _, manifest_sha256) = workspace.snapshot("new")?;
        let base = root.path().join("original.vpx");
        vpin::vpx::new_minimal_vpx(&base)?;
        let mut table = vpin::vpx::read(&base)?;
        table.gamedata.code = b"' caf\xe9\r\n".as_slice().into();
        vpin::vpx::write(&base, &table)?;
        let staged = tempfile::tempdir()?;
        vpin::vpx::expanded::write(&table, &staged, &Default::default())?;
        verify_script_bytes(&base, staged.path())?;
        let error = workspace
            .publish_extraction(
                &layout,
                staged.path(),
                &manifest_sha256,
                crate::change_plan::fingerprint(&base)?,
                VPXTOOL_PINNED_VERSION.into(),
                || bail!("cancelled"),
            )
            .unwrap_err();
        assert_eq!(error.to_string(), "cancelled");
        assert!(!layout.source_directory.exists());
        assert!(!layout.root.join(EXTRACTION_RECEIPT_FILE).exists());
        fs::write(staged.path().join("script.vbs"), "' café\r\n")?;
        assert!(verify_script_bytes(&base, staged.path()).is_err());
        let index = staged.path().join("images.json");
        if index.exists() {
            fs::remove_file(index)?;
        }
        fs::write(staged.path().join("Images.JSON"), b"[]")?;
        assert!(validated_source(staged.path()).is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn backslash_filenames_do_not_alias_nested_paths() -> Result<()> {
        let root = tempfile::tempdir()?;
        fs::create_dir(root.path().join("dir"))?;
        fs::write(root.path().join("dir/file"), b"one")?;
        fs::write(root.path().join(r"dir\file"), b"two")?;
        assert!(directory_summary(root.path()).is_err());
        Ok(())
    }

    #[test]
    fn build_publication_rechecks_snapshot_and_preserves_existing_receipt() -> Result<()> {
        use crate::project_provenance::{StructuralVerification, ToolIdentity};

        let root = tempfile::tempdir()?;
        let workspace = ProjectWorkspace {
            root: dunce::canonicalize(root.path())?,
        };
        workspace.init("new", "Generated".into(), "1".into(), None)?;
        let (layout, manifest, manifest_sha256) = workspace.snapshot("new")?;
        fs::create_dir_all(&layout.source_directory)?;
        let candidate = root.path().join("generated.vpx");
        vpin::vpx::new_minimal_vpx(&candidate)?;
        let table = vpin::vpx::read(&candidate)?;
        vpin::vpx::expanded::write(&table, &layout.source_directory, &Default::default())?;
        let staged = root.path().join("staged");
        let source = stage_source(&layout.source_directory, &staged)?;
        let output = crate::change_plan::fingerprint(&candidate)?;
        let embedded_script_sha256 =
            crate::change_plan::fingerprint(&layout.source_directory.join("script.vbs"))?.sha256;
        let evidence = || BuildEvidence {
            project_name: manifest.project.name.clone(),
            project_version: manifest.project.version.clone(),
            vpx_target: manifest.toolchain.vpx_target.clone(),
            git_revision: None,
            repository_sha: None,
            project_path: "Generated".into(),
            manifest_sha256: manifest_sha256.clone(),
            source: source.clone(),
            embedded_script_sha256: embedded_script_sha256.clone(),
            output_path: "build/Generated.vpx".into(),
            output: output.clone(),
            toolchain: ToolIdentity {
                vpxtool_version: VPXTOOL_PINNED_VERSION.into(),
                vpxtool: output.clone(),
                vpx_mcp_version: env!("CARGO_PKG_VERSION").into(),
                vpx_mcp: output.clone(),
            },
            verification: StructuralVerification {
                native_vpx_format: table.version.u32(),
                native_gamedata_parsed: true,
                native_mac_verified: true,
                vpxtool_verified_output_sha256: output.sha256.clone(),
            },
            runtime_tested: false,
        };
        let game = layout.source_directory.join("gamedata.json");
        let original = fs::read(&game)?;
        let prepared = workspace.prepare_build(&layout, &candidate, evidence())?;
        fs::write(&game, b"{bad")?;
        let error = prepared.publish(|| Ok(())).unwrap_err();
        assert!(error.to_string().contains("changed during assembly"));
        let receipt = project_provenance::receipt_path(&layout);
        let build_dir = layout.build_output.parent().unwrap();
        assert_eq!(fs::read_dir(build_dir)?.count(), 0);
        assert!(!layout.build_output.exists() && !receipt.exists());
        assert_eq!(fs::read(staged.join("gamedata.json"))?, original);
        fs::write(&game, original)?;
        fs::write(&receipt, b"existing local evidence")?;
        assert!(
            workspace
                .prepare_build(&layout, &candidate, evidence())
                .is_err()
        );
        assert!(!layout.build_output.exists());
        assert_eq!(fs::read(&receipt)?, b"existing local evidence");
        fs::remove_file(&receipt)?;
        let pending = workspace.prepare_build(&layout, &candidate, evidence())?;
        drop(pending);
        assert!(!layout.build_output.exists() && !receipt.exists());
        assert_eq!(fs::read_dir(build_dir)?.count(), 0);
        let pending = workspace.prepare_build(&layout, &candidate, evidence())?;
        fs::write(pending.pending.path(), b"changed after preparation")?;
        assert!(pending.publish(|| Ok(())).is_err());
        let pending = workspace.prepare_build(&layout, &candidate, evidence())?;
        assert!(pending.publish(|| bail!("cancelled")).is_err());
        assert!(!layout.build_output.exists() && !receipt.exists());
        let first = workspace.prepare_build(&layout, &candidate, evidence())?;
        let second = workspace.prepare_build(&layout, &candidate, evidence())?;
        first.publish(|| Ok(()))?;
        assert!(second.publish(|| Ok(())).is_err());
        assert_eq!(fs::read_dir(build_dir)?.count(), 2);
        let current_tools = evidence().toolchain;
        assert_eq!(
            workspace.check("new", Some(&current_tools))?.status,
            "passed"
        );
        let mut changed_tools = current_tools;
        changed_tools.vpxtool.sha256 = "a".repeat(64);
        let changed = workspace.check("new", Some(&changed_tools))?;
        assert!(changed.provenance.issues.contains(&"toolchain_changed"));
        assert_eq!(changed.status, "failed");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn refuses_links_in_staged_extraction_before_publication() -> Result<()> {
        use std::os::unix::fs::symlink;

        let project = tempfile::tempdir()?;
        let staged = tempfile::tempdir()?;
        let outside = tempfile::tempdir()?;
        fs::write(outside.path().join("outside.bin"), b"outside")?;
        symlink(
            outside.path().join("outside.bin"),
            staged.path().join("linked.bin"),
        )?;
        let destination = project.path().join("src").join("table");

        let expected = DirectorySummary {
            file_count: 1,
            total_bytes: 7,
            sha256: "0".repeat(64),
        };
        assert!(
            publish_extracted_directory(project.path(), staged.path(), &destination, &expected)
                .is_err()
        );
        assert!(!destination.exists());
        Ok(())
    }

    #[test]
    fn directory_summary_is_deterministic_and_tracks_file_content() -> Result<()> {
        let left = tempfile::tempdir()?;
        let right = tempfile::tempdir()?;
        fs::create_dir(left.path().join("assets"))?;
        fs::create_dir(right.path().join("assets"))?;
        fs::write(left.path().join("assets").join("image.png"), b"before")?;
        fs::write(right.path().join("assets").join("image.png"), b"before")?;
        let left_summary = directory_summary(left.path())?;
        let right_summary = directory_summary(right.path())?;
        assert_eq!(left_summary.sha256, right_summary.sha256);
        fs::write(right.path().join("assets").join("image.png"), b"after")?;
        assert_ne!(left_summary.sha256, directory_summary(right.path())?.sha256);
        Ok(())
    }

    #[test]
    fn directory_comparison_retains_additions_removals_and_modifications() -> Result<()> {
        let before = tempfile::tempdir()?;
        let after = tempfile::tempdir()?;
        fs::write(before.path().join("same.bin"), b"before")?;
        fs::write(before.path().join("removed.bin"), b"gone")?;
        fs::write(after.path().join("same.bin"), b"after")?;
        fs::write(after.path().join("added.bin"), b"new")?;
        fs::create_dir(after.path().join("empty"))?;

        let comparison = compare_inventories(
            &directory_inventory(before.path())?,
            &directory_inventory(after.path())?,
            0,
            100,
        )?;
        assert!(!comparison.exact_match);
        assert_eq!(comparison.total_differences, 4);
        let empty = comparison
            .differences
            .iter()
            .find(|difference| difference.path == "empty")
            .unwrap();
        assert_eq!(empty.after_is_directory, Some(true));
        assert_eq!(
            comparison
                .differences
                .iter()
                .map(|difference| difference.change.as_str())
                .collect::<std::collections::BTreeSet<_>>(),
            ["added", "modified", "removed"].into_iter().collect()
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn rejects_project_directory_and_manifest_symlinks() -> Result<()> {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir()?;
        let outside = tempfile::tempdir()?;
        fs::write(outside.path().join(MANIFEST_FILE), MANIFEST)?;
        symlink(outside.path(), root.path().join("linked-project"))?;
        let project = root.path().join("linked-manifest");
        fs::create_dir(&project)?;
        symlink(
            outside.path().join(MANIFEST_FILE),
            project.join(MANIFEST_FILE),
        )?;
        let workspace = ProjectWorkspace {
            root: dunce::canonicalize(root.path())?,
        };
        assert!(workspace.open("linked-project").is_err());
        assert!(workspace.open("linked-manifest").is_err());
        assert!(workspace.discover(3, 10)?.projects.is_empty());

        let linked_source = root.path().join("linked-source");
        fs::create_dir_all(&linked_source)?;
        fs::write(linked_source.join(MANIFEST_FILE), MANIFEST)?;
        let external_source = outside.path().join("source");
        fs::create_dir(&external_source)?;
        symlink(&external_source, linked_source.join("src"))?;
        assert!(workspace.open("linked-source").is_err());
        Ok(())
    }
}
