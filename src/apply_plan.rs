//! Verified copy publication; reused by explicitly enabled MCP source editing.
//! Uses VPin's public GameData writer, with a strict raw stream comparison gate.
use crate::{
    change_plan::{self, Fingerprint, Plan},
    workspace::Workspace,
};
use anyhow::{Context, Result, bail};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
};
use vpin::vpx::{self, VerifyResult};

const MAX_GAME_DATA: usize = 64 * 1024 * 1024;
const MAX_STREAMS: usize = 100_000;
const GAME_DATA: &str = "/GameStg/GameData";
const MAC: &str = "/GameStg/MAC";

#[derive(Debug, Serialize)]
pub struct Receipt {
    pub schema_version: u32,
    pub plan_id: String,
    pub output_name: String,
    pub source: Fingerprint,
    pub output: Fingerprint,
    pub script_sha256: String,
    pub unchanged_other_streams: usize,
    pub mac_verified: bool,
    pub source_unchanged: bool,
    pub script_parse_status: String,
    pub audit_counts: crate::structured_audit::Counts,
    pub runtime_tested: bool,
}

pub(crate) fn output_directory(source_root: &Path, output_root: &Path) -> Result<PathBuf> {
    let source = dunce::canonicalize(source_root)
        .with_context(|| format!("Cannot resolve VPX_TABLES_ROOT {}", source_root.display()))?;
    let output = dunce::canonicalize(output_root)
        .with_context(|| format!("Cannot resolve VPX_OUTPUT_ROOT {}", output_root.display()))?;
    if !source.is_dir()
        || !output.is_dir()
        || output.starts_with(&source)
        || source.starts_with(&output)
    {
        bail!(
            "VPX_OUTPUT_ROOT ({}) must be an existing directory disjoint from VPX_TABLES_ROOT ({}); set VPX_OUTPUT_ROOT to a separate folder outside the tables root",
            output.display(),
            source.display()
        );
    }
    Ok(output)
}

pub(crate) fn validate_output_name(name: &str) -> Result<()> {
    let path = Path::new(name);
    let mut components = path.components();
    if !matches!(components.next(), Some(Component::Normal(_)))
        || components.next().is_some()
        || path.file_name().and_then(|s| s.to_str()) != Some(name)
        || name.len() > 180
        || name.contains(['/', '\\', ':', '*', '?', '[', ']', '<', '>', '|', '"'])
        || name.chars().any(char::is_control)
        || name.trim() != name
        || !path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("vpx"))
    {
        bail!("Output must be a single safe .vpx filename");
    }
    Ok(())
}

pub(crate) fn output_path(root: &Path, name: &str) -> Result<PathBuf> {
    validate_output_name(name)?;
    let target = root.join(name);
    match fs::symlink_metadata(&target) {
        Ok(_) => bail!("Output already exists"),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e).context("Cannot inspect output path"),
    }
    Ok(target)
}

pub(crate) fn require_mac(path: &Path) -> Result<()> {
    match vpx::verify(path) {
        VerifyResult::Ok(_) => Ok(()),
        VerifyResult::Failed(_, _) => bail!("VPX MAC verification failed"),
    }
}

fn read_u32(bytes: &[u8], pos: usize) -> Result<usize> {
    let end = pos.checked_add(4).context("BIFF offset overflow")?;
    let raw: [u8; 4] = bytes
        .get(pos..end)
        .context("Truncated BIFF record")?
        .try_into()?;
    Ok(u32::from_le_bytes(raw) as usize)
}

