//! Classified observations over exact stream comparisons. Raw container byte
//! differences and unsupported records remain visible.
use crate::{
    change_plan,
    gamedata_records::{self, Record},
    named_diff, semantic_diff,
    table_plan::Property,
};
use anyhow::{Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    path::Path,
    time::SystemTime,
};

const MAX_GAME_DATA: u64 = 32 * 1024 * 1024;
const MAX_STORAGE_ENTRIES: usize = 100_000;
const DETAIL_LIMIT: usize = 100;
pub const EMPTY_CUSTOM_INFO_RULE: &str = "vpxtool_0_40_6_1072_empty_custom_info_tags";
const EMPTY_CUSTOM_INFO: &[u8] = b"\x04\x00\x00\x00ENDB";
const GAME_DATA: &str = "/GameStg/GameData";
const VERSION: &str = "/GameStg/Version";

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Ord, PartialOrd, Deserialize, Serialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    VerifiedNormalization,
    Metadata,
    Semantic,
    Asset,
    Loss,
    Unknown,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct StreamFinding {
    /// Corresponds to the index in native_comparison.changes.
    pub stream_index: usize,
    pub categories: Vec<Category>,
    pub evidence: String,
    pub unknown_remainder: bool,
}

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
pub struct GameDataEvidence {
    pub semantic_tags: Vec<String>,
    pub removed_records: usize,
    pub removed_tags: Vec<String>,
    pub removed_tags_truncated: bool,
    pub unexplained_tags: Vec<String>,
    pub unexplained_tags_total: usize,
    pub tag_sequence_changed: bool,
    pub framing_supported: bool,
    pub unknown_remainder: bool,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct StorageChange {
    pub path: String,
    pub categories: Vec<Category>,
    pub created_changed: bool,
    pub modified_changed: bool,
    pub attributes_changed: bool,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct Evidence {
    pub exact_file_match: bool,
    pub stream_findings: Vec<StreamFinding>,
    pub unassessed_streams: usize,
    pub game_data: Option<GameDataEvidence>,
    pub storage_changes: Vec<StorageChange>,
    pub storage_change_total: usize,
    pub storage_scan_complete: bool,
    pub cfb_version_changed: bool,
    /// The CFB API does not explain byte offsets or unused sectors.
    pub raw_container_encoding_unassessed: bool,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct Comparison {
    pub native: semantic_diff::Comparison,
    pub evidence: Evidence,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct RoundTripComparisons {
    pub base_to_candidate: Comparison,
    pub repeated_candidates: Option<Comparison>,
}

pub fn compare(original: &Path, modified: &Path, vpxtool: &str) -> Result<Comparison> {
    let native = semantic_diff::compare(
        original,
        modified,
        &semantic_diff::Query {
            limit: Some(DETAIL_LIMIT),
            ..Default::default()
        },
    )?;
    let mut left = cfb::open(original)?;
    let mut right = cfb::open(modified)?;
    let asset_catalog = if native
        .changes
        .iter()
        .any(|change| asset_slot(&change.path).is_some())
    {
        named_diff::compare(
            original,
            modified,
            &[named_diff::Kind::Image, named_diff::Kind::Sound],
            &named_diff::Query {
                limit: Some(DETAIL_LIMIT),
                ..Default::default()
            },
        )
        .ok()
    } else {
        None
    };
    let mut game_data = None;
    let mut stream_findings = Vec::with_capacity(native.changes.len());
    for change in &native.changes {
        let (categories, evidence, unknown_remainder) = if change.path_truncated {
            (vec![Category::Unknown], "stream_path_truncated", true)
        } else if (change.change == "removed" && right.exists(&change.path))
            || (change.change == "added" && left.exists(&change.path))
        {
            (
                vec![Category::Unknown],
                "native_path_alias_or_type_change",
                true,
            )
        } else if change.change == "removed" {
            (vec![Category::Loss], "native_stream_removed", false)
        } else if change.path == "/GameStg/CustomInfoTags"
            && change.change == "added"
            && vpxtool == crate::project::VPXTOOL_PINNED_VERSION
            && read_small(&mut left, VERSION, 4).is_some_and(|v| v == 1072u32.to_le_bytes())
            && read_small(&mut right, VERSION, 4).is_some_and(|v| v == 1072u32.to_le_bytes())
            && read_small(&mut right, &change.path, 8)
                .is_some_and(|bytes| bytes == EMPTY_CUSTOM_INFO)
        {
            (
                vec![Category::VerifiedNormalization],
                EMPTY_CUSTOM_INFO_RULE,
                false,
            )
        } else if change.path == GAME_DATA {
            let records = match (
                read_small(&mut left, GAME_DATA, MAX_GAME_DATA),
                read_small(&mut right, GAME_DATA, MAX_GAME_DATA),
            ) {
                (Some(a), Some(b)) => compare_game_data(&a, &b, &native),
                _ => GameDataEvidence {
                    unknown_remainder: true,
                    ..Default::default()
                },
            };
            let mut categories = Vec::new();
            if !records.semantic_tags.is_empty() {
                categories.push(Category::Semantic);
            }
            if records.removed_records > 0 {
                categories.push(Category::Loss);
            }
            if records.unknown_remainder || categories.is_empty() {
                categories.push(Category::Unknown);
            }
            let unknown = categories.contains(&Category::Unknown);
            game_data = Some(records);
            (categories, "gamedata_record_comparison", unknown)
        } else if is_table_metadata(&change.path)
            && (change.before.is_none() || valid_text_stream(&mut left, &change.path))
            && valid_text_stream(&mut right, &change.path)
        {
            (
                vec![Category::Metadata],
                "recognized_table_info_text",
                false,
            )
        } else if let Some(catalog) = &asset_catalog
            && confirms_asset(change, catalog)
        {
            (
                vec![Category::Asset],
                "unique_named_asset_stored_bytes",
                false,
            )
        } else {
            (vec![Category::Unknown], "unclassified_native_stream", true)
        };
        stream_findings.push(StreamFinding {
            stream_index: change.index,
            categories,
            evidence: evidence.into(),
            unknown_remainder,
        });
    }
    let storage = compare_storage(&left, &right);
    let storage_scan_complete = storage.is_some();
    let (storage_changes, storage_change_total) = storage.unwrap_or_default();
    if change_plan::fingerprint(original)? != native.original
        || change_plan::fingerprint(modified)? != native.modified
    {
        bail!("Input changed during round-trip preservation classification");
    }
    let evidence = Evidence {
        exact_file_match: native.exact_file_match,
        unassessed_streams: native.total_changed_streams - native.changes.len(),
        stream_findings,
        game_data,
        storage_changes,
        storage_change_total,
        storage_scan_complete,
        cfb_version_changed: left.version() != right.version(),
        raw_container_encoding_unassessed: !native.exact_file_match,
    };
    Ok(Comparison { native, evidence })
}

fn read_small<F: Read + std::io::Seek>(
    file: &mut cfb::CompoundFile<F>,
    path: &str,
    limit: u64,
) -> Option<Vec<u8>> {
    let stream = file.open_stream(path).ok()?;
    let size = stream.len();
    if size > limit {
        return None;
    }
    let mut bytes = Vec::with_capacity(size as usize);
    stream.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 == size).then_some(bytes)
}

fn is_table_metadata(path: &str) -> bool {
    matches!(
        path.strip_prefix("/TableInfo/"),
        Some(
            "TableName"
                | "AuthorName"
                | "TableVersion"
                | "ReleaseDate"
                | "AuthorEmail"
                | "AuthorWebSite"
                | "TableBlurb"
                | "TableDescription"
                | "TableRules"
                | "TableSaveDate"
                | "TableSaveRev"
        )
    )
}

fn valid_text_stream<F: Read + std::io::Seek>(file: &mut cfb::CompoundFile<F>, path: &str) -> bool {
    read_small(file, path, 64 * 1024).is_some_and(|bytes| {
        let (units, remainder) = bytes.as_chunks::<2>();
        remainder.is_empty()
            && char::decode_utf16(units.iter().copied().map(u16::from_le_bytes))
                .all(|value| value.is_ok())
    })
}

fn asset_slot(path: &str) -> Option<(named_diff::Kind, usize)> {
    let name = path.strip_prefix("/GameStg/")?;
    for (kind, prefix) in [
        (named_diff::Kind::Image, "Image"),
        (named_diff::Kind::Sound, "Sound"),
    ] {
        if let Some(index) = name
            .strip_prefix(prefix)
            .and_then(|value| value.parse::<usize>().ok())
            && name == format!("{prefix}{index}")
        {
            return Some((kind, index));
        }
    }
    None
}

fn confirms_asset(change: &semantic_diff::StreamChange, catalog: &named_diff::Page) -> bool {
    let Some((kind, index)) = asset_slot(&change.path) else {
        return false;
    };
    let matches = |slot: Option<&named_diff::Slot>,
                   fingerprint: Option<&semantic_diff::StreamFingerprint>| {
        match (slot, fingerprint) {
            (Some(slot), Some(expected)) => {
                slot.index == index
                    && !slot.name_truncated
                    && slot.stream.bytes == expected.bytes
                    && slot.stream.sha256 == expected.sha256
            }
            (None, None) => true,
            _ => false,
        }
    };
    catalog.rows.iter().any(|row| {
        row.kind == kind
            && !row.match_name_truncated
            && matches!(row.status.as_str(), "added" | "modified")
            && matches(row.before.as_ref(), change.before.as_ref())
            && matches(row.after.as_ref(), change.after.as_ref())
    })
}

fn tag_text(tag: &[u8; 4]) -> String {
    if tag.iter().all(|byte| byte.is_ascii_graphic()) {
        String::from_utf8_lossy(tag).into_owned()
    } else {
        format!("{:02x}{:02x}{:02x}{:02x}", tag[0], tag[1], tag[2], tag[3])
    }
}

fn compare_game_data(a: &[u8], b: &[u8], native: &semantic_diff::Comparison) -> GameDataEvidence {
    let (Ok(left), Ok(right)) = (gamedata_records::records(a), gamedata_records::records(b)) else {
        return GameDataEvidence {
            unknown_remainder: true,
            ..Default::default()
        };
    };
    let mut explained = BTreeSet::new();
    for (tag, decoded_changed, size) in [
        (*b"CODE", native.script.changed, None),
        (
            *Property::GravityInternal.tag(),
            setting_changed(native, "gravity_internal"),
            Some(4),
        ),
        (
            *Property::Friction.tag(),
            setting_changed(native, "friction"),
            Some(4),
        ),
        (
            *Property::Elasticity.tag(),
            setting_changed(native, "elasticity"),
            Some(4),
        ),
        (
            *Property::ElasticFalloff.tag(),
            setting_changed(native, "elastic_falloff"),
            Some(4),
        ),
        (
            *Property::SlopeMinDeg.tag(),
            setting_changed(native, "slope_min_deg"),
            Some(4),
        ),
        (
            *Property::SlopeMaxDeg.tag(),
            setting_changed(native, "slope_max_deg"),
            Some(4),
        ),
        (
            *Property::GlobalDifficulty.tag(),
            setting_changed(native, "global_difficulty"),
            Some(4),
        ),
    ] {
        if decoded_changed
            && let (Ok(Some(before)), Ok(Some(after))) = (
                gamedata_records::unique(&left, &tag),
                gamedata_records::unique(&right, &tag),
            )
            && size.is_none_or(|size| before.payload.len() == size && after.payload.len() == size)
            && a[before.full.clone()] != b[after.full.clone()]
        {
            explained.insert(tag);
        }
    }
    let left_groups = group_records(a, &left);
    let right_groups = group_records(b, &right);
    let mut removed_records = 0;
    let mut removed_tags = Vec::new();
    let mut removed_tags_truncated = false;
    let mut unexplained_tags = Vec::new();
    let mut unexplained_tags_total = 0;
    let keys: BTreeSet<_> = left_groups.keys().chain(right_groups.keys()).collect();
    for tag in keys {
        let before = left_groups.get(tag).map_or(&[][..], Vec::as_slice);
        let after = right_groups.get(tag).map_or(&[][..], Vec::as_slice);
        if before != after && !explained.contains(tag) {
            unexplained_tags_total += 1;
            if unexplained_tags.len() < DETAIL_LIMIT {
                unexplained_tags.push(tag_text(tag));
            }
        }
        let missing = before.len().saturating_sub(after.len());
        if missing != 0 {
            removed_records += missing;
            if removed_tags.len() < DETAIL_LIMIT {
                removed_tags.push(tag_text(tag));
            } else {
                removed_tags_truncated = true;
            }
        }
    }
    // Keep order and positions, including those of decoded records. A known
    // semantic edit cannot hide a change to another record or record order.
    let tag_sequence_changed = left
        .iter()
        .map(|row| row.tag)
        .ne(right.iter().map(|row| row.tag));
    let unknown_remainder = tag_sequence_changed || unexplained_tags_total > 0;
    GameDataEvidence {
        semantic_tags: explained.iter().map(tag_text).collect(),
        removed_records,
        removed_tags,
        removed_tags_truncated,
        unexplained_tags,
        unexplained_tags_total,
        tag_sequence_changed,
        framing_supported: true,
        unknown_remainder,
    }
}

fn group_records<'a>(data: &'a [u8], records: &[Record]) -> BTreeMap<[u8; 4], Vec<&'a [u8]>> {
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for record in records {
        groups
            .entry(record.tag)
            .or_default()
            .push(&data[record.full.clone()]);
    }
    groups
}

fn setting_changed(native: &semantic_diff::Comparison, name: &str) -> bool {
    native
        .setting_changes
        .iter()
        .any(|change| change.field == name && change.before.is_number() && change.after.is_number())
}

#[derive(PartialEq, Eq)]
struct StorageAttributes {
    creation: SystemTime,
    modification: SystemTime,
    class_id: String,
    state_bits: u32,
}

fn storage_catalog<F>(file: &cfb::CompoundFile<F>) -> Option<BTreeMap<String, StorageAttributes>> {
    let mut catalog = BTreeMap::new();
    for (index, entry) in file.walk().enumerate() {
        if index >= MAX_STORAGE_ENTRIES {
            return None;
        }
        if entry.is_storage() {
            let path = entry.path().to_str()?.replace('\\', "/");
            if path.len() > 1024 {
                return None;
            }
            catalog.insert(
                path,
                StorageAttributes {
                    creation: entry.created(),
                    modification: entry.modified(),
                    class_id: entry.clsid().to_string(),
                    state_bits: entry.state_bits(),
                },
            );
        }
    }
    Some(catalog)
}

fn compare_storage<F>(
    left: &cfb::CompoundFile<F>,
    right: &cfb::CompoundFile<F>,
) -> Option<(Vec<StorageChange>, usize)> {
    let left_entries = storage_catalog(left)?;
    let right_entries = storage_catalog(right)?;
    let keys: BTreeSet<_> = left_entries.keys().chain(right_entries.keys()).collect();
    let mut result = Vec::new();
    let mut total = 0;
    for path in keys {
        let before = left_entries.get(path);
        let after = right_entries.get(path);
        if before == after {
            continue;
        }
        total += 1;
        if result.len() >= DETAIL_LIMIT {
            continue;
        }
        let mut categories = Vec::new();
        let (created_changed, modified_changed, attributes_changed) = match (before, after) {
            (Some(a), Some(b)) => {
                let created = a.creation != b.creation;
                let modified = a.modification != b.modification;
                let attributes = a.class_id != b.class_id || a.state_bits != b.state_bits;
                if created || modified {
                    categories.push(Category::Metadata);
                }
                if attributes {
                    categories.push(Category::Unknown);
                }
                (created, modified, attributes)
            }
            (Some(_), None) if !right.exists(path) => {
                categories.push(Category::Loss);
                (false, false, false)
            }
            _ => {
                categories.push(Category::Unknown);
                (false, false, false)
            }
        };
        result.push(StorageChange {
            path: path.clone(),
            categories,
            created_changed,
            modified_changed,
            attributes_changed,
        });
    }
    Some((result, total))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write};
    use vpin::vpx;

