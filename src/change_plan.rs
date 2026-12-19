//! Stateless, read-only preparation of exact script edits. No file writes or
//! authorization to apply changes. All hashes are over bytes, not filenames.
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fs::File, io::Read, path::Path};
use vpin::vpx;

const MAX_SCRIPT: usize = 8 * 1024 * 1024;
const MAX_FRAGMENT: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Fingerprint {
    pub schema_version: u32,
    pub sha256: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    /// SHA-256 of the complete source VPX from vpx_get_table_fingerprint.
    pub expected_source_sha256: String,
    /// Exact nonempty UTF-8 text that occurs exactly once in the decoded script.
    pub old_text: String,
    /// Exact replacement UTF-8 text; empty means delete the matched fragment.
    pub new_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FullEdit {
    pub expected_source_sha256: String,
    pub expected_script_sha256: String,
    pub new_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub schema_version: u32,
    pub plan_id: String,
    /// Relative source path supplied by the caller, not an absolute host path.
    pub source_path: String,
    pub source: Fingerprint,
    pub operation: String,
    pub original_script_sha256: String,
    pub proposed_script_sha256: String,
    pub original_script_bytes: usize,
    pub proposed_script_bytes: usize,
    /// Zero-based byte offset in the decoded UTF-8 source, not VPX stream bytes.
    pub match_byte_offset: usize,
    /// First source line, one-based. CRLF and bare CR are counted as line endings.
    pub match_line: usize,
    pub old_text: String,
    pub new_text: String,
    pub apply_enabled: bool,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct PlanValidation {
    pub schema_version: u32,
    pub plan_id: String,
    pub status: String,
    pub source: Fingerprint,
    pub apply_enabled: bool,
}

pub(crate) fn sha(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

fn hash_format(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub fn fingerprint(path: &Path) -> Result<Fingerprint> {
    let mut file = File::open(path).context("Cannot open source for fingerprint")?;
    let size_before = file.metadata()?.len();
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut bytes = 0u64;
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
        bytes = bytes
            .checked_add(n as u64)
            .context("Source byte count overflow")?;
    }
    if bytes != size_before || file.metadata()?.len() != size_before {
        bail!("Source size changed during fingerprinting");
    }
    Ok(Fingerprint {
        schema_version: 1,
        sha256: format!("{:x}", hasher.finalize()),
        bytes,
    })
}

fn validate_edit(edit: &Edit) -> Result<()> {
    if !hash_format(&edit.expected_source_sha256) {
        bail!("expected_source_sha256 must be a lowercase 64-character SHA-256");
    }
    if edit.old_text.is_empty()
        || edit.old_text.len() > MAX_FRAGMENT
        || edit.new_text.len() > MAX_FRAGMENT
    {
        bail!("old_text must contain 1–4096 UTF-8 bytes; new_text at most 4096 bytes");
    }
    if edit.old_text == edit.new_text {
        bail!("Edit does not change the script");
    }
    if edit.old_text.contains('\0') || edit.new_text.contains('\0') {
        bail!("NUL bytes are not allowed in script fragments");
    }
    Ok(())
}

fn unique_offset(script: &str, fragment: &str) -> Result<usize> {
    let offset = script.find(fragment).context("Exact old_text not found")?;
    // Step one character, rather than the entire fragment, to catch overlaps.
    let step = fragment
        .chars()
        .next()
        .context("Empty old_text")?
        .len_utf8();
    if script[offset + step..].contains(fragment) {
        bail!("old_text matches more than once; provide a unique larger fragment");
    }
    Ok(offset)
}

fn line_number(s: &str) -> usize {
    let bytes = s.as_bytes();
    let mut line = 1;
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'\n' || (b == b'\r' && bytes.get(i + 1) != Some(&b'\n')) {
            line += 1;
        }
    }
    line
}

fn build_plan(relative: &str, source: Fingerprint, script: &str, edit: &Edit) -> Result<Plan> {
    validate_edit(edit)?;
    if source.sha256 != edit.expected_source_sha256 {
        bail!("Source fingerprint mismatch; inspect again");
    }
    if script.len() > MAX_SCRIPT {
        bail!("Decoded script exceeds 8 MiB planning limit");
    }
    let offset = unique_offset(script, &edit.old_text)?;
    let end = offset + edit.old_text.len();
    let proposed_len = script.len() - edit.old_text.len() + edit.new_text.len();
    if proposed_len > MAX_SCRIPT {
        bail!("Proposed decoded script exceeds 8 MiB");
    }
    let mut proposed = String::with_capacity(proposed_len);
    proposed.push_str(&script[..offset]);
    proposed.push_str(&edit.new_text);
    proposed.push_str(&script[end..]);
    let mut plan = Plan {
        schema_version: 1,
        plan_id: String::new(),
        source_path: relative.into(),
        source,
        operation: "exact_script_fragment_replace".into(),
        original_script_sha256: sha(script.as_bytes()),
        proposed_script_sha256: sha(proposed.as_bytes()),
        original_script_bytes: script.len(),
        proposed_script_bytes: proposed.len(),
        match_byte_offset: offset,
        match_line: line_number(&script[..offset]),
        old_text: edit.old_text.clone(),
        new_text: edit.new_text.clone(),
        apply_enabled: false,
    };
    // Domain-separated, versioned content fingerprint. NOT a signed token,
    // stored transaction, authorization, or proof of user approval.
    let mut h = Sha256::new();
    h.update(b"vpx-mcp-script-plan-v1\0");
    h.update(serde_json::to_vec(&plan)?);
    plan.plan_id = format!("{:x}", h.finalize());
    Ok(plan)
}

pub fn plan(path: &Path, relative: &str, edit: &Edit) -> Result<Plan> {
    validate_edit(edit)?;
    let before = fingerprint(path)?;
    if before.sha256 != edit.expected_source_sha256 {
        bail!("Source fingerprint mismatch; inspect again");
    }
    let mut file = vpx::open(path).context("Cannot open VPX for script planning")?;
    let data = file.read_gamedata()?;
    if data.locked.unwrap_or(0) & 1 != 0 {
        bail!("Table is editor-locked; script planning refused");
    }
    let result = build_plan(relative, before.clone(), &data.code.string, edit)?;
    // Detect ordinary concurrent edits. This is not a filesystem lock or a
    // defense against an adversarial swap-and-restore race.
    if fingerprint(path)? != before {
        bail!("Source changed during planning");
    }
    Ok(result)
}

/// Whole-script initialization or replacement, with a separate operation
/// discriminator and exact current script hash. Existing fragment semantics
/// remain unchanged, including refusal of an empty match.
pub fn plan_full(path: &Path, relative: &str, edit: &FullEdit) -> Result<Plan> {
    const MAX_FULL: usize = 8192;
    if !hash_format(&edit.expected_source_sha256)
        || !hash_format(&edit.expected_script_sha256)
        || edit.new_text.len() > MAX_FULL
        || edit.new_text.contains('\0')
    {
        bail!("Expected source/script SHA-256 and at most 8192 UTF-8 bytes");
    }
    let source = fingerprint(path)?;
    if source.sha256 != edit.expected_source_sha256 {
        bail!("Source fingerprint mismatch");
    }
    let d = vpx::open(path)?.read_gamedata()?;
    if d.locked.unwrap_or(0) & 1 != 0 {
        bail!("Table is editor-locked");
    }
    let old = d.code.string;
    if old.len() > MAX_FULL
        || old.contains('\0')
        || sha(old.as_bytes()) != edit.expected_script_sha256
        || old == edit.new_text
    {
        bail!(
            "Existing script exceeds policy, differs from expected hash, or proposed edit is a no-op"
        );
    }
    let mut p = Plan {
        schema_version: 1,
        plan_id: String::new(),
        source_path: relative.into(),
        source,
        operation: "exact_full_script_replace".into(),
        original_script_sha256: sha(old.as_bytes()),
        proposed_script_sha256: sha(edit.new_text.as_bytes()),
        original_script_bytes: old.len(),
        proposed_script_bytes: edit.new_text.len(),
        match_byte_offset: 0,
        match_line: 1,
        old_text: old,
        new_text: edit.new_text.clone(),
        apply_enabled: false,
    };
    let mut bytes = b"vpx-mcp-full-script-v1\0".to_vec();
    bytes.extend(serde_json::to_vec(&p)?);
    p.plan_id = sha(&bytes);
    if serde_json::to_vec(&p)?.len() > 48 * 1024 {
        bail!("Full script manifest exceeds IPC policy");
    }
    if fingerprint(path)? != p.source {
        bail!("Source changed during planning");
    }
    Ok(p)
}

pub(crate) fn rebase(path: &Path, relative: &str, hash: String, p: &Plan) -> Result<Plan> {
    match p.operation.as_str() {
        "exact_full_script_replace" => plan_full(
            path,
            relative,
            &FullEdit {
                expected_source_sha256: hash,
                expected_script_sha256: p.original_script_sha256.clone(),
                new_text: p.new_text.clone(),
            },
        ),
        "exact_script_fragment_replace" => plan(
            path,
            relative,
            &Edit {
                expected_source_sha256: hash,
                old_text: p.old_text.clone(),
                new_text: p.new_text.clone(),
            },
        ),
        _ => bail!("Unsupported script operation"),
    }
}

pub fn validate_plan(path: &Path, relative: &str, supplied: &Plan) -> Result<PlanValidation> {
    if supplied.schema_version != 1
        || supplied.source_path != relative
        || supplied.apply_enabled
        || !hash_format(&supplied.plan_id)
        || !matches!(
            supplied.operation.as_str(),
            "exact_script_fragment_replace" | "exact_full_script_replace"
        )
    {
        bail!("Unsupported or mismatched plan manifest");
    }
    let regenerated = rebase(path, relative, supplied.source.sha256.clone(), supplied)?;
    if &regenerated != supplied {
        bail!("Plan manifest differs from recomputed preview");
    }
    Ok(PlanValidation {
        schema_version: 1,
        plan_id: regenerated.plan_id,
        status: "matches_current_source_preview_only".into(),
        source: regenerated.source,
        apply_enabled: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_script_initialization_is_hash_bound_and_replay_safe() -> Result<()> {
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let before = fingerprint(&path)?;
        let e = FullEdit {
            expected_source_sha256: before.sha256.clone(),
            expected_script_sha256: sha(b""),
            new_text: "Option Explicit\r\nConst Value = 1\r\n".into(),
        };
        let p = plan_full(&path, "source.vpx", &e)?;
        assert!(p.old_text.is_empty());
        assert_eq!(validate_plan(&path, "source.vpx", &p)?.plan_id, p.plan_id);
        let mut tampered = p.clone();
        tampered.match_byte_offset = 1;
        assert!(validate_plan(&path, "source.vpx", &tampered).is_err());
        let r = crate::apply_plan::apply(src.path(), out.path(), "new.vpx", &p, |_| Ok(()))?;
        assert_eq!(r.script_sha256, p.proposed_script_sha256);
        assert_eq!(fingerprint(&path)?, before);
        assert!(validate_plan(&out.path().join("new.vpx"), "source.vpx", &p).is_err());
        Ok(())
    }

    #[test]
    fn fingerprint_matches_known_sha256() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("file");
        std::fs::write(&path, b"abc")?;
        assert_eq!(
            fingerprint(&path)?.sha256,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(fingerprint(&path)?.bytes, 3);
        Ok(())
    }

    #[test]
    fn rejects_overlaps_and_nonunique_fragments() {
        assert!(unique_offset("aaa", "aa").is_err());
        assert!(unique_offset("ééé", "éé").is_err());
        assert!(unique_offset("a b a", "a").is_err());
        assert!(unique_offset("abc", "missing").is_err());
        assert_eq!(unique_offset("é abc", "abc").unwrap(), 3);
        assert_eq!(line_number("a\r\nb\rc\n"), 4);
    }

    #[test]
    fn manifest_roundtrip_tamper_and_staleness() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        table.set_script("Option Explicit\r\nConst Value = 1\r\n".into());
        vpx::write(&path, &table)?;
        let before = std::fs::read(&path)?;
        let edit = Edit {
            expected_source_sha256: fingerprint(&path)?.sha256,
            old_text: "Value = 1".into(),
            new_text: "Value = 2".into(),
        };
        let p = plan(&path, "source.vpx", &edit)?;
        assert_eq!(p.match_line, 2);
        assert_eq!(
            p.proposed_script_sha256,
            sha(b"Option Explicit\r\nConst Value = 2\r\n")
        );
        assert!(!p.apply_enabled);
        let roundtrip: Plan = serde_json::from_slice(&serde_json::to_vec(&p)?)?;
        assert_eq!(p, roundtrip);
        assert_eq!(
            validate_plan(&path, "source.vpx", &roundtrip)?.plan_id,
            p.plan_id
        );
        let mut tampered = p.clone();
        tampered.match_line = 100;
        assert!(validate_plan(&path, "source.vpx", &tampered).is_err());
        assert!(validate_plan(&path, "other.vpx", &p).is_err());
        assert_eq!(before, std::fs::read(&path)?);
        table.set_script("Option Explicit\r\nConst Value = 3\r\n".into());
        vpx::write(&path, &table)?;
        assert!(validate_plan(&path, "source.vpx", &p).is_err());
        Ok(())
    }
}