/// For the supported sized GameData BIFF stream, find the single CODE payload.
/// CODE has record size 4 (the tag), followed by u32 byte length and text.
/// Refuse malformed, ambiguous, unsized-unknown or trailing records.
fn code_span(bytes: &[u8]) -> Result<std::ops::Range<usize>> {
    let mut cursor = 0usize;
    let mut found = None;
    while cursor < bytes.len() {
        let size = read_u32(bytes, cursor)?;
        if size < 4 {
            bail!("Invalid BIFF record size");
        }
        let tag_start = cursor.checked_add(4).context("BIFF offset overflow")?;
        let tag_end = tag_start.checked_add(4).context("BIFF offset overflow")?;
        let tag = bytes
            .get(tag_start..tag_end)
            .context("Truncated BIFF tag")?;
        let mut end = tag_start
            .checked_add(size)
            .context("BIFF record overflow")?;
        if tag == b"CODE" {
            if size != 4 || found.is_some() {
                bail!("Unsupported or repeated CODE record");
            }
            let len = read_u32(bytes, end)?;
            let start = end.checked_add(4).context("CODE offset overflow")?;
            end = start.checked_add(len).context("CODE length overflow")?;
            // Include the length word in the permitted replacement range.
            found = Some(tag_end..end);
        } else if tag == b"ENDB" {
            if size != 4 || end != bytes.len() {
                bail!("Unexpected bytes after ENDB");
            }
            return found.context("No CODE record");
        }
        if end > bytes.len() {
            bail!("Truncated GameData record");
        }
        cursor = end;
    }
    bail!("Missing GameData ENDB")
}

pub(crate) type Streams = BTreeMap<PathBuf, (u64, String)>;

pub(crate) fn snapshot(path: &Path) -> Result<(Vec<u8>, Streams)> {
    let mut compound = cfb::open(path)?;
    let mut entries = Vec::new();
    for entry in compound.walk_storage("/")? {
        if entry.is_stream() {
            if entries.len() >= MAX_STREAMS {
                bail!("Too many VPX streams");
            }
            entries.push(entry.path().to_path_buf());
        }
    }
    let mut data = None;
    let mut streams = BTreeMap::new();
    for entry in entries {
        let mut stream = compound.open_stream(&entry)?;
        if entry == Path::new(GAME_DATA) {
            let mut bytes = Vec::new();
            stream
                .take((MAX_GAME_DATA + 1) as u64)
                .read_to_end(&mut bytes)?;
            if bytes.len() > MAX_GAME_DATA {
                bail!("GameData exceeds validation limit");
            }
            data = Some(bytes);
        } else if entry != Path::new(MAC) {
            let mut h = Sha256::new();
            let mut buf = [0u8; 64 * 1024];
            let mut len = 0u64;
            loop {
                let n = stream.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n]);
                len = len
                    .checked_add(n as u64)
                    .context("Stream length overflow")?;
            }
            streams.insert(entry, (len, format!("{:x}", h.finalize())));
        }
    }
    Ok((data.context("Missing GameData stream")?, streams))
}

pub(crate) fn check_only_code(before: &[u8], after: &[u8]) -> Result<()> {
    let a = code_span(before)?;
    let b = code_span(after)?;
    if before[..a.start] != after[..b.start] || before[a.end..] != after[b.end..] {
        bail!("VPin rewrite changed non-CODE GameData bytes; refusing publication");
    }
    Ok(())
}