    fn write_stream(path: &Path, stream: &str, bytes: &[u8]) -> Result<()> {
        let mut file = cfb::open_rw(path)?;
        file.create_stream(stream)?.write_all(bytes)?;
        file.flush()?;
        Ok(())
    }

    fn category(report: &Comparison, path: &str) -> Vec<Category> {
        let change = report
            .native
            .changes
            .iter()
            .find(|change| change.path == path)
            .unwrap();
        report
            .evidence
            .stream_findings
            .iter()
            .find(|finding| finding.stream_index == change.index)
            .unwrap()
            .categories
            .clone()
    }

    #[test]
    fn exact_and_empty_custom_info_normalization_are_narrow() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let base = dir.path().join("base.vpx");
        let candidate = dir.path().join("candidate.vpx");
        let stream = "/GameStg/CustomInfoTags";
        vpx::new_minimal_vpx(&base)?;
        {
            let mut file = cfb::open_rw(&base)?;
            if file.is_stream(stream) {
                file.remove_stream(stream)?;
            }
        }
        fs::copy(&base, &candidate)?;
        let pin = crate::project::VPXTOOL_PINNED_VERSION;
        assert!(compare(&base, &candidate, pin)?.evidence.exact_file_match);
        write_stream(&candidate, stream, EMPTY_CUSTOM_INFO)?;
        let known = compare(&base, &candidate, pin)?;
        assert!(
            !known.evidence.exact_file_match && known.evidence.raw_container_encoding_unassessed
        );
        assert_eq!(category(&known, stream), [Category::VerifiedNormalization]);
        assert_eq!(
            category(&compare(&base, &candidate, "0.40.7")?, stream),
            [Category::Unknown]
        );
        assert_eq!(
            category(&compare(&candidate, &base, pin)?, stream),
            [Category::Loss]
        );
        write_stream(&candidate, stream, b"\x04\x00\x00\x00DATA")?;
        assert_eq!(
            category(&compare(&base, &candidate, pin)?, stream),
            [Category::Unknown]
        );
        let alias = "/GameStg/custominfotags";
        write_stream(&base, alias, EMPTY_CUSTOM_INFO)?;
        write_stream(&candidate, stream, EMPTY_CUSTOM_INFO)?;
        let casing = compare(&base, &candidate, pin)?;
        assert_eq!(category(&casing, alias), [Category::Unknown]);
        assert_eq!(category(&casing, stream), [Category::Unknown]);
        Ok(())
    }

    #[test]
    fn semantic_evidence_keeps_unexplained_records_and_measured_loss() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let base = dir.path().join("base.vpx");
        let candidate = dir.path().join("candidate.vpx");
        vpx::new_minimal_vpx(&base)?;
        let mut table = vpx::read(&base)?;
        table.gamedata.friction = 0.2;
        vpx::write(&base, &table)?;
        table.gamedata.friction = 0.5;
        table.set_script("' generated script edit\r\n".into());
        vpx::write(&candidate, &table)?;
        let pin = crate::project::VPXTOOL_PINNED_VERSION;
        let semantic = compare(&base, &candidate, pin)?;
        assert_eq!(category(&semantic, GAME_DATA), [Category::Semantic]);
        assert_eq!(
            semantic.evidence.game_data.unwrap().semantic_tags,
            ["CODE", "FRCT"]
        );
        let mut raw = read_small(&mut cfb::open(&base)?, GAME_DATA, MAX_GAME_DATA).unwrap();
        let terminal = raw.len() - 8;
        raw.splice(
            terminal..terminal,
            gamedata_records::sized(b"ZZZZ", b"opaque bytes")?,
        );
        write_stream(&base, GAME_DATA, &raw)?;
        write_stream(&base, "/GameStg/Opaque", b"preservation fixture")?;
        let result = compare(&base, &candidate, pin)?;
        assert_eq!(
            category(&result, GAME_DATA),
            [Category::Semantic, Category::Loss, Category::Unknown]
        );
        let game = result.evidence.game_data.as_ref().unwrap();
        assert_eq!(game.removed_records, 1);
        assert_eq!(game.removed_tags, ["ZZZZ"]);
        assert_eq!(game.unexplained_tags, ["ZZZZ"]);
        assert!(game.tag_sequence_changed && game.unknown_remainder);
        assert_eq!(category(&result, "/GameStg/Opaque"), [Category::Loss]);
        Ok(())
    }

    #[test]
    fn recognizes_named_asset_and_metadata_but_not_lookalike_streams() -> Result<()> {
        use vpin::vpx::{image::ImageData, pinbinary::PinBinary};
        fn image(red: u8) -> Result<ImageData> {
            let mut data = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
                1,
                1,
                image::Rgb([red, 0, 0]),
            ))
            .write_to(&mut data, image::ImageFormat::Png)?;
            Ok(ImageData {
                name: "Image".into(),
                path: "image.png".into(),
                width: 1,
                height: 1,
                jpeg: Some(PinBinary {
                    name: "Image".into(),
                    path: "image.png".into(),
                    internal_name: None,
                    data: data.into_inner(),
                }),
                ..Default::default()
            })
        }
        let dir = tempfile::tempdir()?;
        let base = dir.path().join("base.vpx");
        let candidate = dir.path().join("candidate.vpx");
        vpx::new_minimal_vpx(&base)?;
        let mut table = vpx::read(&base)?;
        table.add_or_replace_image(image(10)?);
        vpx::write(&base, &table)?;
        table.add_or_replace_image(image(20)?);
        vpx::write(&candidate, &table)?;
        let text: Vec<u8> = "Generated title"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        write_stream(&candidate, "/TableInfo/TableName", &text)?;
        write_stream(&candidate, "/GameStg/Image99", b"unknown")?;
        let report = compare(&base, &candidate, crate::project::VPXTOOL_PINNED_VERSION)?;
        assert_eq!(category(&report, "/GameStg/Image0"), [Category::Asset]);
        assert_eq!(category(&report, "/GameStg/Image99"), [Category::Unknown]);
        assert_eq!(
            category(&report, "/TableInfo/TableName"),
            [Category::Metadata]
        );
        Ok(())
    }

    #[test]
    fn bounds_details_without_clearing_unassessed_streams() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let base = dir.path().join("base.vpx");
        let candidate = dir.path().join("candidate.vpx");
        vpx::new_minimal_vpx(&base)?;
        fs::copy(&base, &candidate)?;
        {
            let mut file = cfb::open_rw(&candidate)?;
            for index in 0..=DETAIL_LIMIT {
                file.create_stream(format!("/GameStg/Extra{index:03}"))?
                    .write_all(b"opaque")?;
            }
            file.flush()?;
        }
        let report = compare(&base, &candidate, crate::project::VPXTOOL_PINNED_VERSION)?;
        assert_eq!(report.native.total_changed_streams, DETAIL_LIMIT + 1);
        assert_eq!(report.native.next_index, Some(DETAIL_LIMIT));
        assert_eq!(report.evidence.unassessed_streams, 1);
        assert!(
            report
                .evidence
                .stream_findings
                .iter()
                .all(|row| row.unknown_remainder)
        );
        Ok(())
    }
}
