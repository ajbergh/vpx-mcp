//! Deterministic extract/assemble round-trip reporting (WW-13).
//!
//! Extracting a VPX table and assembling it again is semantically lossless for
//! the extracted tree but not necessarily byte-identical: the writer emits an
//! empty `GameStg/CustomInfoTags` BIFF stream and recomputes the MAC. This
//! module compares two tables at the stream level and classifies the expected
//! normalization differences so callers can distinguish them from real drift.
use crate::apply_plan;
use crate::change_plan::{self, Fingerprint};
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub const SCHEMA_VERSION: u32 = 1;
const MAX_DIFFERENCES: usize = 1000;
const MAX_STREAM_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct StreamFingerprint {
    pub bytes: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct StreamDifference {
    pub path: String,
    /// `added`, `removed` or `modified`.
    pub change: String,
    pub before: Option<StreamFingerprint>,
    pub after: Option<StreamFingerprint>,
    /// One of `empty_custom_info_tags_added`, `mac_recomputed` or `unexplained`.
    pub classification: String,
    pub explanation: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RoundtripReport {
    pub schema_version: u32,
    pub original: Fingerprint,
    pub candidate: Fingerprint,
    pub exact_file_match: bool,
    /// True when the tables are byte-identical or differ only by expected
    /// writer normalization (an added empty `CustomInfoTags` stream and the
    /// recomputed MAC).
    pub stream_equivalent: bool,
    pub size_delta_bytes: i64,
    pub mac_stream_changed: bool,
    pub added_streams: usize,
    pub removed_streams: usize,
    pub modified_streams: usize,
    pub unchanged_streams: usize,
    pub differences: Vec<StreamDifference>,
    pub differences_truncated: bool,
    /// Stable summary classifications for the top-level differences.
    pub classifications: Vec<String>,
    pub notes: Vec<String>,
    pub runtime_tested: bool,
}

fn normalized_path(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    if text.starts_with('/') {
        text
    } else {
        format!("/{text}")
    }
}

fn snapshot(path: &Path) -> Result<BTreeMap<PathBuf, (u64, String)>> {
    let (data, mut streams) = apply_plan::snapshot(path)?;
    streams.insert(
        PathBuf::from(std::path::MAIN_SEPARATOR_STR)
            .join("GameStg")
            .join("GameData"),
        (data.len() as u64, change_plan::sha(&data)),
    );
    Ok(streams)
}

fn read_stream(path: &Path, stream: &Path) -> Option<Vec<u8>> {
    let mut compound = cfb::open(path).ok()?;
    let handle = compound.open_stream(stream).ok()?;
    let mut bytes = Vec::new();
    handle
        .take(MAX_STREAM_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_STREAM_BYTES {
        return None;
    }
    Some(bytes)
}

fn is_empty_custom_info_tags(path: &Path, stream: &Path) -> bool {
    if normalized_path(stream) != "/GameStg/CustomInfoTags" {
        return false;
    }
    let Some(bytes) = read_stream(path, stream) else {
        return false;
    };
    vpin::vpx::custominfotags::read_custominfotags(&bytes).is_ok_and(|tags| tags.is_empty())
}

fn fingerprint(value: Option<&(u64, String)>) -> Option<StreamFingerprint> {
    value.map(|(bytes, sha256)| StreamFingerprint {
        bytes: *bytes,
        sha256: sha256.clone(),
    })
}

fn mac_changed(original: &Path, candidate: &Path) -> bool {
    let mac = PathBuf::from(std::path::MAIN_SEPARATOR_STR)
        .join("GameStg")
        .join("MAC");
    match (read_stream(original, &mac), read_stream(candidate, &mac)) {
        (None, None) => false,
        (Some(before), Some(after)) => before != after,
        _ => true,
    }
}

/// Compares an original table with an extracted-and-assembled candidate without
/// modifying either file. The comparison excludes the MAC stream from the
/// stream-set diff and reports it separately.
pub fn compare(original: &Path, candidate: &Path) -> Result<RoundtripReport> {
    let original_fp = change_plan::fingerprint(original)?;
    let candidate_fp = change_plan::fingerprint(candidate)?;
    let before = snapshot(original)?;
    let after = snapshot(candidate)?;
    let original_len = std::fs::metadata(original)?.len();
    let candidate_len = std::fs::metadata(candidate)?.len();
    let mac_stream_changed = mac_changed(original, candidate);
    let keys: BTreeSet<&PathBuf> = before.keys().chain(after.keys()).collect();
    let mut differences = Vec::new();
    let mut classifications = BTreeSet::new();
    let mut added = 0usize;
    let mut removed = 0usize;
    let mut modified = 0usize;
    let mut unchanged = 0usize;
    let mut differences_truncated = false;
    let mut only_expected_custom_info = true;
    for path in keys {
        let old = before.get(path);
        let new = after.get(path);
        if old == new {
            unchanged += 1;
            continue;
        }
        let change = match (old, new) {
            (None, Some(_)) => {
                added += 1;
                "added"
            }
            (Some(_), None) => {
                removed += 1;
                "removed"
            }
            _ => {
                modified += 1;
                "modified"
            }
        };
        let (classification, explanation) = if change == "added"
            && is_empty_custom_info_tags(candidate, path)
        {
            (
                "empty_custom_info_tags_added",
                "the assemble writer emits an empty GameStg/CustomInfoTags BIFF stream that was absent from the original table; it carries no custom info tags",
            )
        } else {
            only_expected_custom_info = false;
            (
                "unexplained",
                "stream content differs beyond the known empty-CustomInfoTags/MAC normalization",
            )
        };
        classifications.insert(classification.to_string());
        if differences.len() < MAX_DIFFERENCES {
            differences.push(StreamDifference {
                path: normalized_path(path),
                change: change.to_string(),
                before: fingerprint(old),
                after: fingerprint(new),
                classification: classification.to_string(),
                explanation: explanation.to_string(),
            });
        } else {
            differences_truncated = true;
        }
    }
    if mac_stream_changed {
        classifications.insert("mac_recomputed".to_string());
    }
    let exact_file_match = original_fp == candidate_fp;
    if !exact_file_match && differences.is_empty() && !mac_stream_changed {
        classifications.insert("container_layout_normalized".to_string());
    }
    let stream_equivalent = exact_file_match
        || (only_expected_custom_info
            && !differences
                .iter()
                .any(|d| d.classification == "unexplained"));
    let mut notes = Vec::new();
    if exact_file_match {
        classifications.insert("exact_byte_match".to_string());
        notes.push("original and candidate are byte-identical".into());
    } else if stream_equivalent {
        if differences.is_empty() && !mac_stream_changed {
            notes.push("candidate has identical streams and MAC; only compound-file container layout/metadata differs from the original".into());
        } else {
            notes.push("candidate is stream-equivalent to the original: only the expected empty CustomInfoTags stream and recomputed MAC differ".into());
        }
    } else {
        notes.push(
            "candidate differs from the original in streams beyond the known writer normalization"
                .into(),
        );
    }
    if mac_stream_changed && !exact_file_match {
        notes.push("GameStg/MAC was recomputed by the writer and is excluded from stream equivalence except for this note".into());
    }
    Ok(RoundtripReport {
        schema_version: SCHEMA_VERSION,
        original: original_fp,
        candidate: candidate_fp,
        exact_file_match,
        stream_equivalent,
        size_delta_bytes: candidate_len as i64 - original_len as i64,
        mac_stream_changed,
        added_streams: added,
        removed_streams: removed,
        modified_streams: modified,
        unchanged_streams: unchanged,
        differences,
        differences_truncated,
        classifications: classifications.into_iter().collect(),
        notes,
        runtime_tested: false,
    })
}

struct Options {
    original: PathBuf,
    candidate: PathBuf,
    json: Option<PathBuf>,
    require_equivalent: bool,
}

fn parse(args: Vec<OsString>) -> Result<Options> {
    let mut args = args.into_iter();
    let mut paths: Vec<PathBuf> = Vec::new();
    let mut json = None;
    let mut require_equivalent = false;
    while let Some(value) = args.next() {
        let text = value
            .into_string()
            .map_err(|_| anyhow::anyhow!("arguments must be Unicode"))?;
        let mut next = |name: &str| -> Result<String> {
            args.next()
                .and_then(|value| value.into_string().ok())
                .ok_or_else(|| anyhow::anyhow!("{name} requires a value"))
        };
        match text.as_str() {
            "--json" => {
                let path = PathBuf::from(next("--json")?);
                if json.replace(path).is_some() {
                    anyhow::bail!("--json may be supplied once");
                }
            }
            "--require-equivalent" | "--verify-identical" => require_equivalent = true,
            other if other.starts_with("--") => anyhow::bail!("unknown option {other}"),
            other => paths.push(PathBuf::from(other)),
        }
    }
    if paths.len() != 2 {
        anyhow::bail!("exactly two table paths are required: <original.vpx> <candidate.vpx>");
    }
    let candidate = paths.pop().expect("candidate path");
    let original = paths.pop().expect("original path");
    Ok(Options {
        original,
        candidate,
        json,
        require_equivalent,
    })
}

fn resolve_input(path: &Path, label: &str) -> Result<PathBuf> {
    let resolved = crate::cli_path::resolve_existing(path, label)?;
    if !resolved.is_file() {
        bail!("{} is not a file", resolved.display());
    }
    if resolved
        .extension()
        .and_then(|extension| extension.to_str())
        .is_none_or(|extension| !extension.eq_ignore_ascii_case("vpx"))
    {
        bail!("{} is not a .vpx table", resolved.display());
    }
    Ok(resolved)
}

fn write_fresh(path: &Path, text: &str) -> Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .with_context(|| format!("cannot create fresh JSON output {}", path.display()))?;
    file.write_all(text.as_bytes())?;
    Ok(())
}

/// Entry point for `vpx-mcp --verify-roundtrip <original.vpx> <candidate.vpx>
/// [--json <fresh file>] [--require-equivalent]` (alias `--verify-identical`).
pub fn cli(args: Vec<OsString>) -> u8 {
    let options = match parse(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_ROUNDTRIP_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let original = match resolve_input(&options.original, "original table") {
        Ok(path) => path,
        Err(error) => {
            eprintln!("VPX_ROUNDTRIP_INVALID_INPUT: {error:#}");
            return 2;
        }
    };
    let candidate = match resolve_input(&options.candidate, "candidate table") {
        Ok(path) => path,
        Err(error) => {
            eprintln!("VPX_ROUNDTRIP_INVALID_INPUT: {error:#}");
            return 2;
        }
    };
    let report = match compare(&original, &candidate) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("VPX_ROUNDTRIP_EXECUTION_ERROR: {error:#}");
            return 4;
        }
    };
    let text = match serde_json::to_string_pretty(&report) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("VPX_ROUNDTRIP_OUTPUT_ERROR: {error}");
            return 4;
        }
    };
    let document = format!("{text}\n");
    if let Some(path) = &options.json
        && let Err(error) = write_fresh(path, &document)
    {
        eprintln!("VPX_ROUNDTRIP_OUTPUT_ERROR: {error:#}");
        return 4;
    }
    print!("{document}");
    if !report.stream_equivalent {
        return 3;
    }
    if options.require_equivalent && !report.exact_file_match && !report.stream_equivalent {
        return 3;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(name: &str, script: &str) -> Result<PathBuf> {
        let dir = tempfile::tempdir()?;
        let path = dir.keep().join(name);
        vpin::vpx::new_minimal_vpx(&path)?;
        let mut vpx = vpin::vpx::read(&path)?;
        vpx.set_script(script.to_string());
        vpin::vpx::write(&path, &vpx)?;
        Ok(path)
    }

    #[test]
    fn identical_files_are_exact_and_stream_equivalent() -> Result<()> {
        let path = table("Same.vpx", "Option Explicit\r\n")?;
        let report = compare(&path, &path)?;
        assert!(report.exact_file_match);
        assert!(report.stream_equivalent);
        assert_eq!(report.size_delta_bytes, 0);
        assert_eq!(report.differences.len(), 0);
        assert!(
            report
                .classifications
                .contains(&"exact_byte_match".to_string())
        );
        Ok(())
    }

    #[test]
    fn tables_without_a_mac_stream_are_not_reported_as_having_a_changed_mac() -> Result<()> {
        let path = table("NoMac.vpx", "Option Explicit\r\n")?;
        {
            let mut compound = cfb::open_rw(&path)?;
            compound.remove_stream("/GameStg/MAC")?;
            compound.flush()?;
        }
        let report = compare(&path, &path)?;
        assert!(report.exact_file_match);
        assert!(!report.mac_stream_changed);
        assert!(
            !report
                .classifications
                .contains(&"mac_recomputed".to_string())
        );
        Ok(())
    }

    #[test]
    fn extracted_and_reassembled_table_classifies_writer_normalization() -> Result<()> {
        let original = table(
            "Roundtrip.vpx",
            "Option Explicit\r\nSub Main()\r\nEnd Sub\r\n",
        )?;
        let dir = tempfile::tempdir()?;
        let expanded = dir.path().join("tree");
        let assembled = dir.path().join("Assembled.vpx");
        let vpx = vpin::vpx::read(&original)?;
        vpin::vpx::expanded::write(&vpx, &expanded, &Default::default())?;
        let reconstructed = vpin::vpx::expanded::read(&expanded)?;
        vpin::vpx::write(&assembled, &reconstructed)?;
        let report = compare(&original, &assembled)?;
        if !report.exact_file_match {
            assert!(
                report.stream_equivalent,
                "unexpected differences: {:?}",
                report.differences
            );
            assert!(
                report
                    .classifications
                    .contains(&"empty_custom_info_tags_added".to_string())
                    || report
                        .classifications
                        .contains(&"mac_recomputed".to_string())
                    || report
                        .classifications
                        .contains(&"container_layout_normalized".to_string()),
                "{:?}",
                report.classifications
            );
        }
        Ok(())
    }
}