/// Apply a reviewed script plan only to an unpublished private stage.
pub(crate) fn apply_stage(
    path: &Path,
    plan: &Plan,
) -> Result<(String, crate::structured_audit::Counts, usize)> {
    change_plan::validate_plan(path, &plan.source_path, plan)?;
    require_mac(path)?;
    if change_plan::fingerprint(path)? != plan.source {
        bail!("Private script stage mismatch");
    }
    let (before_data, before_streams) = snapshot(path)?;
    code_span(&before_data)?;
    {
        let mut file = vpx::open_rw(path)?;
        let mut data = file.read_gamedata()?;
        if data.locked.unwrap_or(0) & 1 != 0 {
            bail!("Table is editor-locked");
        }
        let original = &data.code.string;
        if change_plan::sha(original.as_bytes()) != plan.original_script_sha256 {
            bail!("Original script does not match plan");
        }
        let mut proposed = original.clone();
        if plan.operation == "exact_full_script_replace_file" {
            // The script never travelled inside the manifest; read the bound
            // file again and check it against the plan's digest.
            proposed = change_plan::script_file_text(plan)?;
            if proposed.len() != plan.proposed_script_bytes {
                bail!("Script file length differs from the plan");
            }
        } else {
            let end = plan
                .match_byte_offset
                .checked_add(plan.old_text.len())
                .context("Edit offset overflow")?;
            if proposed.get(plan.match_byte_offset..end) != Some(plan.old_text.as_str()) {
                bail!("Plan fragment no longer matches");
            }
            proposed.replace_range(plan.match_byte_offset..end, &plan.new_text);
        }
        if change_plan::sha(proposed.as_bytes()) != plan.proposed_script_sha256 {
            bail!("Proposed script hash mismatch");
        }
        // Preserve VPin's detected script encoding. Read-back rejects lossy conversion.
        data.code.string = proposed;
        file.write_gamedata(&data)?;
    }
    require_mac(path)?;
    let (after_data, after_streams) = snapshot(path)?;
    check_only_code(&before_data, &after_data)?;
    if before_streams != after_streams {
        bail!("A non-GameData/MAC stream changed; refusing publication");
    }
    {
        let mut file = vpx::open(path)?;
        let data = file.read_gamedata()?;
        if change_plan::sha(data.code.string.as_bytes()) != plan.proposed_script_sha256
            || data.code.string.len() != plan.proposed_script_bytes
        {
            bail!("Script did not round-trip exactly");
        }
    }
    // Run the pinned upstream AST-enabled audit on the staged file. A syntax
    // finding prevents publication; other findings are reviewable diagnostics.
    let audit = crate::structured_audit::audit(
        path,
        &crate::structured_audit::AuditQuery {
            limit: Some(1),
            ..Default::default()
        },
    )?;
    let parse_status = match audit.script_parse_status {
        crate::structured_audit::ScriptParseStatus::ParserErrorReported => {
            bail!("Proposed script has an upstream parser error; refusing publication");
        }
        crate::structured_audit::ScriptParseStatus::EmptyScript => "empty_script",
        crate::structured_audit::ScriptParseStatus::NoParserErrorReported => {
            "no_parser_error_reported"
        }
    };
    std::fs::OpenOptions::new()
        .write(true)
        .open(path)?
        .sync_all()?;
    Ok((
        parse_status.into(),
        audit.total_counts,
        before_streams.len(),
    ))
}

