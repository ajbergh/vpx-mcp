//! Compare named catalog entries with unique ASCII-case-insensitive identity.
//! A matched stream hash is evidence of stored equality, not runtime equivalence.
use crate::{
    apply_plan,
    change_plan::{self, Fingerprint},
    semantic_diff::StreamFingerprint,
};
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
use vpin::vpx;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Object,
    Image,
    Sound,
}
impl Kind {
    fn prefix(self) -> &'static str {
        match self {
            Self::Object => "GameItem",
            Self::Image => "Image",
            Self::Sound => "Sound",
        }
    }
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Query {
    pub start_index: Option<usize>,
    pub limit: Option<usize>,
    pub include_unchanged: Option<bool>,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Slot {
    pub index: usize,
    pub name: String,
    pub item_type: Option<String>,
    pub stream: StreamFingerprint,
    pub name_truncated: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Row {
    pub index: usize,
    pub kind: Kind,
    pub status: String,
    pub match_name: String,
    pub match_name_truncated: bool,
    pub before_count: usize,
    pub after_count: usize,
    pub before: Option<Slot>,
    pub after: Option<Slot>,
    pub slot_changed: bool,
    pub type_changed: bool,
}
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Counts {
    pub added: usize,
    pub removed: usize,
    pub modified: usize,
    pub moved_only: usize,
    pub unchanged: usize,
    pub ambiguous: usize,
}
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Page {
    pub schema_version: u32,
    pub comparison_mode: String,
    pub original: Fingerprint,
    pub modified: Fingerprint,
    pub counts: Counts,
    pub matching_rows: usize,
    pub rows: Vec<Row>,
    pub next_index: Option<usize>,
}
struct Item {
    index: usize,
    name: String,
    item_type: Option<String>,
    hash: (u64, String),
}
type Catalog = BTreeMap<(String, String), Vec<Item>>;
fn kind_key(k: Kind) -> String {
    k.prefix().into()
}
fn slot(i: &Item) -> Slot {
    let mut end = i.name.len().min(256);
    while !i.name.is_char_boundary(end) {
        end -= 1;
    }
    Slot {
        index: i.index,
        name: i.name[..end].into(),
        item_type: i.item_type.clone(),
        stream: StreamFingerprint {
            bytes: i.hash.0,
            sha256: i.hash.1.clone(),
        },
        name_truncated: end < i.name.len(),
    }
}
fn catalog(path: &Path, kinds: &[Kind]) -> Result<Catalog> {
    let (_, streams) = apply_plan::snapshot(path)?;
    let mut file = vpx::open(path)?;
    let mut result = Catalog::new();
    for &kind in kinds {
        let entries: Vec<(String, Option<String>)> = match kind {
            Kind::Object => file
                .read_gameitems()?
                .iter()
                .map(|x| (x.name().into(), Some(x.type_name())))
                .collect(),
            Kind::Image => file
                .read_images()?
                .into_iter()
                .map(|x| (x.name, None))
                .collect(),
            Kind::Sound => file
                .read_sounds()?
                .into_iter()
                .map(|x| (x.name, None))
                .collect(),
        };
        for (index, (name, item_type)) in entries.into_iter().enumerate() {
            let path = PathBuf::from(std::path::MAIN_SEPARATOR_STR)
                .join("GameStg")
                .join(format!("{}{index}", kind.prefix()));
            let hash = streams
                .get(&path)
                .context("Catalog slot stream missing")?
                .clone();
            result
                .entry((kind_key(kind), name.to_ascii_lowercase()))
                .or_default()
                .push(Item {
                    index,
                    name,
                    item_type,
                    hash,
                });
        }
    }
    Ok(result)
}
pub fn compare(original: &Path, modified: &Path, kinds: &[Kind], q: &Query) -> Result<Page> {
    let limit = q.limit.unwrap_or(50);
    if !(1..=100).contains(&limit) {
        bail!("limit must be 1–100");
    }
    let start = q.start_index.unwrap_or(0);
    let before = change_plan::fingerprint(original)?;
    let after = change_plan::fingerprint(modified)?;
    let a = catalog(original, kinds)?;
    let b = catalog(modified, kinds)?;
    let keys: BTreeSet<_> = a.keys().chain(b.keys()).collect();
    let mut counts = Counts {
        added: 0,
        removed: 0,
        modified: 0,
        moved_only: 0,
        unchanged: 0,
        ambiguous: 0,
    };
    let mut rows = Vec::new();
    let mut total = 0;
    let mut next_index = None;
    for key in keys {
        let l = a.get(key).map(Vec::as_slice).unwrap_or(&[]);
        let r = b.get(key).map(Vec::as_slice).unwrap_or(&[]);
        // Empty names are not usable identity. Duplicate names are not paired,
        // even when their slot counts happen to agree.
        let ambiguous = key.1.is_empty() || l.len() > 1 || r.len() > 1;
        let (left, right) = if ambiguous {
            (None, None)
        } else {
            (l.first(), r.first())
        };
        let slot_changed = left.zip(right).is_some_and(|(x, y)| x.index != y.index);
        let type_changed = left
            .zip(right)
            .is_some_and(|(x, y)| x.item_type != y.item_type);
        let status = if ambiguous {
            counts.ambiguous += 1;
            "ambiguous"
        } else {
            match (left, right) {
                (None, Some(_)) => {
                    counts.added += 1;
                    "added"
                }
                (Some(_), None) => {
                    counts.removed += 1;
                    "removed"
                }
                (Some(x), Some(y)) if x.hash != y.hash || type_changed => {
                    counts.modified += 1;
                    "modified"
                }
                (Some(_), Some(_)) if slot_changed => {
                    counts.moved_only += 1;
                    "moved_only"
                }
                _ => {
                    counts.unchanged += 1;
                    "unchanged"
                }
            }
        };
        if status == "unchanged" && !q.include_unchanged.unwrap_or(false) {
            continue;
        }
        let index = total;
        total += 1;
        if index < start {
            continue;
        }
        if rows.len() >= limit {
            if next_index.is_none() {
                next_index = Some(index);
            }
            continue;
        }
        let kind = kinds
            .iter()
            .copied()
            .find(|k| kind_key(*k) == key.0)
            .context("Unknown catalog kind")?;
        let mut name_end = key.1.len().min(256);
        while !key.1.is_char_boundary(name_end) {
            name_end -= 1;
        }
        rows.push(Row {
            index,
            kind,
            status: status.into(),
            match_name: key.1[..name_end].into(),
            match_name_truncated: name_end < key.1.len(),
            before_count: l.len(),
            after_count: r.len(),
            before: left.map(slot),
            after: right.map(slot),
            slot_changed,
            type_changed,
        });
    }
    if change_plan::fingerprint(original)? != before || change_plan::fingerprint(modified)? != after
    {
        bail!("Input changed during comparison");
    }
    Ok(Page {
        schema_version: 1,
        comparison_mode: "unique_ascii_case_insensitive_name_and_raw_stream_hash".into(),
        original: before,
        modified: after,
        counts,
        matching_rows: total,
        rows,
        next_index,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use vpin::vpx::gameitem::{GameItemEnum, flipper::Flipper};
    #[test]
    fn named_assets_report_add_remove_move_and_payload_change() -> Result<()> {
        use vpin::vpx::{image::ImageData, pinbinary::PinBinary};
        fn image(name: &str, value: u8) -> Result<ImageData> {
            let mut data = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
                1,
                1,
                image::Rgb([value, 0, 0]),
            ))
            .write_to(&mut data, image::ImageFormat::Png)?;
            Ok(ImageData {
                name: name.into(),
                path: format!("{name}.png"),
                width: 1,
                height: 1,
                jpeg: Some(PinBinary {
                    name: name.into(),
                    path: format!("{name}.png"),
                    internal_name: None,
                    data: data.into_inner(),
                }),
                ..Default::default()
            })
        }
        let dir = tempfile::tempdir()?;
        let a = dir.path().join("a.vpx");
        let b = dir.path().join("b.vpx");
        vpx::new_minimal_vpx(&a)?;
        vpx::new_minimal_vpx(&b)?;
        let mut left = vpx::read(&a)?;
        let mut right = vpx::read(&b)?;
        for (name, value) in [("Moved", 1), ("Changed", 2), ("Removed", 3)] {
            left.add_or_replace_image(image(name, value)?);
        }
        for (name, value) in [("Changed", 9), ("Moved", 1), ("Added", 4)] {
            right.add_or_replace_image(image(name, value)?);
        }
        vpx::write(&a, &left)?;
        vpx::write(&b, &right)?;
        let p = compare(
            &a,
            &b,
            &[Kind::Image],
            &Query {
                limit: Some(2),
                ..Default::default()
            },
        )?;
        assert_eq!(p.counts.added, 1);
        assert_eq!(p.counts.removed, 1);
        assert_eq!(p.counts.modified, 1);
        assert_eq!(p.counts.moved_only, 1);
        assert_eq!(p.next_index, Some(2));
        let second = compare(
            &a,
            &b,
            &[Kind::Image],
            &Query {
                start_index: p.next_index,
                limit: Some(2),
                ..Default::default()
            },
        )?;
        assert_eq!(second.rows.len(), 2);
        assert!(second.next_index.is_none());
        Ok(())
    }
    #[test]
    fn unique_names_detect_modification_and_duplicate_ambiguity() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let a = dir.path().join("a.vpx");
        let b = dir.path().join("b.vpx");
        vpx::new_minimal_vpx(&a)?;
        let mut table = vpx::read(&a)?;
        let mut f = Flipper::default();
        f.name = "Left".into();
        f.strength = 2000.0;
        table.add_game_item(GameItemEnum::Flipper(f.clone()));
        vpx::write(&a, &table)?;
        // Use fresh table with same named object and distinct stored strength.
        vpx::new_minimal_vpx(&b)?;
        let mut changed = vpx::read(&b)?;
        f.strength = 2300.0;
        changed.add_game_item(GameItemEnum::Flipper(f.clone()));
        vpx::write(&b, &changed)?;
        let p = compare(&a, &b, &[Kind::Object], &Query::default())?;
        assert_eq!(p.counts.modified, 1);
        assert_eq!(p.rows[0].before.as_ref().unwrap().name, "Left");
        f.name = "LEFT".into();
        changed.add_game_item(GameItemEnum::Flipper(f));
        vpx::write(&b, &changed)?;
        let p = compare(&a, &b, &[Kind::Object], &Query::default())?;
        assert_eq!(p.counts.ambiguous, 1);
        assert_eq!(p.rows[0].after_count, 2);
        assert!(p.rows[0].after.is_none());
        Ok(())
    }
}
