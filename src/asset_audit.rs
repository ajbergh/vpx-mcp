use crate::{
    assets::{self, AssetQuery},
    change_plan::{self, Fingerprint},
    references::{self, Kind, ReferenceQuery},
};
use anyhow::{Context, Result, bail};
use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
};
use vpin::vpx;

const PAGE_SIZE: usize = 100;

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct PayloadMember {
    pub index: usize,
    pub name: String,
    pub truncated_name: bool,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct DuplicatePayload {
    pub kind: String,
    pub representation: String,
    pub payload_sha256: String,
    pub payload_bytes: usize,
    pub assets: Vec<PayloadMember>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct UnreferencedCandidate {
    pub kind: String,
    pub index: usize,
    pub name: String,
    pub truncated_name: bool,
    pub certainty: String,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Report {
    pub schema_version: u32,
    pub source: Fingerprint,
    pub image_count: usize,
    pub sound_count: usize,
    pub material_count: usize,
    pub static_reference_edges: usize,
    pub duplicate_payload_groups: Vec<DuplicatePayload>,
    pub potentially_unreferenced_images: Vec<UnreferencedCandidate>,
    pub potentially_unreferenced_materials: Vec<UnreferencedCandidate>,
    pub unassessed_truncated_image_names: usize,
    pub unassessed_truncated_material_names: usize,
    pub limitations: Vec<String>,
}

fn display_name(name: &str) -> (String, bool) {
    let mut end = name.len().min(256);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    (name[..end].to_owned(), end < name.len())
}

fn duplicate_groups(
    images: &[vpx::image::ImageData],
    sounds: &[vpx::sound::SoundData],
) -> Vec<DuplicatePayload> {
    let mut payloads: BTreeMap<(String, String, String, usize), Vec<PayloadMember>> =
        BTreeMap::new();
    for (index, image) in images.iter().enumerate() {
        if let Some(encoded) = &image.jpeg {
            if !encoded.data.is_empty() {
                let key = (
                    "image".into(),
                    "encoded".into(),
                    change_plan::sha(&encoded.data),
                    encoded.data.len(),
                );
                let (name, truncated_name) = display_name(&image.name);
                payloads.entry(key).or_default().push(PayloadMember {
                    index,
                    name,
                    truncated_name,
                });
            }
        }
        if let Some(bitmap) = &image.bits {
            if !bitmap.lzw_compressed_data.is_empty() {
                let key = (
                    "image".into(),
                    "lzw_bitmap".into(),
                    change_plan::sha(&bitmap.lzw_compressed_data),
                    bitmap.lzw_compressed_data.len(),
                );
                let (name, truncated_name) = display_name(&image.name);
                payloads.entry(key).or_default().push(PayloadMember {
                    index,
                    name,
                    truncated_name,
                });
            }
        }
    }
    for (index, sound) in sounds.iter().enumerate() {
        if !sound.data.is_empty() {
            let key = (
                "sound".into(),
                "stored_payload".into(),
                change_plan::sha(&sound.data),
                sound.data.len(),
            );
            let (name, truncated_name) = display_name(&sound.name);
            payloads.entry(key).or_default().push(PayloadMember {
                index,
                name,
                truncated_name,
            });
        }
    }
    payloads
        .into_iter()
        .filter_map(
            |((kind, representation, payload_sha256, payload_bytes), assets)| {
                (assets.len() > 1).then_some(DuplicatePayload {
                    kind,
                    representation,
                    payload_sha256,
                    payload_bytes,
                    assets,
                })
            },
        )
        .collect()
}

fn reference_counts(path: &Path) -> Result<(HashMap<(Kind, String), usize>, usize)> {
    let mut counts = HashMap::new();
    let mut cursor = Some(0);
    let mut edge_count = 0usize;
    while let Some(start_index) = cursor {
        let page = references::graph(
            path,
            &ReferenceQuery {
                start_index: Some(start_index),
                limit: Some(PAGE_SIZE),
                ..Default::default()
            },
        )?;
        if page.next_index.is_some_and(|next| next <= start_index) {
            bail!("Reference graph pagination did not advance");
        }
        edge_count = page.matching_edges;
        for edge in page.edges {
            *counts
                .entry((edge.target_kind, edge.target_name.to_ascii_lowercase()))
                .or_default() += 1;
        }
        cursor = page.next_index;
    }
    Ok((counts, edge_count))
}

fn candidates(
    kind: Kind,
    rows: impl IntoIterator<Item = (usize, String, bool)>,
    counts: &HashMap<(Kind, String), usize>,
) -> (Vec<UnreferencedCandidate>, usize) {
    let mut candidates = Vec::new();
    let mut unassessed = 0;
    for (index, name, truncated_name) in rows {
        if truncated_name {
            unassessed += 1;
            continue;
        }
        if counts
            .get(&(kind, name.to_ascii_lowercase()))
            .copied()
            .unwrap_or(0)
            == 0
        {
            candidates.push(UnreferencedCandidate {
                kind: match kind {
                    Kind::Image => "image",
                    Kind::Material => "material",
                    _ => unreachable!("only image and material candidates are requested"),
                }
                .into(),
                index,
                name,
                truncated_name,
                certainty: "potentially_unreferenced".into(),
            });
        }
    }
    (candidates, unassessed)
}

pub fn audit(path: &Path) -> Result<Report> {
    let source = change_plan::fingerprint(path)?;
    let mut file = vpx::open(path).context("Cannot open VPX")?;
    let images = file.read_images()?;
    let sounds = file.read_sounds()?;
    let duplicate_payload_groups = duplicate_groups(&images, &sounds);
    let image_count = images.len();
    let sound_count = sounds.len();
    drop(file);

    let (references, static_reference_edges) = reference_counts(path)?;
    let mut image_rows = Vec::new();
    let mut image_start = Some(0);
    while let Some(start_index) = image_start {
        let page = assets::images(
            path,
            &AssetQuery {
                start_index: Some(start_index),
                limit: Some(PAGE_SIZE),
                ..Default::default()
            },
        )?;
        image_start = page.next_index;
        image_rows.extend(
            page.entries
                .into_iter()
                .map(|row| (row.index, row.name, row.truncated)),
        );
    }
    let mut material_rows = Vec::new();
    let mut material_start = Some(0);
    while let Some(start_index) = material_start {
        let page = assets::materials(
            path,
            &AssetQuery {
                start_index: Some(start_index),
                limit: Some(PAGE_SIZE),
                ..Default::default()
            },
        )?;
        material_start = page.next_index;
        material_rows.extend(
            page.entries
                .into_iter()
                .map(|row| (row.index, row.name, row.truncated)),
        );
    }
    let material_count = material_rows.len();
    if change_plan::fingerprint(path)? != source {
        bail!("Source changed during asset audit");
    }

    let (potentially_unreferenced_images, unassessed_truncated_image_names) =
        candidates(Kind::Image, image_rows, &references);
    let (potentially_unreferenced_materials, unassessed_truncated_material_names) =
        candidates(Kind::Material, material_rows, &references);

    Ok(Report {
        schema_version: 1,
        source,
        image_count,
        sound_count,
        material_count,
        static_reference_edges,
        duplicate_payload_groups,
        potentially_unreferenced_images,
        potentially_unreferenced_materials,
        unassessed_truncated_image_names,
        unassessed_truncated_material_names,
        limitations: vec![
            "Duplicate groups require exact stored payload bytes and representation; they do not imply perceptual equality or safe removal.".into(),
            "Unreferenced results use stored references only; scripts, dynamic names, external files and runtime use may still depend on a candidate.".into(),
            "Entries with names truncated for bounded display are omitted from unreferenced-candidate matching; their counts are reported separately.".into(),
            "No asset is modified or deleted.".into(),
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use vpin::vpx::{
        image::ImageData,
        material::Material,
        sound::{OutputTarget, SoundData, WaveForm},
    };

    #[test]
    fn reports_exact_payload_duplicates_and_candidate_references_read_only() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("assets.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        for name in ["First", "Second"] {
            table.add_or_replace_image(ImageData {
                name: name.into(),
                path: format!("{name}.png"),
                jpeg: Some(vpin::vpx::pinbinary::PinBinary {
                    name: name.into(),
                    path: format!("{name}.png"),
                    internal_name: None,
                    data: vec![1, 2, 3, 4],
                }),
                ..Default::default()
            });
        }
        for name in ["Bell A", "Bell B"] {
            table.sounds.push(SoundData {
                name: name.into(),
                path: format!("{name}.wav"),
                wave_form: WaveForm::default(),
                data: vec![5, 6, 7],
                internal_name: String::new(),
                fade: 0,
                volume: 0,
                balance: 0,
                output_target: OutputTarget::Table,
            });
        }
        table.gamedata.sounds_size = table.sounds.len() as u32;
        let mut material = Material::default();
        material.name = "Unused".into();
        table.gamedata.materials = Some(vec![material]);
        vpx::write(&path, &table)?;
        let before = change_plan::fingerprint(&path)?;

        let report = audit(&path)?;
        assert_eq!(report.image_count, 2);
        assert_eq!(report.sound_count, 2);
        assert_eq!(report.duplicate_payload_groups.len(), 2);
        assert_eq!(report.potentially_unreferenced_images.len(), 2);
        assert_eq!(report.potentially_unreferenced_materials.len(), 1);
        assert_eq!(report.source, before);
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }
}
