//! Visual Pinball 10.9 reference: vpx-mcp's own knowledge base of how upstream
//! VPX works, embedded in the binary and served through
//! `vpx_read_vpinball_reference`.
//!
//! The chapters under `docs/vpinball/` are hand-written summaries of the
//! upstream `vpinball/vpinball` `docs/` folder at a pinned commit; `api.md` and
//! `upstream.json` are generated from that commit by `scripts/vpinball_docs.py`.
//! The upstream text itself is not copied — its licence cannot be adopted by
//! this MIT repository (see `docs/vpinball/README.md`). Nothing here touches a
//! table, the network or the player: it is static reference text.
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::Serialize;

pub const UPSTREAM_REPOSITORY: &str = "https://github.com/vpinball/vpinball";
pub const UPSTREAM_COMMIT: &str = "e1e5aeaee36e3db37aeb1190cb6dc9a5a55ef779";

const MAX_LIMIT: usize = 200;
const DEFAULT_LIMIT: usize = 50;
const MAX_SNIPPET_CHARS: usize = 240;
const MAX_QUERY_CHARS: usize = 120;

const NOTE: &str = "vpx-mcp's own summaries of the upstream Visual Pinball 10.9 documentation at the pinned commit, not the upstream text. Static reference: it executes nothing, reads no table and makes no claim about a particular table.";

struct Chapter {
    id: &'static str,
    title: &'static str,
    text: &'static str,
}

const CHAPTERS: &[Chapter] = &[
    Chapter {
        id: "overview",
        title: "10.9 overview: flavours, version identity, file layout, settings, command line, frontend, Live UI, views",
        text: include_str!("../docs/vpinball/overview.md"),
    },
    Chapter {
        id: "physics",
        title: "Physics: engine and units, 10.8 vs 10.9 profile, recommended values, nudging, plunger input, latency",
        text: include_str!("../docs/vpinball/physics.md"),
    },
    Chapter {
        id: "rendering",
        title: "Lights and lightmaps, reflection probes, flashers and displays, HDR, stereo, VR/AR, mobile",
        text: include_str!("../docs/vpinball/rendering.md"),
    },
    Chapter {
        id: "scripting",
        title: "Script model, events, globals, materials/sound/DMD, VPM core scripts, 10.9 script changes",
        text: include_str!("../docs/vpinball/scripting.md"),
    },
    Chapter {
        id: "api",
        title: "Script API surface: properties, types, access and method signatures (generated)",
        text: include_str!("../docs/vpinball/api.md"),
    },
    Chapter {
        id: "formats",
        title: "Table files: .vpx, VPZ pack layout, asset sidecars, meshes, cache and companion folders",
        text: include_str!("../docs/vpinball/formats.md"),
    },
    Chapter {
        id: "changelog",
        title: "10.9.0 release digest: breaking changes, features, fixes, script changes",
        text: include_str!("../docs/vpinball/changelog.md"),
    },
];

#[derive(Debug, Serialize, JsonSchema)]
pub struct ChapterInfo {
    pub id: String,
    pub title: String,
    pub lines: usize,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Entry {
    pub chapter: String,
    pub line: usize,
    pub text: String,
    pub truncated: bool,
    /// Nearest heading at or above the entry, for search hits.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heading: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ReferencePage {
    pub schema_version: u32,
    pub analysis_mode: String,
    pub source: String,
    pub upstream_repository: String,
    pub upstream_commit: String,
    pub upstream_docs_url: String,
    pub note: String,
    pub chapters: Vec<ChapterInfo>,
    pub chapter: Option<String>,
    pub total_lines: Option<usize>,
    pub total_matches: Option<usize>,
    pub entries: Vec<Entry>,
    /// Continue a chapter read with this start_line, or null when complete.
    pub next_line: Option<usize>,
    /// Search hits were cut at `limit`: narrow the query or add a chapter.
    pub truncated: bool,
}

fn chapter_ids() -> String {
    CHAPTERS
        .iter()
        .map(|chapter| chapter.id)
        .collect::<Vec<_>>()
        .join(", ")
}

fn chapter_by_id(id: &str) -> Result<&'static Chapter> {
    let wanted = id.trim().to_ascii_lowercase();
    CHAPTERS
        .iter()
        .find(|chapter| chapter.id == wanted)
        .with_context(|| {
            format!(
                "unknown chapter '{}'; chapters are {}",
                id.trim(),
                chapter_ids()
            )
        })
}

