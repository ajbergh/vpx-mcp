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
    path::{Path, PathBuf},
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
    if git_revision(&layout.root) != evidence.git_revision {
        issues.push("git_revision_changed");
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
}
