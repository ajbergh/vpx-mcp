//! Selective read-only parsing. No asset decoding or script execution.
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::Path;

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

fn validate(start: usize, limit: usize, query: Option<&str>) -> Result<()> {
    if start == 0 || !(1..=200).contains(&limit) {
        bail!("start_line must be at least 1; limit must be 1–200");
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
    let (script, warnings) =
        crate::gamedata_resilience::read_script(path).context("Cannot read script")?;
    let mut page = page(&script, start, limit, query)?;
    page.warnings = crate::gamedata_resilience::warnings(warnings);
    Ok(page)
}

pub(crate) fn page(
    script: &str,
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
        lines,
        next_line,
        warnings: Vec::new(),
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
    fn bounds_and_validates() -> Result<()> {
        let s = "a".repeat(1023) + "é";
        let p = page(&s, 1, 1, None)?;
        assert_eq!(p.lines[0].text.len(), 1023);
        assert!(p.lines[0].truncated);
        assert!(page("", 0, 1, None).is_err());
        assert!(page("", 1, 201, None).is_err());
        assert!(page("", 1, 1, Some(" ")).is_err());
        assert!(page("", 1, 1, None)?.lines.is_empty());
        Ok(())
    }
}