fn snippet(line: &str) -> (String, bool) {
    let trimmed = line.trim();
    let truncated = trimmed.chars().count() > MAX_SNIPPET_CHARS;
    let mut text: String = trimmed.chars().take(MAX_SNIPPET_CHARS).collect();
    if truncated {
        text.push('…');
    }
    (text, truncated)
}

fn heading_of(line: &str) -> Option<String> {
    let trimmed = line.trim_start();
    if !trimmed.starts_with('#') {
        return None;
    }
    let heading = trimmed.trim_start_matches('#').trim();
    (!heading.is_empty()).then(|| heading.to_string())
}

fn read_chapter(
    chapter: &'static Chapter,
    start_line: usize,
    limit: usize,
) -> Result<(Vec<Entry>, usize, Option<usize>)> {
    let lines: Vec<&str> = chapter.text.lines().collect();
    let total = lines.len();
    if start_line > total && total > 0 {
        bail!(
            "start_line {} is beyond the {total} lines of chapter '{}'",
            start_line,
            chapter.id
        );
    }
    let mut entries = Vec::new();
    let mut next_line = None;
    for (index, line) in lines.iter().enumerate().skip(start_line.saturating_sub(1)) {
        if entries.len() == limit {
            next_line = Some(index + 1);
            break;
        }
        if line.trim().is_empty() {
            continue;
        }
        let (text, truncated) = snippet(line);
        entries.push(Entry {
            chapter: chapter.id.to_string(),
            line: index + 1,
            text,
            truncated,
            heading: None,
        });
    }
    Ok((entries, total, next_line))
}

fn search_chapters(
    terms: &[String],
    chapter: Option<&'static Chapter>,
    start_line: usize,
    limit: usize,
) -> (Vec<Entry>, usize, bool) {
    let chapters: Vec<&'static Chapter> = match chapter {
        Some(chapter) => vec![chapter],
        None => CHAPTERS.iter().collect(),
    };
    let mut matches = 0usize;
    let mut entries = Vec::new();
    let mut truncated = false;
    for chapter in chapters {
        let mut heading: Option<String> = None;
        for (index, line) in chapter.text.lines().enumerate() {
            let number = index + 1;
            if let Some(found) = heading_of(line) {
                heading = Some(found);
            }
            if number < start_line {
                continue;
            }
            let lower = line.to_ascii_lowercase();
            if !terms.iter().all(|term| lower.contains(term.as_str())) {
                continue;
            }
            matches += 1;
            if entries.len() == limit {
                truncated = true;
                continue;
            }
            let (text, cut) = snippet(line);
            entries.push(Entry {
                chapter: chapter.id.to_string(),
                line: number,
                text,
                truncated: cut,
                heading: heading.clone(),
            });
        }
    }
    (entries, matches, truncated)
}

