//! Local evidence for one assembly. Receipts are content checks, not signatures.

use crate::{
    change_plan::{Fingerprint, fingerprint, sha},
    project::{
        DirectorySummary, ProjectBuildSummary, ProjectLayout, ProjectManifest, read_regular,
    },
};
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Component, Path, PathBuf},
};

pub const MAX_RECEIPT_BYTES: u64 = 32 * 1024;
pub const RECEIPT_PRODUCER: &str = "vpx-mcp";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToolIdentity {
    pub vpxtool_version: String,
    pub vpxtool: Fingerprint,
    pub vpx_mcp_version: String,
    pub vpx_mcp: Fingerprint,
}

impl ToolIdentity {
    pub fn capture(executable: &Path, vpxtool_version: String) -> Result<Self> {
        Ok(Self {
            vpxtool_version,
            vpxtool: fingerprint(executable)?,
            vpx_mcp_version: env!("CARGO_PKG_VERSION").into(),
            vpx_mcp: fingerprint(&std::env::current_exe()?)?,
        })
    }
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BuildEvidence {
    pub project_name: String,
    pub project_version: String,
    pub vpx_target: String,
    pub git_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository_sha: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub project_path: String,
    pub manifest_sha256: String,
    pub source: DirectorySummary,
    pub embedded_script_sha256: String,
    pub output_path: String,
    pub output: Fingerprint,
    pub toolchain: ToolIdentity,
    pub verification: StructuralVerification,
    pub runtime_tested: bool,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StructuralVerification {
    pub native_vpx_format: u32,
    pub native_gamedata_parsed: bool,
    pub native_mac_verified: bool,
    pub vpxtool_verified_output_sha256: String,
}

#[derive(Deserialize)]
struct VerifyResult {
    valid: bool,
    sha256: String,
}

impl StructuralVerification {
    pub fn verify(path: &Path, stdout: &str, expected: &Fingerprint) -> Result<Self> {
        let [report]: [VerifyResult; 1] =
            serde_json::from_str(stdout).context("Unexpected VPXTool verify report")?;
        if !report.valid || report.sha256 != expected.sha256 {
            bail!("VPXTool verification did not confirm the candidate digest");
        }
        crate::apply_plan::require_mac(path)?;
        let mut table = vpin::vpx::open(path)?;
        table.read_gamedata()?;
        let native_vpx_format = table.read_version()?.u32();
        if fingerprint(path)? != *expected {
            bail!("Candidate changed during structural verification");
        }
        Ok(Self {
            native_vpx_format,
            native_gamedata_parsed: true,
            native_mac_verified: true,
            vpxtool_verified_output_sha256: report.sha256,
        })
    }
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BuildReceipt {
    pub schema_version: u32,
    pub producer: String,
    pub evidence: BuildEvidence,
    pub evidence_sha256: String,
}

impl BuildReceipt {
    pub fn new(evidence: BuildEvidence) -> Result<Self> {
        Ok(Self {
            schema_version: 2,
            producer: RECEIPT_PRODUCER.into(),
            evidence_sha256: sha(&serde_json::to_vec(&evidence)?),
            evidence,
        })
    }

    fn parse(bytes: &[u8]) -> Result<Self> {
        let value: serde_json::Value = serde_json::from_slice(bytes)?;
        let schema_version = value
            .get("schema_version")
            .and_then(serde_json::Value::as_u64);
        let has_mcp_v1 = value.get("evidence").is_some() && value.get("evidence_sha256").is_some();
        let has_python_v1 = value.get("inputs").is_some()
            || value.get("git_commit").is_some()
            || value.get("output_sha256").is_some();
        match (schema_version, has_mcp_v1, has_python_v1) {
            (Some(1), true, false) => bail!("LEGACY_MCP_V1"),
            (Some(1), false, true) => bail!("LEGACY_PYTHON_V1"),
            (_, true, true) => bail!("RECEIPT_AMBIGUOUS"),
            _ => {}
        }
        let receipt: Self = serde_json::from_slice(bytes)?;
        let evidence = &receipt.evidence;
        if receipt.schema_version != 2
            || receipt.producer != RECEIPT_PRODUCER
            || receipt.evidence_sha256 != sha(&serde_json::to_vec(evidence)?)
            || evidence.runtime_tested
            || !is_sha256(&evidence.manifest_sha256)
            || !is_sha256(&evidence.source.sha256)
            || !is_sha256(&evidence.embedded_script_sha256)
            || evidence.source.file_count == 0
            || [
                &evidence.output,
                &evidence.toolchain.vpxtool,
                &evidence.toolchain.vpx_mcp,
            ]
            .iter()
            .any(|entry| entry.schema_version != 1 || entry.bytes == 0 || !is_sha256(&entry.sha256))
            || evidence
                .git_revision
                .as_deref()
                .is_some_and(|revision| !is_git_revision(revision))
            || evidence
                .repository_sha
                .as_deref()
                .is_some_and(|revision| revision.len() != 40 || !is_git_revision(revision))
            || (!evidence.project_path.is_empty()
                && crate::project::safe_relative_path(
                    &evidence.project_path,
                    "Build receipt project path",
                )
                .is_err())
        {
            bail!("Invalid build provenance evidence");
        }
        Ok(receipt)
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ReceiptReport {
    pub status: &'static str,
    pub issues: Vec<&'static str>,
    pub receipt_sha256: Option<String>,
    pub receipt: Option<BuildReceipt>,
}

pub fn receipt_path(layout: &ProjectLayout) -> PathBuf {
    layout.build_output.with_file_name("provenance.json")
}

pub fn verify(
    layout: &ProjectLayout,
    manifest: &ProjectManifest,
    manifest_sha256: &str,
    source: Option<&DirectorySummary>,
    build: Option<&ProjectBuildSummary>,
    toolchain: Option<&ToolIdentity>,
) -> ReceiptReport {
    let path = receipt_path(layout);
    let parsed = read_regular(&path, MAX_RECEIPT_BYTES)
        .and_then(|bytes| Ok((BuildReceipt::parse(&bytes)?, sha(&bytes))));
    let mut issues = Vec::new();
    if build.is_none() {
        issues.push("build_missing");
    }
    if source.is_none() {
        issues.push("source_unavailable");
    }
    let (receipt, digest) = match parsed {
        Ok((receipt, digest)) => (receipt, digest),
        Err(error) => {
            let issue = if error
                .downcast_ref::<std::io::Error>()
                .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound)
            {
                "provenance_missing"
            } else {
                match error.to_string().as_str() {
                    "LEGACY_MCP_V1" => "legacy_mcp_v1",
                    "LEGACY_PYTHON_V1" => "legacy_python_v1",
                    "RECEIPT_AMBIGUOUS" => "provenance_ambiguous",
                    _ => "provenance_invalid",
                }
            };
            issues.push(issue);
            return ReceiptReport {
                status: "unknown_provenance",
                issues,
                receipt_sha256: None,
                receipt: None,
            };
        }
    };
    let evidence = &receipt.evidence;
    if manifest_sha256 != evidence.manifest_sha256
        || manifest.project.name != evidence.project_name
        || manifest.project.version != evidence.project_version
    {
        issues.push("manifest_changed");
    }
    match project_identity(&layout.root) {
        Ok((repository_sha, project_path)) => {
            if evidence.repository_sha.as_deref() != Some(repository_sha.as_str())
                || evidence.git_revision.as_deref() != Some(repository_sha.as_str())
                || (!evidence.project_path.is_empty() && evidence.project_path != project_path)
            {
                issues.push("git_revision_changed");
            }
        }
        Err(_) if evidence.git_revision.is_some() || evidence.repository_sha.is_some() => {
            issues.push("git_revision_changed");
        }
        Err(_) => {}
    }
    if source.is_some_and(|current| current != &evidence.source) {
        issues.push("source_changed");
    }
    if manifest.toolchain.vpx_target != evidence.vpx_target {
        issues.push("target_changed");
    }
    if source.is_some()
        && crate::change_plan::fingerprint(&layout.source_directory.join("script.vbs"))
            .is_ok_and(|script| script.sha256 != evidence.embedded_script_sha256)
    {
        issues.push("embedded_script_changed");
    }
    if build.is_some_and(|current| {
        current.fingerprint != evidence.output || current.path != evidence.output_path
    }) {
        issues.push("output_changed");
    }
    match toolchain {
        None => issues.push("toolchain_unavailable"),
        Some(current)
            if current != &evidence.toolchain
                || manifest.toolchain.vpxtool != evidence.toolchain.vpxtool_version =>
        {
            issues.push("toolchain_changed");
        }
        Some(_) => {}
    }
    if !evidence.verification.native_gamedata_parsed
        || !evidence.verification.native_mac_verified
        || evidence.verification.vpxtool_verified_output_sha256 != evidence.output.sha256
        || build.is_some_and(|current| {
            !current.mac_verified
                || current.vpx_format_version != Some(evidence.verification.native_vpx_format)
                || current.references.is_none()
                || current.script_findings.is_none()
        })
    {
        issues.push("validation_incomplete");
    }
    if !read_regular(&path, MAX_RECEIPT_BYTES).is_ok_and(|bytes| sha(&bytes) == digest) {
        issues.push("provenance_changed_during_check");
    }
    let status = if issues.is_empty() {
        "verified"
    } else if issues.iter().any(|issue| {
        matches!(
            *issue,
            "source_changed"
                | "git_revision_changed"
                | "manifest_changed"
                | "target_changed"
                | "embedded_script_changed"
                | "output_changed"
                | "toolchain_changed"
        )
    }) {
        "stale_build"
    } else {
        "incomplete"
    };
    ReceiptReport {
        status,
        issues,
        receipt_sha256: Some(digest),
        receipt: Some(receipt),
    }
}

pub fn git_revision(root: &Path) -> Option<String> {
    // Resolve ordinary in-tree repositories without executing Git or following
    // worktree pointers outside the authorized project.
    let git = root.join(".git");
    let metadata = fs::symlink_metadata(&git).ok()?;
    if !metadata.is_dir() || crate::project::is_reparse(&metadata) {
        return None;
    }
    let head = String::from_utf8(read_regular(&git.join("HEAD"), 1024).ok()?).ok()?;
    let head = head.trim();
    let revision = if let Some(reference) = head.strip_prefix("ref: ") {
        if !reference.starts_with("refs/") {
            return None;
        }
        let relative = crate::project::safe_relative_path(reference, "Git reference").ok()?;
        let mut path = git.clone();
        let mut missing = false;
        for part in relative.components() {
            path.push(part);
            match fs::symlink_metadata(&path) {
                Ok(metadata) if crate::project::is_reparse(&metadata) => return None,
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    missing = true;
                    break;
                }
                Err(_) => return None,
            }
        }
        if missing {
            let bytes = read_regular(&git.join("packed-refs"), 1024 * 1024).ok()?;
            let refs = std::str::from_utf8(&bytes).ok()?;
            refs.lines().find_map(|line| {
                let (revision, name) = line.split_once(' ')?;
                (name == reference).then(|| revision.to_owned())
            })?
        } else {
            String::from_utf8(read_regular(&path, 128).ok()?)
                .ok()?
                .trim()
                .into()
        }
    } else {
        head.into()
    };
    is_git_revision(&revision).then_some(revision)
}

/// Resolve a project revision only inside an explicitly trusted repository checkout.
/// This never guesses a revision: the caller supplies the exact checkout SHA.
pub fn git_revision_for_checkout(
    checkout: &Path,
    project: &Path,
    expected_revision: &str,
) -> Result<(String, String)> {
    if !is_git_revision(expected_revision) || expected_revision.len() != 40 {
        bail!("Trusted checkout revision must be a full 40-character Git SHA");
    }
    if project
        .components()
        .any(|component| matches!(component, Component::ParentDir | Component::CurDir))
    {
        bail!("Project path must be normalized and relative");
    }
    let checkout = dunce::canonicalize(checkout).context("Trusted checkout is missing")?;
    let project_input = if project.is_absolute() {
        project.to_path_buf()
    } else {
        std::env::current_dir()?.join(project)
    };
    let mut current = project_input.as_path();
    while current.starts_with(&checkout) {
        match fs::symlink_metadata(current) {
            Ok(metadata) if crate::project::is_reparse(&metadata) => {
                bail!("Project path cannot traverse a link")
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                bail!("Project path is missing")
            }
            Err(error) => return Err(error.into()),
        }
        if current == checkout {
            break;
        }
        current = current
            .parent()
            .ok_or_else(|| anyhow::anyhow!("Project has no trusted checkout parent"))?;
    }
    if !project_input.starts_with(&checkout) {
        bail!("Project escapes the trusted checkout");
    }
    let project = dunce::canonicalize(project_input).context("Project is missing")?;
    let checkout_metadata = fs::symlink_metadata(&checkout)?;
    if !checkout_metadata.is_dir() || crate::project::is_reparse(&checkout_metadata) {
        bail!("Trusted checkout is not a regular directory");
    }
    if !project.starts_with(&checkout) {
        bail!("Project escapes the trusted checkout");
    }
    let git = checkout.join(".git");
    let git_metadata = fs::symlink_metadata(&git)
        .context("Trusted checkout has no regular repository metadata")?;
    if !git_metadata.is_dir() || crate::project::is_reparse(&git_metadata) {
        bail!("Trusted checkout Git metadata is missing or linked");
    }

    let mut current = project.as_path();
    while current.starts_with(&checkout) {
        if current != checkout {
            let nested_git = current.join(".git");
            if fs::symlink_metadata(&nested_git).is_ok() {
                bail!("Nested or unrelated Git metadata is not allowed");
            }
        }
        if current == checkout {
            break;
        }
        current = current
            .parent()
            .ok_or_else(|| anyhow::anyhow!("Project has no trusted checkout parent"))?;
    }

    let relative = project
        .strip_prefix(&checkout)
        .context("Project is outside the trusted checkout")?;
    let relative_text = crate::project::relative_text(relative)
        .context("Project path is not normalized and relative")?;
    let resolved = git_revision(&checkout)
        .ok_or_else(|| anyhow::anyhow!("Unable to resolve trusted checkout HEAD"))?;
    if resolved != expected_revision {
        bail!("Project checkout revision does not match the trusted revision");
    }
    Ok((resolved, relative_text))
}

/// Resolve the nearest trusted checkout boundary for a standalone or nested project.
pub fn project_identity(project: &Path) -> Result<(String, String)> {
    let mut original = project;
    loop {
        match fs::symlink_metadata(original) {
            Ok(metadata) if crate::project::is_reparse(&metadata) => {
                bail!("Project path cannot traverse a link")
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                bail!("Project path is missing")
            }
            Err(error) => return Err(error.into()),
        }
        match original.parent() {
            Some(parent) => original = parent,
            None => break,
        }
    }
    let project = dunce::canonicalize(project).context("Project is missing")?;
    let mut current = project.as_path();
    let checkout = loop {
        let git = current.join(".git");
        if fs::symlink_metadata(&git).is_ok() {
            break current.to_path_buf();
        }
        current = current
            .parent()
            .ok_or_else(|| anyhow::anyhow!("Project is not inside a Git checkout"))?;
    };
    let revision = git_revision(&checkout)
        .ok_or_else(|| anyhow::anyhow!("Unable to resolve checkout HEAD"))?;
    git_revision_for_checkout(&checkout, &project, &revision)
}

pub(crate) fn is_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

fn is_git_revision(value: &str) -> bool {
    is_sha256(value)
        || (value.len() == 40
            && value
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_receipt_golden_and_legacy_producers_are_unambiguous() -> Result<()> {
        let bytes = include_bytes!("../tests/golden/build-receipt-v2.json");
        let receipt = BuildReceipt::parse(bytes)?;
        assert_eq!(receipt.schema_version, 2);
        assert_eq!(receipt.producer, RECEIPT_PRODUCER);
        assert_eq!(receipt.evidence.vpx_target, "10.9");

        let python_v1 =
            br#"{"schema_version":1,"inputs":{},"git_commit":null,"output_sha256":"abc"}"#;
        assert_eq!(
            BuildReceipt::parse(python_v1).unwrap_err().to_string(),
            "LEGACY_PYTHON_V1"
        );
        let mcp_v1 = br#"{"schema_version":1,"evidence":{},"evidence_sha256":"abc"}"#;
        assert_eq!(
            BuildReceipt::parse(mcp_v1).unwrap_err().to_string(),
            "LEGACY_MCP_V1"
        );
        let ambiguous =
            br#"{"schema_version":1,"inputs":{},"evidence":{},"evidence_sha256":"abc"}"#;
        assert_eq!(
            BuildReceipt::parse(ambiguous).unwrap_err().to_string(),
            "RECEIPT_AMBIGUOUS"
        );

        let mut altered: serde_json::Value = serde_json::from_slice(bytes)?;
        altered["evidence"]["embedded_script_sha256"] = serde_json::json!("1".repeat(64));
        assert!(BuildReceipt::parse(&serde_json::to_vec(&altered)?).is_err());
        altered["producer"] = serde_json::json!("untrusted-producer");
        assert!(BuildReceipt::parse(&serde_json::to_vec(&altered)?).is_err());
        Ok(())
    }

    #[test]
    fn git_identity_reads_only_in_tree_head_and_references() -> Result<()> {
        let project = tempfile::tempdir()?;
        let git = project.path().join(".git");
        let revision = "a".repeat(40);
        fs::write(&git, "gitdir: ../outside")?;
        assert_eq!(git_revision(project.path()), None);
        fs::remove_file(&git)?;
        fs::create_dir_all(git.join("refs/heads"))?;
        fs::write(git.join("HEAD"), &revision)?;
        assert_eq!(
            git_revision(project.path()).as_deref(),
            Some(revision.as_str())
        );
        fs::write(git.join("HEAD"), "ref: refs/heads/main\n")?;
        fs::write(
            git.join("packed-refs"),
            format!("{revision} refs/heads/main\n"),
        )?;
        assert_eq!(
            git_revision(project.path()).as_deref(),
            Some(revision.as_str())
        );
        let edited = "b".repeat(40);
        fs::write(git.join("refs/heads/main"), &edited)?;
        assert_eq!(
            git_revision(project.path()).as_deref(),
            Some(edited.as_str())
        );
        fs::write(git.join("HEAD"), "ref: refs/../../outside\n")?;
        assert_eq!(git_revision(project.path()), None);
        Ok(())
    }

    #[test]
    fn trusted_nested_identity_is_exact_and_bounded() -> Result<()> {
        let root = tempfile::tempdir()?;
        fs::create_dir_all(root.path().join(".git/refs/heads"))?;
        fs::write(root.path().join(".git/HEAD"), "ref: refs/heads/main\n")?;
        let revision = "c".repeat(40);
        fs::write(
            root.path().join(".git/refs/heads/main"),
            format!("{revision}\n"),
        )?;
        let project = root.path().join("fixtures/engineering-lab");
        fs::create_dir_all(&project)?;

        let (resolved, relative) = git_revision_for_checkout(root.path(), &project, &revision)?;
        assert_eq!(resolved, revision);
        assert_eq!(relative, "fixtures/engineering-lab");

        assert!(git_revision_for_checkout(root.path(), &project, &"d".repeat(40)).is_err());
        fs::create_dir_all(project.join(".git"))?;
        assert!(git_revision_for_checkout(root.path(), &project, &revision).is_err());
        Ok(())
    }
}
