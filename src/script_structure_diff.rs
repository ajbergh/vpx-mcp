//! Structure diff of two script texts (C6 of the conversion workflow).
//!
//! Compares per `Sub`/`Function`/global block instead of only the first
//! differing line, and reports the device-symbol delta of the two scripts.
//! Read-only and lexical: nothing is executed and no expression is evaluated.
use crate::script_symbols;
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// Largest script accepted, matching the compatibility scanner.
const MAX_SCRIPT: usize = 8 * 1024 * 1024;
/// Ceiling for the optional unified diff text.
const MAX_UNIFIED_BYTES: usize = 500 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ScriptSource {
    /// File name, or `inline` when the text was supplied directly.
    pub path: String,
    pub sha256: String,
    pub bytes: usize,
    pub lines: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct LinePair {
    pub original_line: usize,
    pub modified_line: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BlockDiff {
    /// Block name; `(global)` for statements outside a Sub or Function.
    pub name: String,
    /// `sub`, `function`, `property` or `global`.
    pub kind: String,
    /// `added`, `removed`, `changed` or `unchanged`.
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_lines: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_lines: Option<usize>,
    /// Lines that differ inside a changed block.
    pub changed_lines: usize,
    /// First differing line inside a changed block.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_difference: Option<LinePair>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SymbolMove {
    pub argument: u32,
    pub original_line: usize,
    pub modified_line: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SymbolDelta {
    pub kind: String,
    /// Argument numbers only in the modified script.
    pub added: Vec<u32>,
    /// Argument numbers only in the original script.
    pub removed: Vec<u32>,
    /// Argument numbers present in both at a different line.
    pub moved: Vec<SymbolMove>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Counts {
    pub added: usize,
    pub removed: usize,
    pub changed: usize,
    pub unchanged: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct StructureDiff {
    pub schema_version: u32,
    pub original: ScriptSource,
    pub modified: ScriptSource,
    pub blocks: Vec<BlockDiff>,
    pub counts: Counts,
    pub symbols: Vec<SymbolDelta>,
    /// Unified diff text when `--unified N` was requested.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unified: Option<String>,
    /// True when the unified diff stopped at its byte ceiling.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unified_truncated: bool,
}

fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// One block of the script: a Sub/Function/Property or the global code.
struct Block {
    name: String,
    kind: &'static str,
    lines: Vec<String>,
    first_line: usize,
}

/// Recognises `Sub Name(...)`, `Function Name`, `Property Get Name` and the
/// `Public`/`Private` forms. `End Sub` and `Exit Sub` are not declarations.
fn block_header(line: &str) -> Option<(String, &'static str)> {
    let words: Vec<&str> = line.trim().split_whitespace().collect();
    let lower: Vec<String> = words.iter().map(|word| word.to_ascii_lowercase()).collect();
    let (kind, name_index) = match lower.first()?.as_str() {
        "sub" => ("sub", 1),
        "function" => ("function", 1),
        "property" => ("property", 2),
        "public" | "private" | "static" => match lower.get(1)?.as_str() {
            "sub" => ("sub", 2),
            "function" => ("function", 2),
            "property" => ("property", 3),
            _ => return None,
        },
        _ => return None,
    };
    let name = words
        .get(name_index)?
        .split('(')
        .next()?
        .trim_matches(':')
        .trim();
    if name.is_empty() {
        return None;
    }
    Some((name.to_string(), kind))
}

fn is_block_end(line: &str) -> bool {
    let lower = line.trim().to_ascii_lowercase();
    matches!(lower.as_str(), "end sub" | "end function" | "end property")
}

/// Splits a script into Sub/Function/Property blocks plus one global block.
fn blocks(text: &str) -> Vec<Block> {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut out: Vec<Block> = Vec::new();
    let mut global: Vec<String> = Vec::new();
    let mut global_first = 0usize;
    let mut current: Option<Block> = None;
    for (index, line) in normalized.lines().enumerate() {
        if let Some(block) = current.as_mut() {
            block.lines.push(line.to_string());
            if is_block_end(line) {
                out.push(current.take().expect("open block"));
            }
            continue;
        }
        if let Some((name, kind)) = block_header(line) {
            current = Some(Block {
                name,
                kind,
                lines: vec![line.to_string()],
                first_line: index + 1,
            });
            continue;
        }
        if global_first == 0 {
            global_first = index + 1;
        }
        global.push(line.to_string());
    }
    if let Some(block) = current {
        out.push(block);
    }
    out.push(Block {
        name: "(global)".to_string(),
        kind: "global",
        lines: global,
        first_line: global_first,
    });
    out
}

fn trim_end(lines: &[String]) -> Vec<&str> {
    lines.iter().map(|line| line.trim_end()).collect()
}

fn source(path: &str, text: &str) -> ScriptSource {
    ScriptSource {
        path: path.to_string(),
        sha256: sha256(text.as_bytes()),
        bytes: text.len(),
        lines: text
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .lines()
            .count(),
    }
}

/// Anchor-based unified diff: common prefix and suffix are trimmed, unique
/// common lines become anchors, and the gaps between them are replaced whole.
fn unified(a: &[&str], b: &[&str], out: &mut String, truncated: &mut bool) {
    if out.len() >= MAX_UNIFIED_BYTES {
        *truncated = true;
        return;
    }
    let mut prefix = 0;
    while prefix < a.len() && prefix < b.len() && a[prefix] == b[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < a.len() - prefix
        && suffix < b.len() - prefix
        && a[a.len() - 1 - suffix] == b[b.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let a_mid = &a[prefix..a.len() - suffix];
    let b_mid = &b[prefix..b.len() - suffix];
    if a_mid.is_empty() && b_mid.is_empty() {
        return;
    }
    let mut count_a: BTreeMap<&str, usize> = BTreeMap::new();
    for line in a_mid {
        *count_a.entry(line).or_insert(0) += 1;
    }
    let mut count_b: BTreeMap<&str, usize> = BTreeMap::new();
    for line in b_mid {
        *count_b.entry(line).or_insert(0) += 1;
    }
    let anchor = a_mid
        .iter()
        .position(|line| count_a.get(line) == Some(&1) && count_b.get(line) == Some(&1));
    let pair = anchor.and_then(|index| {
        let line = a_mid[index];
        b_mid
            .iter()
            .position(|candidate| *candidate == line)
            .map(|other| (index, other))
    });
    match pair {
        Some((i, j)) => {
            hunk(&a_mid[..i], &b_mid[..j], prefix, out, truncated);
            let line = a_mid[i];
            push_line(out, truncated, &format!(" {line}"));
            unified(&a_mid[i + 1..], &b_mid[j + 1..], out, truncated);
        }
        None => hunk(a_mid, b_mid, prefix, out, truncated),
    }
}

fn push_line(out: &mut String, truncated: &mut bool, line: &str) {
    if out.len() + line.len() + 1 > MAX_UNIFIED_BYTES {
        *truncated = true;
        return;
    }
    out.push_str(line);
    out.push('\n');
}

/// Emits one differing range as a single hunk.
fn hunk(a: &[&str], b: &[&str], prefix: usize, out: &mut String, truncated: &mut bool) {
    push_line(
        out,
        truncated,
        &format!(
            "@@ -{} {} +{} {} @@",
            prefix + 1,
            a.len(),
            prefix + 1,
            b.len()
        ),
    );
    for line in a {
        push_line(out, truncated, &format!("-{line}"));
    }
    for line in b {
        push_line(out, truncated, &format!("+{line}"));
    }
}

fn normalized_lines(text: &str) -> Vec<String> {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .lines()
        .map(|line| line.trim_end().to_string())
        .collect()
}

fn symbol_delta(original: &str, modified: &str) -> Result<Vec<SymbolDelta>> {
    let before = script_symbols::locate(original, "vpm-compatible")?;
    let after = script_symbols::locate(modified, "vpm-compatible")?;
    let index = |sites: &[script_symbols::LocatedSite]| {
        let mut map: BTreeMap<String, BTreeMap<u32, usize>> = BTreeMap::new();
        for located in sites {
            let site = &located.site;
            if let Some(argument) = site.argument {
                map.entry(site.kind.clone())
                    .or_default()
                    .entry(argument)
                    .or_insert(site.line);
            }
        }
        map
    };
    let before_index = index(&before);
    let after_index = index(&after);
    let mut kinds: Vec<String> = before_index
        .keys()
        .chain(after_index.keys())
        .cloned()
        .collect();
    kinds.sort();
    kinds.dedup();
    let mut deltas = Vec::new();
    for kind in kinds {
        let empty = BTreeMap::new();
        let a = before_index.get(&kind).unwrap_or(&empty);
        let b = after_index.get(&kind).unwrap_or(&empty);
        let added: Vec<u32> = b
            .keys()
            .filter(|key| !a.contains_key(key))
            .copied()
            .collect();
        let removed: Vec<u32> = a
            .keys()
            .filter(|key| !b.contains_key(key))
            .copied()
            .collect();
        let moved: Vec<SymbolMove> = a
            .iter()
            .filter_map(|(argument, line)| {
                let other = b.get(argument)?;
                (*line != *other).then_some(SymbolMove {
                    argument: *argument,
                    original_line: *line,
                    modified_line: *other,
                })
            })
            .collect();
        if !added.is_empty() || !removed.is_empty() || !moved.is_empty() {
            deltas.push(SymbolDelta {
                kind,
                added,
                removed,
                moved,
            });
        }
    }
    Ok(deltas)
}

/// Compares two script texts per block and reports the symbol delta.
pub fn diff_texts(
    original: &ScriptSource,
    original_text: &str,
    modified: &ScriptSource,
    modified_text: &str,
    unified_context: Option<usize>,
) -> Result<StructureDiff> {
    if original_text.len() > MAX_SCRIPT || modified_text.len() > MAX_SCRIPT {
        bail!("Script exceeds the 8 MiB limit");
    }
    let before = blocks(original_text);
    let after = blocks(modified_text);
    let mut before_map: BTreeMap<String, &Block> = BTreeMap::new();
    for block in &before {
        before_map.insert(block.name.to_ascii_lowercase(), block);
    }
    let mut after_map: BTreeMap<String, &Block> = BTreeMap::new();
    for block in &after {
        after_map.insert(block.name.to_ascii_lowercase(), block);
    }
    let mut names: Vec<String> = before_map.keys().chain(after_map.keys()).cloned().collect();
    names.sort();
    names.dedup();
    let mut blocks_out: Vec<BlockDiff> = Vec::new();
    let mut counts = Counts {
        added: 0,
        removed: 0,
        changed: 0,
        unchanged: 0,
    };
    for name in names {
        match (before_map.get(&name), after_map.get(&name)) {
            (None, Some(block)) => {
                counts.added += 1;
                blocks_out.push(BlockDiff {
                    name: block.name.clone(),
                    kind: block.kind.to_string(),
                    status: "added".into(),
                    original_lines: None,
                    modified_lines: Some(block.lines.len()),
                    changed_lines: block.lines.len(),
                    first_difference: None,
                });
            }
            (Some(block), None) => {
                counts.removed += 1;
                blocks_out.push(BlockDiff {
                    name: block.name.clone(),
                    kind: block.kind.to_string(),
                    status: "removed".into(),
                    original_lines: Some(block.lines.len()),
                    modified_lines: None,
                    changed_lines: block.lines.len(),
                    first_difference: None,
                });
            }
            (Some(before_block), Some(after_block)) => {
                let a = trim_end(&before_block.lines);
                let b = trim_end(&after_block.lines);
                if a == b {
                    counts.unchanged += 1;
                    blocks_out.push(BlockDiff {
                        name: after_block.name.clone(),
                        kind: after_block.kind.to_string(),
                        status: "unchanged".into(),
                        original_lines: Some(a.len()),
                        modified_lines: Some(b.len()),
                        changed_lines: 0,
                        first_difference: None,
                    });
                    continue;
                }
                counts.changed += 1;
                let mut changed = 0usize;
                let mut first = None;
                let shared = a.len().min(b.len());
                for index in 0..shared {
                    if a[index] != b[index] {
                        changed += 1;
                        if first.is_none() {
                            first = Some(LinePair {
                                original_line: before_block.first_line + index,
                                modified_line: after_block.first_line + index,
                            });
                        }
                    }
                }
                changed += a.len().abs_diff(b.len());
                if first.is_none() {
                    first = Some(LinePair {
                        original_line: before_block.first_line + shared,
                        modified_line: after_block.first_line + shared,
                    });
                }
                blocks_out.push(BlockDiff {
                    name: after_block.name.clone(),
                    kind: after_block.kind.to_string(),
                    status: "changed".into(),
                    original_lines: Some(a.len()),
                    modified_lines: Some(b.len()),
                    changed_lines: changed,
                    first_difference: first,
                });
            }
            (None, None) => unreachable!(),
        }
    }
    let symbols = symbol_delta(original_text, modified_text)?;
    let mut unified_text = None;
    let mut truncated = false;
    if unified_context.is_some() {
        let a_lines = normalized_lines(original_text);
        let b_lines = normalized_lines(modified_text);
        let a: Vec<&str> = a_lines.iter().map(String::as_str).collect();
        let b: Vec<&str> = b_lines.iter().map(String::as_str).collect();
        let mut out = String::new();
        unified(&a, &b, &mut out, &mut truncated);
        unified_text = Some(out);
    }
    Ok(StructureDiff {
        schema_version: 1,
        original: original.clone(),
        modified: modified.clone(),
        blocks: blocks_out,
        counts,
        symbols,
        unified: unified_text,
        unified_truncated: truncated,
    })
}

/// Compares two script files on disk.
pub fn diff_files(
    original_path: &Path,
    modified_path: &Path,
    unified_context: Option<usize>,
) -> Result<StructureDiff> {
    let original_bytes = std::fs::read(original_path)
        .with_context(|| format!("Cannot read {}", original_path.display()))?;
    let modified_bytes = std::fs::read(modified_path)
        .with_context(|| format!("Cannot read {}", modified_path.display()))?;
    if original_bytes.len() > MAX_SCRIPT || modified_bytes.len() > MAX_SCRIPT {
        bail!("Script file exceeds the 8 MiB limit");
    }
    let original_text =
        String::from_utf8(original_bytes).context("Original script must be UTF-8")?;
    let modified_text =
        String::from_utf8(modified_bytes).context("Modified script must be UTF-8")?;
    let name = |path: &Path| {
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let original = source(&name(original_path), &original_text);
    let modified = source(&name(modified_path), &modified_text);
    diff_texts(
        &original,
        &original_text,
        &modified,
        &modified_text,
        unified_context,
    )
}

/// Entry point for `--script-structure-diff <a.vbs> <b.vbs> [--unified N] [--json <fresh file>]`.
pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    let options = match parse(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_SCRIPT_STRUCTURE_DIFF_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let report = match diff_files(&options.original, &options.modified, options.unified) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("VPX_SCRIPT_STRUCTURE_DIFF_EXECUTION_ERROR: {error:#}");
            return 4;
        }
    };
    let text = match serde_json::to_string_pretty(&report) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("VPX_SCRIPT_STRUCTURE_DIFF_OUTPUT_ERROR: {error}");
            return 4;
        }
    };
    if let Some(path) = &options.json {
        if path.exists() {
            eprintln!(
                "VPX_SCRIPT_STRUCTURE_DIFF_OUTPUT_ERROR: {} already exists",
                path.display()
            );
            return 4;
        }
        if let Err(error) = std::fs::write(path, format!("{text}\n")) {
            eprintln!("VPX_SCRIPT_STRUCTURE_DIFF_OUTPUT_ERROR: {error}");
            return 4;
        }
    }
    println!("{text}");
    let changed = report.counts.added + report.counts.removed + report.counts.changed;
    if changed == 0 { 0 } else { 1 }
}

struct Options {
    original: std::path::PathBuf,
    modified: std::path::PathBuf,
    unified: Option<usize>,
    json: Option<std::path::PathBuf>,
}

fn parse(args: Vec<std::ffi::OsString>) -> Result<Options> {
    let mut args = args.into_iter();
    let mut paths: Vec<std::path::PathBuf> = Vec::new();
    let mut unified = None;
    let mut json = None;
    while let Some(value) = args.next() {
        let text = value
            .into_string()
            .map_err(|_| anyhow::anyhow!("arguments must be Unicode"))?;
        match text.as_str() {
            "--unified" => {
                let count = args
                    .next()
                    .and_then(|value| value.into_string().ok())
                    .ok_or_else(|| anyhow::anyhow!("--unified requires a line count"))?;
                if unified.replace(count.parse::<usize>()?).is_some() {
                    anyhow::bail!("--unified may be supplied once");
                }
            }
            "--json" => {
                let path = args
                    .next()
                    .and_then(|value| value.into_string().ok())
                    .ok_or_else(|| anyhow::anyhow!("--json requires a path"))?;
                if json.replace(std::path::PathBuf::from(path)).is_some() {
                    anyhow::bail!("--json may be supplied once");
                }
            }
            other if other.starts_with("--") => anyhow::bail!("unknown option {other}"),
            other => {
                paths.push(std::path::PathBuf::from(other));
                if paths.len() > 2 {
                    anyhow::bail!("exactly two script paths are accepted");
                }
            }
        }
    }
    let mut paths = paths.into_iter();
    Ok(Options {
        original: paths
            .next()
            .ok_or_else(|| anyhow::anyhow!("two script paths are required"))?,
        modified: paths
            .next()
            .ok_or_else(|| anyhow::anyhow!("two script paths are required"))?,
        unified,
        json,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGINAL: &str = "Option Explicit\r\nConst cGameName = \"acd_170h\"\r\n\
Sub ACDC_Init()\r\n  Controller.Switch(21) = True\r\n  SolCallback(19) = \"SolLFlipper\"\r\nEnd Sub\r\n\
Sub SolLFlipper(Enabled)\r\n  PulseSw 9\r\nEnd Sub\r\n\
Sub Unchanged()\r\n  Dim x\r\nEnd Sub\r\n";

    const CONVERTED: &str = "Option Explicit\r\nConst cGameName = \"acdr_087h\"\r\n\
Sub ACDC_Init()\r\n  Controller.Switch(9) = True\r\n  SolCallback(3) = \"SolLFlipper\"\r\nEnd Sub\r\n\
Sub SolLFlipper(Enabled)\r\n  PulseSw 4\r\nEnd Sub\r\n\
Sub Unchanged()\r\n  Dim x\r\nEnd Sub\r\n\
Sub Added()\r\nEnd Sub\r\n";

    fn sources(a: &str, b: &str) -> (ScriptSource, ScriptSource) {
        (source("a.vbs", a), source("b.vbs", b))
    }

    #[test]
    fn blocks_are_classified_and_the_symbol_delta_lists_renumbered_devices() -> Result<()> {
        let (original, modified) = sources(ORIGINAL, CONVERTED);
        let diff = diff_texts(&original, ORIGINAL, &modified, CONVERTED, None)?;
        let status = |name: &str| {
            diff.blocks
                .iter()
                .find(|block| block.name.eq_ignore_ascii_case(name))
                .map(|block| block.status.clone())
        };
        assert_eq!(status("ACDC_Init").as_deref(), Some("changed"));
        assert_eq!(status("SolLFlipper").as_deref(), Some("changed"));
        assert_eq!(status("Unchanged").as_deref(), Some("unchanged"));
        assert_eq!(status("Added").as_deref(), Some("added"));
        assert_eq!(status("(global)").as_deref(), Some("changed"));
        assert_eq!(diff.counts.added, 1);
        assert_eq!(diff.counts.changed, 3);
        assert_eq!(diff.counts.unchanged, 1);
        let switch = diff
            .symbols
            .iter()
            .find(|delta| delta.kind == "switch")
            .expect("switch delta");
        assert_eq!(switch.added, vec![9]);
        assert_eq!(switch.removed, vec![21]);
        let driver = diff
            .symbols
            .iter()
            .find(|delta| delta.kind == "driver")
            .expect("driver delta");
        assert_eq!(driver.added, vec![3]);
        assert_eq!(driver.removed, vec![19]);
        let init = diff
            .blocks
            .iter()
            .find(|block| block.name == "ACDC_Init")
            .expect("init block");
        assert!(init.first_difference.is_some());
        Ok(())
    }

    #[test]
    fn a_unified_diff_is_bounded_and_identical_scripts_report_no_change() -> Result<()> {
        let (original, modified) = sources(ORIGINAL, CONVERTED);
        let diff = diff_texts(&original, ORIGINAL, &modified, CONVERTED, Some(2))?;
        let text = diff.unified.expect("unified text");
        assert!(text.starts_with("@@"), "{text}");
        assert!(text.contains("-  Controller.Switch(21) = True"), "{text}");
        assert!(text.contains("+  Controller.Switch(9) = True"), "{text}");
        assert!(!diff.unified_truncated);
        let same = diff_texts(&original, ORIGINAL, &original, ORIGINAL, Some(2))?;
        assert_eq!(
            same.counts,
            Counts {
                added: 0,
                removed: 0,
                changed: 0,
                unchanged: same.counts.unchanged
            }
        );
        assert!(same.symbols.is_empty());
        Ok(())
    }

    #[test]
    fn a_removed_block_is_reported_with_its_line_count() -> Result<()> {
        let (original, modified) = sources(CONVERTED, ORIGINAL);
        let diff = diff_texts(&original, CONVERTED, &modified, ORIGINAL, None)?;
        let added = diff
            .blocks
            .iter()
            .find(|block| block.name == "Added")
            .expect("Added block");
        assert_eq!(added.status, "removed");
        assert_eq!(added.original_lines, Some(2));
        Ok(())
    }

    #[test]
    fn symbol_delta_is_not_truncated_at_the_symbol_page_limit() -> Result<()> {
        let mut original = String::from("Sub Big()\r\n");
        for _ in 0..2000 {
            original.push_str("  Controller.Switch(21) = True\r\n");
        }
        original.push_str("  Controller.Switch(22) = True\r\nEnd Sub\r\n");
        let modified = original.replace("Switch(22)", "Switch(8)");
        let (a, b) = sources(&original, &modified);
        let diff = diff_texts(&a, &original, &b, &modified, None)?;
        let switch = diff
            .symbols
            .iter()
            .find(|delta| delta.kind == "switch")
            .expect("switch delta beyond the 2,000-site page limit");
        assert_eq!(switch.added, vec![8]);
        assert_eq!(switch.removed, vec![22]);
        Ok(())
    }
}