/// Reads one chapter or searches the chapters.
///
/// * `chapter` alone reads that chapter from `start_line` (1-based).
/// * `query` searches every chapter (or only `chapter`, from `start_line`):
///   ASCII case-insensitive; every whitespace-separated word must appear on the
///   same line.
pub fn page(
    chapter: Option<&str>,
    query: Option<&str>,
    start_line: Option<usize>,
    limit: Option<usize>,
) -> Result<ReferencePage> {
    let limit = limit.unwrap_or(DEFAULT_LIMIT);
    if !(1..=MAX_LIMIT).contains(&limit) {
        bail!("limit must be 1–{MAX_LIMIT}");
    }
    let start_line = start_line.unwrap_or(1);
    if start_line == 0 {
        bail!("start_line is 1-based");
    }
    if chapter.is_none() && query.is_none() {
        bail!("give 'chapter' to read a chapter or 'query' to search the reference");
    }
    if chapter.is_none() && start_line > 1 {
        bail!("start_line needs a chapter to start from");
    }
    let chapter_ref = match chapter {
        Some(id) => Some(chapter_by_id(id)?),
        None => None,
    };
    let query = match query {
        Some(query) => {
            let trimmed = query.trim();
            if trimmed.is_empty() || trimmed.chars().count() > MAX_QUERY_CHARS {
                bail!("query must be between 1 and {MAX_QUERY_CHARS} characters");
            }
            Some(trimmed)
        }
        None => None,
    };
    let chapters = CHAPTERS
        .iter()
        .map(|chapter| ChapterInfo {
            id: chapter.id.to_string(),
            title: chapter.title.to_string(),
            lines: chapter.text.lines().count(),
        })
        .collect();
    let (entries, total_lines, total_matches, next_line, truncated) = if let Some(query) = query {
        let terms: Vec<String> = query
            .split_whitespace()
            .map(|term| term.to_ascii_lowercase())
            .collect();
        let (entries, matches, truncated) = search_chapters(&terms, chapter_ref, start_line, limit);
        (entries, None, Some(matches), None, truncated)
    } else {
        let (entries, total, next_line) = read_chapter(
            chapter_ref.expect("chapter or query was required"),
            start_line,
            limit,
        )?;
        (entries, Some(total), None, next_line, false)
    };
    Ok(ReferencePage {
        schema_version: 1,
        analysis_mode:
            "embedded reference summary (vpx-mcp's own text, not the upstream documents)"
                .to_string(),
        source:
            "docs/vpinball in vpx-mcp, derived from vpinball/vpinball docs at the pinned commit"
                .to_string(),
        upstream_repository: UPSTREAM_REPOSITORY.to_string(),
        upstream_commit: UPSTREAM_COMMIT.to_string(),
        upstream_docs_url: format!("{UPSTREAM_REPOSITORY}/tree/{UPSTREAM_COMMIT}/docs"),
        note: NOTE.to_string(),
        chapters,
        chapter: chapter_ref.map(|chapter| chapter.id.to_string()),
        total_lines,
        total_matches,
        entries,
        next_line,
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_chapter_is_embedded_and_cites_its_source() -> Result<()> {
        let ids: Vec<&str> = CHAPTERS.iter().map(|chapter| chapter.id).collect();
        assert_eq!(
            ids,
            [
                "overview",
                "physics",
                "rendering",
                "scripting",
                "api",
                "formats",
                "changelog"
            ]
        );
        for chapter in CHAPTERS {
            assert!(
                chapter.text.lines().count() > 20,
                "chapter {} is suspiciously short",
                chapter.id
            );
            assert!(
                chapter.text.starts_with("# "),
                "chapter {} has no title",
                chapter.id
            );
            assert!(
                chapter.text.contains("vpinball/vpinball"),
                "chapter {} does not cite its upstream source",
                chapter.id
            );
        }
        assert!(page(None, None, None, None).is_err());
        Ok(())
    }

    #[test]
    fn the_api_index_covers_every_element() -> Result<()> {
        let api = CHAPTERS
            .iter()
            .find(|chapter| chapter.id == "api")
            .expect("api chapter");
        for element in [
            "## Globals",
            "## Ball",
            "## Bumper",
            "## Decal",
            "## EMReel",
            "## Flasher",
            "## Flipper",
            "## Gate",
            "## Kicker",
            "## Light",
            "## Plunger",
            "## Primitive",
            "## Ramp",
            "## Rubber",
            "## Spinner",
            "## Table",
            "## Target",
            "## Textbox",
            "## Timer",
            "## Trigger",
            "## Wall",
        ] {
            assert!(api.text.contains(element), "missing {element}");
        }
        assert!(api.text.contains("| Strength | float | read/write |"));
        assert!(api.text.contains("- `RotateToEnd()`"));
        Ok(())
    }

    #[test]
    fn reading_a_chapter_pages_by_line() -> Result<()> {
        let first = page(Some("physics"), None, None, Some(5))?;
        assert_eq!(first.chapter.as_deref(), Some("physics"));
        assert_eq!(first.entries.len(), 5);
        let total = first.total_lines.expect("total lines");
        assert!(total > 50);
        let next = first.next_line.expect("more lines");
        assert!(next > 1);
        let second = page(Some("physics"), None, Some(next), Some(5))?;
        assert!(second.entries[0].line >= next);
        assert_ne!(first.entries[0].text, second.entries[0].text);
        // Reading past the end is an invalid request, not an empty page.
        assert!(page(Some("physics"), None, Some(total + 1), None).is_err());
        // Chapter ids are case-insensitive.
        assert_eq!(
            page(Some("PHYSICS"), None, None, None)?.chapter.as_deref(),
            Some("physics")
        );
        Ok(())
    }

    #[test]
    fn searching_returns_the_matching_lines_with_their_heading() -> Result<()> {
        let hits = page(None, Some("gate height 56"), None, None)?;
        assert!(hits.total_matches.unwrap_or(0) >= 1);
        let hit = &hits.entries[0];
        assert_eq!(hit.chapter, "physics");
        assert!(hit.text.to_ascii_lowercase().contains("height 56"));
        assert!(
            hit.heading
                .as_deref()
                .is_some_and(|heading| !heading.is_empty()),
            "a hit carries its nearest heading"
        );
        // Terms are ANDed, case-insensitively, and restricted to one chapter.
        let scoped = page(Some("physics"), Some("GATE height 56"), None, None)?;
        assert!(scoped.total_matches.unwrap_or(0) >= 1);
        assert!(
            scoped
                .entries
                .iter()
                .all(|entry| entry.chapter == "physics")
        );
        let none = page(None, Some("zebra crossing"), None, None)?;
        assert_eq!(none.total_matches, Some(0));
        assert!(none.entries.is_empty());
        // Hits are cut at the limit and reported as truncated.
        let cut = page(None, Some("vpx"), None, Some(3))?;
        assert_eq!(cut.entries.len(), 3);
        assert!(cut.truncated);
        assert!(cut.total_matches.unwrap_or(0) > 3);
        Ok(())
    }

    #[test]
    fn invalid_requests_are_refused() {
        assert!(page(Some("nope"), None, None, None).is_err());
        assert!(page(None, Some("   "), None, None).is_err());
        assert!(page(None, Some("vpx"), Some(4), None).is_err());
        assert!(page(Some("physics"), None, Some(0), None).is_err());
        assert!(page(Some("physics"), None, None, Some(0)).is_err());
        assert!(page(Some("physics"), None, None, Some(MAX_LIMIT + 1)).is_err());
        assert!(page(None, Some(&"x".repeat(MAX_QUERY_CHARS + 1)), None, None).is_err());
    }

    #[test]
    fn the_page_identifies_its_source() -> Result<()> {
        let page = page(Some("overview"), None, None, None)?;
        assert_eq!(page.schema_version, 1);
        assert_eq!(page.upstream_commit, UPSTREAM_COMMIT);
        assert_eq!(page.chapters.len(), 7);
        assert!(page.upstream_docs_url.contains(UPSTREAM_COMMIT));
        assert!(page.note.contains("not the upstream text"));
        assert!(
            page.entries
                .iter()
                .all(|entry| !entry.truncated || entry.text.ends_with('…'))
        );
        Ok(())
    }
}
