//! Selective read-only parsing. No asset decoding or script execution.
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Summary {
    pub schema_version: u32,
    pub format_version: String,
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
}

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
}

pub fn summary(path: &Path) -> Result<Summary> {
    let mut file = vpin::vpx::open(path).context("Cannot open VPX")?;
    let version = file.read_version()?;
    let info = file.read_tableinfo()?;
    let data = file.read_gamedata()?;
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
    Ok(Summary {
        schema_version: 1,
        format_version: version.to_string(),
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
    let mut file = vpin::vpx::open(path).context("Cannot open VPX")?;
    let data = file.read_gamedata()?;
    page(&data.code.string, start, limit, query)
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
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