pub(crate) fn apply(
    source_root: &Path,
    output_root: &Path,
    name: &str,
    plan: &Plan,
    before_publish: impl FnOnce(&Fingerprint) -> Result<()>,
) -> Result<Receipt> {
    let workspace = Workspace::new(source_root)?;
    let source = workspace.resolve(&plan.source_path)?;
    let root = output_directory(source_root, output_root)?;
    let target = output_path(&root, name)?;
    change_plan::validate_plan(&source, &plan.source_path, plan)?;
    require_mac(&source)?;

    // Same-directory staging and no-clobber publication. Never open the source RW.
    let mut stage = tempfile::Builder::new()
        .prefix(".vpx-mcp-stage-")
        .suffix(".vpx")
        .tempfile_in(&root)?;
    {
        let mut input = File::open(&source)?;
        io::copy(&mut input, stage.as_file_mut())?;
        stage.as_file_mut().flush()?;
    }
    if change_plan::fingerprint(stage.path())? != plan.source {
        bail!("Staging copy does not match reviewed source");
    }
    let (parse_status, audit_counts, unchanged_other_streams) = apply_stage(stage.path(), plan)?;
    stage.as_file().sync_all()?;
    let output = change_plan::fingerprint(stage.path())?;
    if change_plan::fingerprint(&source)? != plan.source {
        bail!("Source changed before publication");
    }
    // persist_noclobber will not replace an existing file, including a racing
    // target creation. Filesystem-specific atomicity/durability is not guaranteed.
    before_publish(&output)?;
    stage
        .persist_noclobber(&target)
        .map_err(|e| e.error)
        .context("Cannot publish staged table without overwrite")?;
    Ok(Receipt {
        schema_version: 1,
        plan_id: plan.plan_id.clone(),
        output_name: name.into(),
        source: plan.source.clone(),
        output,
        script_sha256: plan.proposed_script_sha256.clone(),
        unchanged_other_streams,
        mac_verified: true,
        source_unchanged: true,
        script_parse_status: parse_status,
        audit_counts,
        runtime_tested: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::change_plan::Edit;

    fn fixture(root: &Path) -> Result<Plan> {
        let path = root.join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        table.set_script("Option Explicit\r\nConst Value = 1\r\n".into());
        vpx::write(&path, &table)?;
        let edit = Edit {
            expected_source_sha256: change_plan::fingerprint(&path)?.sha256,
            old_text: "Value = 1".into(),
            new_text: "Value = 2".into(),
        };
        change_plan::plan(&path, "source.vpx", &edit)
    }

    #[test]
    fn copy_apply_verifies_and_never_overwrites() -> Result<()> {
        let source = tempfile::tempdir()?;
        let output = tempfile::tempdir()?;
        let p = fixture(source.path())?;
        let receipt = apply(source.path(), output.path(), "new.vpx", &p, |_| Ok(()))?;
        assert!(receipt.mac_verified && receipt.source_unchanged);
        assert_ne!(receipt.source.sha256, receipt.output.sha256);
        assert_eq!(
            change_plan::fingerprint(&source.path().join("source.vpx"))?,
            p.source
        );
        let target = output.path().join("new.vpx");
        let mut file = vpx::open(&target)?;
        assert_eq!(
            file.read_gamedata()?.code.string,
            "Option Explicit\r\nConst Value = 2\r\n"
        );
        drop(file);
        assert!(apply(source.path(), output.path(), "new.vpx", &p, |_| Ok(())).is_err());
        assert_eq!(change_plan::fingerprint(&target)?, receipt.output);
        assert_eq!(fs::read_dir(output.path())?.count(), 1);
        Ok(())
    }

    #[test]
    fn disjoint_roots_and_stale_or_tampered_plan() -> Result<()> {
        let source = tempfile::tempdir()?;
        let output = tempfile::tempdir()?;
        let p = fixture(source.path())?;
        assert!(apply(source.path(), source.path(), "new.vpx", &p, |_| Ok(())).is_err());
        assert!(apply(source.path(), output.path(), "../new.vpx", &p, |_| Ok(())).is_err());
        let mut bad = p.clone();
        bad.new_text = "Value = 3".into();
        assert!(apply(source.path(), output.path(), "new.vpx", &bad, |_| Ok(())).is_err());
        let mut file = vpx::open_rw(source.path().join("source.vpx"))?;
        let mut data = file.read_gamedata()?;
        data.set_code("Option Explicit\r\nConst Value = 4\r\n".into());
        file.write_gamedata(&data)?;
        drop(file);
        assert!(apply(source.path(), output.path(), "new.vpx", &p, |_| Ok(())).is_err());
        assert_eq!(fs::read_dir(output.path())?.count(), 0);
        Ok(())
    }

    #[test]
    fn syntax_error_prevents_publication() -> Result<()> {
        let source = tempfile::tempdir()?;
        let output = tempfile::tempdir()?;
        let p = fixture(source.path())?;
        let path = source.path().join("source.vpx");
        let bad = change_plan::plan(
            &path,
            "source.vpx",
            &Edit {
                expected_source_sha256: p.source.sha256.clone(),
                old_text: "Const Value = 1".into(),
                new_text: "Sub (".into(),
            },
        )?;
        let error = match apply(
            source.path(),
            output.path(),
            "invalid.vpx",
            &bad,
            |_| Ok(()),
        ) {
            Err(error) => error,
            Ok(_) => panic!("Invalid script was published"),
        };
        assert!(error.to_string().contains("parser error"), "{error}");
        assert_eq!(change_plan::fingerprint(&path)?, p.source);
        assert_eq!(fs::read_dir(output.path())?.count(), 0);
        Ok(())
    }

    #[test]
    fn raw_gate_rejects_noncode_changes() {
        let mut first = vec![
            4, 0, 0, 0, b'C', b'O', b'D', b'E', 1, 0, 0, 0, b'a', 4, 0, 0, 0, b'E', b'N', b'D',
            b'B',
        ];
        let mut second = first.clone();
        second[12] = b'b';
        assert!(check_only_code(&first, &second).is_ok());
        first.extend_from_slice(b"extra");
        assert!(check_only_code(&first, &second).is_err());
    }
}
