//! Read-only structured comparison: exact stream hashes and selected decoded fields.
//! Stream slots are not stable object identities. No scripts are executed.
use crate::{
    apply_plan, assets,
    change_plan::{self, Fingerprint},
};
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
use vpin::vpx;

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Query {
    pub start_index: Option<usize>,
    pub limit: Option<usize>,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StreamFingerprint {
    pub bytes: u64,
    pub sha256: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StreamChange {
    pub index: usize,
    pub path: String,
    pub kind: String,
    pub change: String,
    pub before: Option<StreamFingerprint>,
    pub after: Option<StreamFingerprint>,
    pub path_truncated: bool,
}
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct FieldChange {
    pub field: String,
    pub before: Value,
    pub after: Value,
}
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct ScriptComparison {
    pub changed: bool,
    pub original_sha256: String,
    pub modified_sha256: String,
    pub original_bytes: usize,
    pub modified_bytes: usize,
    pub original_lines: usize,
    pub modified_lines: usize,
    pub first_differing_line: Option<usize>,
}
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Comparison {
    pub schema_version: u32,
    pub comparison_mode: String,
    pub original: Fingerprint,
    pub modified: Fingerprint,
    pub exact_file_match: bool,
    pub original_version: String,
    pub modified_version: String,
    pub script: ScriptComparison,
    pub setting_changes: Vec<FieldChange>,
    pub settings_may_be_truncated: bool,
    pub total_changed_streams: usize,
    pub added_streams: usize,
    pub removed_streams: usize,
    pub modified_streams: usize,
    pub unchanged_streams: usize,
    pub changes: Vec<StreamChange>,
    pub next_index: Option<usize>,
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
fn fingerprint(v: Option<&(u64, String)>) -> Option<StreamFingerprint> {
    v.map(|(bytes, sha256)| StreamFingerprint {
        bytes: *bytes,
        sha256: sha256.clone(),
    })
}
fn kind(path: &Path) -> String {
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
    if name == "GameData" {
        "game_data"
    } else if name.starts_with("GameItem") {
        "game_item_slot"
    } else if name.starts_with("Image") {
        "image_slot"
    } else if name.starts_with("Sound") {
        "sound_slot"
    } else if name.starts_with("Collection") {
        "collection_slot"
    } else if name.starts_with("Font") {
        "font_slot"
    } else {
        "other"
    }
    .into()
}
fn bounded(s: &str) -> (String, bool) {
    let mut end = s.len().min(512);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    (s[..end].into(), end < s.len())
}
fn scripts(a: &str, b: &str) -> ScriptComparison {
    // split_inclusive preserves line endings and trailing-newline differences.
    let mut left = a.split_inclusive('\n');
    let mut right = b.split_inclusive('\n');
    let mut line = 1usize;
    let first = loop {
        match (left.next(), right.next()) {
            (None, None) => break None,
            (x, y) if x == y => line += 1,
            _ => break Some(line),
        }
    };
    ScriptComparison {
        changed: a != b,
        original_sha256: change_plan::sha(a.as_bytes()),
        modified_sha256: change_plan::sha(b.as_bytes()),
        original_bytes: a.len(),
        modified_bytes: b.len(),
        original_lines: a.lines().count(),
        modified_lines: b.lines().count(),
        first_differing_line: first,
    }
}

pub fn compare(original: &Path, modified: &Path, q: &Query) -> Result<Comparison> {
    let limit = q.limit.unwrap_or(50);
    if !(1..=100).contains(&limit) {
        bail!("limit must be 1–100");
    }
    let start = q.start_index.unwrap_or(0);
    let before = change_plan::fingerprint(original)?;
    let after = change_plan::fingerprint(modified)?;
    let a = snapshot(original)?;
    let b = snapshot(modified)?;
    let mut av = vpx::open(original)?;
    let mut bv = vpx::open(modified)?;
    let original_version = av.read_version()?.to_string();
    let modified_version = bv.read_version()?.to_string();
    let ad = av.read_gamedata()?;
    let bd = bv.read_gamedata()?;
    let script = scripts(&ad.code.string, &bd.code.string);
    let left = serde_json::to_value(assets::settings(original)?)?;
    let right = serde_json::to_value(assets::settings(modified)?)?;
    let l = left.as_object().context("Settings must be an object")?;
    let r = right.as_object().context("Settings must be an object")?;
    let settings_may_be_truncated = l.get("truncated").and_then(Value::as_bool).unwrap_or(true)
        || r.get("truncated").and_then(Value::as_bool).unwrap_or(true);
    let mut setting_changes = Vec::new();
    for (field, v) in l {
        if matches!(field.as_str(), "schema_version" | "truncated") {
            continue;
        }
        let other = r.get(field).context("Settings schema mismatch")?;
        if v != other {
            setting_changes.push(FieldChange {
                field: field.clone(),
                before: v.clone(),
                after: other.clone(),
            });
        }
    }
    let keys: BTreeSet<_> = a.keys().chain(b.keys()).collect();
    let (mut added, mut removed, mut changed, mut unchanged) = (0, 0, 0, 0);
    let mut changes = Vec::new();
    let mut total = 0;
    let mut next_index = None;
    for path in keys {
        let old = a.get(path);
        let new = b.get(path);
        if old == new {
            unchanged += 1;
            continue;
        }
        let label = match (old, new) {
            (None, Some(_)) => {
                added += 1;
                "added"
            }
            (Some(_), None) => {
                removed += 1;
                "removed"
            }
            _ => {
                changed += 1;
                "modified"
            }
        };
        let index = total;
        total += 1;
        if index < start {
            continue;
        }
        if changes.len() >= limit {
            if next_index.is_none() {
                next_index = Some(index);
            }
            continue;
        }
        let (display, path_truncated) = bounded(&path.to_string_lossy().replace('\\', "/"));
        changes.push(StreamChange {
            index,
            path: display,
            kind: kind(path),
            change: label.into(),
            before: fingerprint(old),
            after: fingerprint(new),
            path_truncated,
        });
    }
    if change_plan::fingerprint(original)? != before || change_plan::fingerprint(modified)? != after
    {
        bail!("Input changed during comparison");
    }
    Ok(Comparison {
        schema_version: 1,
        comparison_mode: "stream_slot_hashes_and_selected_stored_settings_excluding_mac".into(),
        exact_file_match: before == after,
        original: before,
        modified: after,
        original_version,
        modified_version,
        script,
        setting_changes,
        settings_may_be_truncated,
        total_changed_streams: total,
        added_streams: added,
        removed_streams: removed,
        modified_streams: changed,
        unchanged_streams: unchanged,
        changes,
        next_index,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn comparison_finds_script_and_global_changes_without_mutation() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let a = dir.path().join("a.vpx");
        let b = dir.path().join("b.vpx");
        vpx::new_minimal_vpx(&a)?;
        let mut t = vpx::read(&a)?;
        t.gamedata.friction = 0.3;
        t.set_script("Option Explicit\r\nConst V = 1\r\n".into());
        vpx::write(&a, &t)?;
        t.gamedata.friction = 0.5;
        t.set_script("Option Explicit\r\nConst V = 2\r\n".into());
        vpx::write(&b, &t)?;
        let fa = change_plan::fingerprint(&a)?;
        let fb = change_plan::fingerprint(&b)?;
        let diff = compare(
            &a,
            &b,
            &Query {
                start_index: None,
                limit: Some(1),
            },
        )?;
        assert!(diff.script.changed);
        assert_eq!(diff.script.first_differing_line, Some(2));
        assert!(diff.setting_changes.iter().any(|c| c.field == "friction"));
        assert_eq!(diff.total_changed_streams, 1);
        assert_eq!(diff.changes[0].kind, "game_data");
        assert!(diff.next_index.is_none());
        let same = compare(&a, &a, &Query::default())?;
        assert!(same.exact_file_match && !same.script.changed);
        assert_eq!(same.total_changed_streams, 0);
        assert_eq!(change_plan::fingerprint(&a)?, fa);
        assert_eq!(change_plan::fingerprint(&b)?, fb);
        Ok(())
    }
    #[test]
    fn line_endings_are_part_of_the_comparison() {
        assert_eq!(scripts("a\n", "a").first_differing_line, Some(1));
        assert_eq!(scripts("a\r\n", "a\n").first_differing_line, Some(1));
        assert_eq!(scripts("a\n", "a\nb").first_differing_line, Some(2));
    }
}
