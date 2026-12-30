//! Selective read-only parsing. No asset decoding or script execution.
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;

/// Default and maximum chunk sizes for `vpx_get_script` (decoded UTF-8 bytes).
pub const DEFAULT_SCRIPT_CHUNK: usize = 256 * 1024;
pub const MAX_SCRIPT_CHUNK: usize = 512 * 1024;
/// Maximum lines one `vpx_read_script_page` call returns.
pub const MAX_SCRIPT_PAGE_LINES: usize = 2000;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct LineEndings {
    pub crlf: usize,
    pub lf: usize,
    pub cr: usize,
    /// `crlf`, `lf`, `cr`, `mixed` or `none`.
    pub style: String,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct ScriptMetadata {
    /// Decoded UTF-8 text byte length.
    pub decoded_bytes: usize,
    /// Exact stored script byte length.
    pub stored_bytes: usize,
    /// Decoded text line count.
    pub lines: usize,
    /// SHA-256 of the decoded UTF-8 text.
    pub decoded_sha256: String,
    /// SHA-256 of the exact stored bytes.
    pub stored_sha256: String,
    /// `utf-8` or `latin-1`: the encoding the stored bytes had in the table.
    pub encoding: String,
    pub line_endings: LineEndings,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct ScriptChunk {
    pub schema_version: u32,
    pub metadata: ScriptMetadata,
    /// Byte offset in the decoded UTF-8 text where this chunk starts.
    pub offset: usize,
    /// Requested maximum byte length of this chunk.
    pub limit: usize,
    /// Decoded text from `offset`; may be shorter than `limit`.
    pub text: String,
    /// Continue with this offset, or null when complete.
    pub next_offset: Option<usize>,
    /// True when this chunk is the last one.
    pub complete: bool,
    #[serde(default)]
    pub warnings: Vec<crate::gamedata_resilience::GamedataWarning>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct ExportedScript {
    pub schema_version: u32,
    /// Exported file name relative to `VPX_OUTPUT_ROOT`.
    pub file: String,
    /// Bytes written: the exact stored script bytes.
    pub bytes: usize,
    pub metadata: ScriptMetadata,
    /// True when the table was read through a repaired temporary copy.
    #[serde(default)]
    pub warnings: Vec<crate::gamedata_resilience::GamedataWarning>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Summary {
    pub schema_version: u32,
    pub format_version: String,
    /// Stored `GameStg/Version` number, for example 1072 or 1080.
    pub format_version_number: u32,
    /// True only for the table formats this project constructs and verifies
    /// (1072 and 1080). Other readable formats are reported but not claimed.
    pub format_version_supported: bool,
    pub table_name: Option<String>,
    pub author_name: Option<String>,
    pub table_version: Option<String>,
    pub metadata_truncated: bool,
    pub stored_game_items: u32,
    pub stored_images: u32,
    pub stored_sounds: u32,
    pub stored_collections: u32,
    pub stored_fonts: u32,
    pub editor_locked: bool,
    pub script_bytes: usize,
    pub script_lines: usize,
    /// `GameData` anomalies that were repaired while reading; empty for a
    /// canonical table. A repaired script is longer than the stored length
    /// field, never shorter.
    #[serde(default)]
    pub warnings: Vec<crate::gamedata_resilience::GamedataWarning>,
    /// A sidecar `<table>.vbs` beside the table; Visual Pinball loads it
    /// instead of the embedded script.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidecar_script: Option<crate::sidecar_script::SidecarScript>,
}

/// Formats this project constructs, patches and verifies.
pub const SUPPORTED_FORMAT_VERSIONS: [u32; 2] = [1072, 1080];

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct ScriptLine {
    pub line: usize,
    pub text: String,
    pub truncated: bool,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct ScriptPage {
    pub schema_version: u32,
    pub total_lines: usize,
    /// Decoded script metadata (byte lengths, SHA-256, encoding, line endings).
    pub metadata: ScriptMetadata,
    pub lines: Vec<ScriptLine>,
    /// Continue with this start_line, or null when complete.
    pub next_line: Option<usize>,
    /// `GameData` anomalies that were repaired while reading the script; empty
    /// for a canonical table.
    #[serde(default)]
    pub warnings: Vec<crate::gamedata_resilience::GamedataWarning>,
}

pub fn summary(path: &Path) -> Result<Summary> {
    let mut file = vpin::vpx::open(path).context("Cannot open VPX")?;
    let version = file.read_version()?;
    let info = file.read_tableinfo()?;
    let (data, warnings) =
        crate::gamedata_resilience::read_gamedata(path).context("Cannot read GameData")?;
    let warnings = crate::gamedata_resilience::warnings(warnings);
    let mut metadata_truncated = false;
    let mut trim = |value: Option<String>| {
        value.map(|s| {
            let (text, truncated) = bounded(&s);
            metadata_truncated |= truncated;
            text
        })
    };
    let table_name = trim(info.table_name);
    let author_name = trim(info.author_name);
    let table_version = trim(info.table_version);
    let format_version_number = version.u32();
    Ok(Summary {
        schema_version: 1,
        format_version: version.to_string(),
        format_version_number,
        format_version_supported: SUPPORTED_FORMAT_VERSIONS.contains(&format_version_number),
        table_name,
        author_name,
        table_version,
        metadata_truncated,
        stored_game_items: data.gameitems_size,
        stored_images: data.images_size,
        stored_sounds: data.sounds_size,
        stored_collections: data.collections_size,
        stored_fonts: data.fonts_size,
        editor_locked: data.locked.unwrap_or(0) & 1 != 0,
        script_bytes: data.code.string.len(),
        script_lines: data.code.string.lines().count(),
        warnings,
        sidecar_script: crate::sidecar_script::find(path),
    })
}

fn bounded(text: &str) -> (String, bool) {
    if text.len() <= 1024 {
        return (text.to_owned(), false);
    }
    let mut end = 1024;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (text[..end].to_owned(), true)
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub fn line_endings(script: &str) -> LineEndings {
    let bytes = script.as_bytes();
    let mut crlf = 0usize;
    let mut lf = 0usize;
    let mut cr = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'\r' if bytes.get(index + 1) == Some(&b'\n') => {
                crlf += 1;
                index += 2;
            }
            b'\r' => {
                cr += 1;
                index += 1;
            }
            b'\n' => {
                lf += 1;
                index += 1;
            }
            _ => index += 1,
        }
    }
    let styles = [crlf > 0, lf > 0, cr > 0]
        .into_iter()
        .filter(|used| *used)
        .count();
    let style = match styles {
        0 => "none",
        1 if crlf > 0 => "crlf",
        1 if lf > 0 => "lf",
        1 => "cr",
        _ => "mixed",
    };
    LineEndings {
        crlf,
        lf,
        cr,
        style: style.to_string(),
    }
}

fn script_metadata(script: &str, stored: &[u8], encoding: &str) -> ScriptMetadata {
    ScriptMetadata {
        decoded_bytes: script.len(),
        stored_bytes: stored.len(),
        lines: script.lines().count(),
        decoded_sha256: sha256_hex(script.as_bytes()),
        stored_sha256: sha256_hex(stored),
        encoding: encoding.to_string(),
        line_endings: line_endings(script),
    }
}

pub fn read_script_parts(
    path: &Path,
) -> Result<(
    String,
    ScriptMetadata,
    Vec<crate::gamedata_resilience::GamedataWarning>,
)> {
    let (script, warnings) = vpxtool::gamedata_resilience::read_script_with_encoding(path)
        .context("Cannot read script")?;
    let metadata = script_metadata(&script.text, &script.stored_bytes, script.encoding);
    Ok((
        script.text,
        metadata,
        crate::gamedata_resilience::warnings(warnings),
    ))
}

fn validate(start: usize, limit: usize, query: Option<&str>) -> Result<()> {
    if start == 0 || !(1..=MAX_SCRIPT_PAGE_LINES).contains(&limit) {
        bail!("start_line must be at least 1; limit must be 1–{MAX_SCRIPT_PAGE_LINES}");
    }
    if let Some(q) = query {
        if q.trim().is_empty() || q.len() > 256 || q.contains(['\r', '\n']) {
            bail!("Query must contain 1–256 bytes on a single line");
        }
    }
    Ok(())
}

pub fn script(path: &Path, start: usize, limit: usize, query: Option<&str>) -> Result<ScriptPage> {
    validate(start, limit, query)?;
    let (script, metadata, warnings) = read_script_parts(path)?;
    let mut page = page_with_metadata(&script, metadata, start, limit, query)?;
    page.warnings = warnings;
    Ok(page)
}

pub(crate) fn page(
    script: &str,
    start: usize,
    limit: usize,
    query: Option<&str>,
) -> Result<ScriptPage> {
    let metadata = script_metadata(script, script.as_bytes(), "utf-8");
    page_with_metadata(script, metadata, start, limit, query)
}

fn page_with_metadata(
    script: &str,
    metadata: ScriptMetadata,
    start: usize,
    limit: usize,
    query: Option<&str>,
) -> Result<ScriptPage> {
    validate(start, limit, query)?;
    if script.len() > 16 * 1024 * 1024 {
        bail!("Decoded script exceeds 16 MiB inspection limit");
    }
    let query = query.map(str::to_ascii_lowercase);
    let mut lines = Vec::new();
    let mut next_line = None;
    for (index, line) in script.lines().enumerate().skip(start - 1) {
        if let Some(q) = &query {
            if !line.to_ascii_lowercase().contains(q.as_str()) {
                continue;
            }
        }
        if lines.len() == limit {
            next_line = Some(index + 1);
            break;
        }
        let (text, truncated) = bounded(line);
        lines.push(ScriptLine {
            line: index + 1,
            text,
            truncated,
        });
    }
    Ok(ScriptPage {
        schema_version: 1,
        total_lines: script.lines().count(),
        metadata,
        lines,
        next_line,
        warnings: Vec::new(),
    })
}

/// Reads one byte-offset chunk of the embedded script with unambiguous metadata.
pub fn script_chunk(path: &Path, offset: usize, limit: usize) -> Result<ScriptChunk> {
    if limit == 0 || limit > MAX_SCRIPT_CHUNK {
        bail!("limit must be 1–{MAX_SCRIPT_CHUNK} bytes");
    }
    let (script, metadata, warnings) = read_script_parts(path)?;
    if offset > script.len() {
        bail!(
            "offset {offset} exceeds the decoded script length {}",
            script.len()
        );
    }
    if !script.is_char_boundary(offset) {
        bail!("offset {offset} is not a UTF-8 character boundary in the decoded script");
    }
    let mut end = offset.saturating_add(limit).min(script.len());
    while !script.is_char_boundary(end) {
        end -= 1;
    }
    let next_offset = (end < script.len()).then_some(end);
    Ok(ScriptChunk {
        schema_version: 1,
        metadata,
        offset,
        limit,
        text: script[offset..end].to_string(),
        next_offset,
        complete: next_offset.is_none(),
        warnings,
    })
}

/// Writes the exact stored script bytes to a fresh file and returns digests.
pub fn export_script(table: &Path, out: &Path) -> Result<ExportedScript> {
    let (script, warnings) = vpxtool::gamedata_resilience::read_script_with_encoding(table)
        .context("Cannot read script")?;
    let metadata = script_metadata(&script.text, &script.stored_bytes, script.encoding);
    if out.exists() {
        bail!("{} already exists", out.display());
    }
    if let Some(parent) = out.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Cannot create {}", parent.display()))?;
    }
    std::fs::write(out, &script.stored_bytes)
        .with_context(|| format!("Cannot write {}", out.display()))?;
    Ok(ExportedScript {
        schema_version: 1,
        file: out
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        bytes: script.stored_bytes.len(),
        metadata,
        warnings: crate::gamedata_resilience::warnings(warnings),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str, build: impl FnOnce(&mut vpin::vpx::VPX)) -> Result<std::path::PathBuf> {
        let dir = tempfile::tempdir()?;
        let path = dir.keep().join(name);
        vpin::vpx::new_minimal_vpx(&path).context("minimal table")?;
        let mut table = vpin::vpx::read(&path).context("read minimal table")?;
        build(&mut table);
        vpin::vpx::write(&path, &table).context("write fixture")?;
        Ok(path)
    }

    #[test]
    fn missing_metadata_stays_null_instead_of_being_guessed() -> Result<()> {
        let path = fixture("Blank.vpx", |_| {})?;
        let summary = summary(&path)?;
        assert_eq!(summary.table_name, None);
        assert_eq!(summary.author_name, None);
        assert_eq!(summary.table_version, None);
        assert!(!summary.metadata_truncated);
        assert_eq!(summary.format_version_number, 1072);
        assert_eq!(summary.format_version, "10.72");
        assert!(summary.format_version_supported);
        assert_eq!(summary.stored_game_items, 0);
        assert_eq!(summary.script_bytes, 0);
        assert_eq!(summary.script_lines, 0);
        assert!(summary.sidecar_script.is_none());
        Ok(())
    }

    #[test]
    fn summary_reports_a_sidecar_script_beside_the_table() -> Result<()> {
        let path = fixture("Shadowed.vpx", |_| {})?;
        let sidecar = path.with_extension("vbs");
        std::fs::write(&sidecar, b"Option Explicit\r\n")?;
        let summary = summary(&path)?;
        let found = summary.sidecar_script.expect("sidecar script");
        assert_eq!(found.file, "Shadowed.vbs");
        assert_eq!(found.bytes, 17);
        let expected = crate::change_plan::sha(b"Option Explicit\r\n");
        assert_eq!(found.sha256.as_deref(), Some(expected.as_str()));
        Ok(())
    }

    #[test]
    fn long_metadata_is_truncated_and_flagged() -> Result<()> {
        let path = fixture("Long.vpx", |table| {
            table.info.table_name = Some("x".repeat(2000));
            table.info.author_name = Some("A".repeat(1024));
            table.info.table_version = Some("1.0".to_owned());
        })?;
        let summary = summary(&path)?;
        assert!(summary.metadata_truncated);
        assert_eq!(summary.table_name.as_deref().map(str::len), Some(1024));
        assert_eq!(summary.author_name.as_deref().map(str::len), Some(1024));
        assert_eq!(summary.table_version.as_deref(), Some("1.0"));
        Ok(())
    }

    #[test]
    fn unsupported_format_version_is_readable_but_not_claimed() -> Result<()> {
        let path = fixture("Future.vpx", |table| {
            table.version = vpin::vpx::version::Version::new(1200);
            table.info.table_name = Some("Future".to_owned());
        })?;
        let found = summary(&path)?;
        assert_eq!(found.format_version_number, 1200);
        assert!(!found.format_version_supported);
        assert_eq!(found.format_version, "12");
        assert_eq!(found.table_name.as_deref(), Some("Future"));
        for supported in SUPPORTED_FORMAT_VERSIONS {
            let path = fixture("Supported.vpx", |table| {
                table.version = vpin::vpx::version::Version::new(supported);
            })?;
            assert!(summary(&path)?.format_version_supported, "{supported}");
        }
        Ok(())
    }

    #[test]
    fn search_paginates_source_lines() -> Result<()> {
        let s = "Sub Test()\r\n PlaySound \"a\"\r\nEnd Sub\r\n playsound \"b\"\r\n";
        let p = page(s, 1, 1, Some("PLAYSOUND"))?;
        assert_eq!(p.total_lines, 4);
        assert_eq!(p.lines[0].line, 2);
        assert_eq!(p.next_line, Some(4));
        let p = page(s, 4, 1, Some("PlaySound"))?;
        assert_eq!(p.lines[0].line, 4);
        assert_eq!(p.next_line, None);
        Ok(())
    }

    #[test]
    fn metadata_reports_bytes_digests_encoding_and_line_endings() -> Result<()> {
        let path = fixture("LineEndings.vpx", |table| {
            table.set_script("Option Explicit\r\nDim x\nDim y\rDim z".to_string());
        })?;
        let chunk = script_chunk(&path, 0, MAX_SCRIPT_CHUNK)?;
        assert_eq!(
            chunk.metadata.decoded_bytes,
            "Option Explicit\r\nDim x\nDim y\rDim z".len()
        );
        assert_eq!(chunk.metadata.stored_bytes, chunk.metadata.decoded_bytes);
        assert_eq!(chunk.metadata.lines, 3);
        assert_eq!(chunk.metadata.encoding, "utf-8");
        assert_eq!(chunk.metadata.line_endings.crlf, 1);
        assert_eq!(chunk.metadata.line_endings.lf, 1);
        assert_eq!(chunk.metadata.line_endings.cr, 1);
        assert_eq!(chunk.metadata.line_endings.style, "mixed");
        assert_eq!(
            chunk.metadata.decoded_sha256,
            crate::change_plan::sha(chunk.text.as_bytes())
        );
        assert!(chunk.complete && chunk.next_offset.is_none());
        Ok(())
    }

    #[test]
    fn large_scripts_page_without_truncation_and_export_exact_bytes() -> Result<()> {
        let lines = 10_000usize;
        let script_text = (0..lines)
            .map(|index| {
                format!("' line {index:05} padding padding padding padding padding padding\r\n")
            })
            .collect::<String>();
        assert!(script_text.len() > 512 * 1024);
        let path = fixture("Large.vpx", |table| {
            table.set_script(script_text.clone());
        })?;
        let mut offset = 0usize;
        let mut rebuilt = String::new();
        let mut pages = 0usize;
        loop {
            let chunk = script_chunk(&path, offset, MAX_SCRIPT_CHUNK)?;
            rebuilt.push_str(&chunk.text);
            pages += 1;
            match chunk.next_offset {
                Some(next) => {
                    assert!(next > offset);
                    offset = next;
                }
                None => {
                    assert!(chunk.complete);
                    break;
                }
            }
            assert!(pages < 20, "paging did not terminate");
        }
        assert_eq!(rebuilt, script_text);
        assert!(pages >= 2, "a >512 KiB script must span multiple chunks");
        let page = script(&path, 1, MAX_SCRIPT_PAGE_LINES, None)?;
        assert_eq!(page.total_lines, lines);
        assert_eq!(page.lines.len(), MAX_SCRIPT_PAGE_LINES);
        assert_eq!(page.next_line, Some(MAX_SCRIPT_PAGE_LINES + 1));
        assert_eq!(
            page.metadata.decoded_sha256,
            crate::change_plan::sha(script_text.as_bytes())
        );

        let out = tempfile::tempdir()?.path().join("exported.vbs");
        let exported = export_script(&path, &out)?;
        assert_eq!(exported.bytes, script_text.len());
        assert_eq!(
            exported.metadata.decoded_sha256,
            crate::change_plan::sha(script_text.as_bytes())
        );
        assert_eq!(std::fs::read(&out)?, script_text.as_bytes());
        assert!(script_chunk(&path, script_text.len() + 1, 10).is_err());
        Ok(())
    }

    #[test]
    fn bounds_and_validates() -> Result<()> {
        let s = "a".repeat(1023) + "é";
        let p = page(&s, 1, 1, None)?;
        assert_eq!(p.lines[0].text.len(), 1023);
        assert!(p.lines[0].truncated);
        assert!(page("", 0, 1, None).is_err());
        assert!(page("", 1, MAX_SCRIPT_PAGE_LINES + 1, None).is_err());
        assert!(page("", 1, 1, Some(" ")).is_err());
        assert!(page("", 1, 1, None)?.lines.is_empty());
        Ok(())
    }
}
