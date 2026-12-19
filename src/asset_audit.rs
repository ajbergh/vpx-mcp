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

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct ImageStorageSummary {
    pub linked_images: usize,
    pub images_with_inline_payload: usize,
    pub images_with_zero_stored_dimension: usize,
    pub unlinked_images_without_inline_payload: usize,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct SoundFormatCount {
    pub format_tag: u16,
    pub channels: u16,
    pub sample_rate_hz: u32,
    pub bits_per_sample: u16,
    pub count: usize,
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct SoundStorageSummary {
    pub sounds_with_empty_payload: usize,
    pub min_payload_bytes: Option<usize>,
    pub max_payload_bytes: Option<usize>,
    pub total_payload_bytes: u64,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct SoundReferenceSummary {
    pub script_analysis_status: String,
    pub candidate_assessment_status: String,
    pub script_scan_error: Option<String>,
    pub observed_literal_sound_calls: usize,
    pub observed_dynamic_sound_calls: usize,
    pub unmatched_literal_sound_calls: usize,
    pub ambiguous_literal_sound_calls: usize,
    pub unassessed_sound_names: usize,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct MaterialTypeCount {
    pub material_type: i32,
    pub count: usize,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Report {
    pub schema_version: u32,
    pub source: Fingerprint,
    pub image_count: usize,
    pub sound_count: usize,
    pub material_count: usize,
    pub image_storage: ImageStorageSummary,
    pub sound_storage: SoundStorageSummary,
    pub sound_format_profiles: Vec<SoundFormatCount>,
    pub sound_format_profiles_truncated: bool,
    pub sounds_without_wav_header: usize,
    pub sound_references: SoundReferenceSummary,
    pub material_storage: String,
    pub material_type_counts: Vec<MaterialTypeCount>,
    pub static_reference_edges: usize,
    pub duplicate_payload_groups: Vec<DuplicatePayload>,
    pub potentially_unreferenced_images: Vec<UnreferencedCandidate>,
    pub potentially_unreferenced_materials: Vec<UnreferencedCandidate>,
    pub potentially_unreferenced_sounds: Vec<UnreferencedCandidate>,
    pub unassessed_truncated_image_names: usize,
    pub unassessed_truncated_material_names: usize,
    pub limitations: Vec<String>,
}

const MAX_SOUND_FORMAT_PROFILES: usize = 64;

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

fn sound_reference_candidates(
    script: &str,
    rows: &[(usize, String, bool)],
) -> (SoundReferenceSummary, Vec<UnreferencedCandidate>) {
    let mut name_counts = HashMap::new();
    for (_, name, truncated) in rows {
        if !truncated {
            *name_counts
                .entry(name.to_ascii_lowercase())
                .or_insert(0usize) += 1;
        }
    }

    let mut references = HashMap::new();
    let mut summary = SoundReferenceSummary {
        script_analysis_status: "complete".into(),
        candidate_assessment_status: "literal_scan_complete".into(),
        script_scan_error: None,
        observed_literal_sound_calls: 0,
        observed_dynamic_sound_calls: 0,
        unmatched_literal_sound_calls: 0,
        ambiguous_literal_sound_calls: 0,
        unassessed_sound_names: rows.iter().filter(|(_, _, truncated)| *truncated).count(),
    };
    let scan_result = crate::script_analysis::visit_links(script, |_, _, link| {
        let crate::script_analysis::Link::Api {
            api,
            literal,
            literal_kind,
            ..
        } = link
        else {
            return;
        };
        if !api.eq_ignore_ascii_case("PlaySound") && !api.eq_ignore_ascii_case("StopSound") {
            return;
        }
        let Some(name) = literal.filter(|name| !name.is_empty() && literal_kind == Some("string"))
        else {
            summary.observed_dynamic_sound_calls += 1;
            return;
        };
        summary.observed_literal_sound_calls += 1;
        match name_counts
            .get(&name.to_ascii_lowercase())
            .copied()
            .unwrap_or(0)
        {
            0 => summary.unmatched_literal_sound_calls += 1,
            1 => {
                *references
                    .entry(name.to_ascii_lowercase())
                    .or_insert(0usize) += 1
            }
            _ => summary.ambiguous_literal_sound_calls += 1,
        }
    });

    if let Err(error) = scan_result {
        summary.script_analysis_status = "incomplete".into();
        summary.candidate_assessment_status = "incomplete_script_scan".into();
        summary.script_scan_error = Some(error.to_string());
        summary.unassessed_sound_names = rows.len();
        return (summary, Vec::new());
    }
    if summary.observed_dynamic_sound_calls > 0 {
        summary.candidate_assessment_status = "incomplete_dynamic_calls".into();
        summary.unassessed_sound_names = rows.len();
        return (summary, Vec::new());
    }

    let mut candidates = Vec::new();
    for (index, name, truncated) in rows {
        if *truncated {
            continue;
        }
        let normalized = name.to_ascii_lowercase();
        match name_counts.get(&normalized).copied().unwrap_or(0) {
            0 => continue,
            1 if references.get(&normalized).copied().unwrap_or(0) == 0 => {
                candidates.push(UnreferencedCandidate {
                    kind: "sound".into(),
                    index: *index,
                    name: name.clone(),
                    truncated_name: false,
                    certainty: "no_matching_literal_sound_call".into(),
                });
            }
            1 => {}
            _ => summary.unassessed_sound_names += 1,
        }
    }
    (summary, candidates)
}

pub fn audit(path: &Path) -> Result<Report> {
    let source = change_plan::fingerprint(path)?;
    let mut file = vpx::open(path).context("Cannot open VPX")?;
    let images = file.read_images()?;
    let sounds = file.read_sounds()?;
    let script = file.read_gamedata()?.code.string;
    let duplicate_payload_groups = duplicate_groups(&images, &sounds);
    let image_count = images.len();
    let sound_count = sounds.len();
    drop(file);

    let (references, static_reference_edges) = reference_counts(path)?;
    let mut image_rows = Vec::new();
    let mut image_storage = ImageStorageSummary::default();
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
        for row in page.entries {
            image_storage.linked_images += usize::from(row.linked);
            let has_inline_payload =
                row.encoded_bytes.unwrap_or(0) > 0 || row.lzw_bytes.unwrap_or(0) > 0;
            image_storage.images_with_inline_payload += usize::from(has_inline_payload);
            image_storage.images_with_zero_stored_dimension +=
                usize::from(row.stored_width == 0 || row.stored_height == 0);
            image_storage.unlinked_images_without_inline_payload +=
                usize::from(!row.linked && !has_inline_payload);
            image_rows.push((row.index, row.name, row.truncated));
        }
    }
    let mut sound_format_counts = BTreeMap::new();
    let mut sound_storage = SoundStorageSummary::default();
    let mut sounds_without_wav_header = 0usize;
    let mut sound_rows = Vec::new();
    let mut sound_start = Some(0);
    while let Some(start_index) = sound_start {
        let page = assets::sounds(
            path,
            &AssetQuery {
                start_index: Some(start_index),
                limit: Some(PAGE_SIZE),
                ..Default::default()
            },
        )?;
        sound_start = page.next_index;
        for sound in page.entries {
            sound_rows.push((sound.index, sound.name, sound.truncated));
            sound_storage.sounds_with_empty_payload += usize::from(sound.payload_bytes == 0);
            sound_storage.min_payload_bytes = Some(
                sound_storage
                    .min_payload_bytes
                    .map_or(sound.payload_bytes, |minimum| {
                        minimum.min(sound.payload_bytes)
                    }),
            );
            sound_storage.max_payload_bytes = Some(
                sound_storage
                    .max_payload_bytes
                    .map_or(sound.payload_bytes, |maximum| {
                        maximum.max(sound.payload_bytes)
                    }),
            );
            sound_storage.total_payload_bytes = sound_storage
                .total_payload_bytes
                .checked_add(
                    u64::try_from(sound.payload_bytes)
                        .context("Sound payload size is not representable")?,
                )
                .context("Sound payload total exceeds supported range")?;
            if let Some(header) = sound.wav_header {
                *sound_format_counts
                    .entry((
                        header.format_tag,
                        header.channels,
                        header.sample_rate_hz,
                        header.bits_per_sample,
                    ))
                    .or_insert(0usize) += 1;
            } else {
                sounds_without_wav_header += 1;
            }
        }
    }
    let sound_format_profiles_truncated = sound_format_counts.len() > MAX_SOUND_FORMAT_PROFILES;
    let sound_format_profiles = sound_format_counts
        .into_iter()
        .take(MAX_SOUND_FORMAT_PROFILES)
        .map(
            |((format_tag, channels, sample_rate_hz, bits_per_sample), count)| SoundFormatCount {
                format_tag,
                channels,
                sample_rate_hz,
                bits_per_sample,
                count,
            },
        )
        .collect();

    let mut material_rows = Vec::new();
    let mut material_type_counts = BTreeMap::new();
    let mut material_storage = None;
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
        if material_storage
            .as_ref()
            .is_some_and(|storage| storage != &page.source)
        {
            bail!("Material storage representation changed during asset audit");
        }
        material_storage = Some(page.source);
        for row in page.entries {
            *material_type_counts
                .entry(row.material_type)
                .or_insert(0usize) += 1;
            material_rows.push((row.index, row.name, row.truncated));
        }
    }
    let material_count = material_rows.len();
    if change_plan::fingerprint(path)? != source {
        bail!("Source changed during asset audit");
    }

    let (potentially_unreferenced_images, unassessed_truncated_image_names) =
        candidates(Kind::Image, image_rows, &references);
    let (potentially_unreferenced_materials, unassessed_truncated_material_names) =
        candidates(Kind::Material, material_rows, &references);
    let (sound_references, potentially_unreferenced_sounds) =
        sound_reference_candidates(&script, &sound_rows);
    let material_type_counts = material_type_counts
        .into_iter()
        .map(|(material_type, count)| MaterialTypeCount {
            material_type,
            count,
        })
        .collect();

    Ok(Report {
        schema_version: 1,
        source,
        image_count,
        sound_count,
        material_count,
        image_storage,
        sound_storage,
        sound_format_profiles,
        sound_format_profiles_truncated,
        sounds_without_wav_header,
        sound_references,
        material_storage: material_storage.unwrap_or_else(|| "unavailable".into()),
        material_type_counts,
        static_reference_edges,
        duplicate_payload_groups,
        potentially_unreferenced_images,
        potentially_unreferenced_materials,
        potentially_unreferenced_sounds,
        unassessed_truncated_image_names,
        unassessed_truncated_material_names,
        limitations: vec![
            "Duplicate groups require exact stored payload bytes and representation; they do not imply perceptual equality or safe removal.".into(),
            "Unreferenced results use stored references only; scripts, dynamic names, external files and runtime use may still depend on a candidate.".into(),
            "Sound candidates are based only on literal PlaySound/StopSound calls; dynamic calls, helper indirection, external scripts and runtime use may still depend on a candidate.".into(),
            "No sound candidates are emitted when script parsing fails or dynamic sound calls are present; check sound_references.candidate_assessment_status and script_scan_error.".into(),
            "Entries with names truncated for bounded display are omitted from unreferenced-candidate matching; their counts are reported separately.".into(),
            "Image dimensions and inline-payload presence and sound/material profiles are stored metadata observations, not validity or quality judgments.".into(),
            "Sound payload sizes are stored-byte counts; they do not estimate decoded memory or playback quality.".into(),
            "At most 64 distinct WAV metadata profiles are returned; sound_format_profiles_truncated reports omitted profiles.".into(),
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
        table.set_script(
            "Sub SoundTest()\r\n PlaySound \"Bell A\"\r\n SomeItem.Image = \"Fir\" & \"st\"\r\nEnd Sub\r\n"
                .into(),
        );
        vpx::write(&path, &table)?;
        let before = change_plan::fingerprint(&path)?;

        let report = audit(&path)?;
        assert_eq!(report.image_count, 2);
        assert_eq!(report.sound_count, 2);
        assert_eq!(report.image_storage.images_with_inline_payload, 2);
        assert_eq!(report.image_storage.images_with_zero_stored_dimension, 2);
        assert_eq!(
            report.image_storage.unlinked_images_without_inline_payload,
            0
        );
        assert_eq!(
            report
                .sound_format_profiles
                .iter()
                .map(|profile| profile.count)
                .sum::<usize>(),
            2
        );
        assert_eq!(report.sounds_without_wav_header, 0);
        assert_eq!(report.sound_references.script_analysis_status, "complete");
        assert_eq!(report.sound_references.observed_literal_sound_calls, 1);
        assert_eq!(report.sound_references.observed_dynamic_sound_calls, 0);
        assert_eq!(report.potentially_unreferenced_sounds.len(), 1);
        assert_eq!(report.potentially_unreferenced_sounds[0].name, "Bell B");
        assert_eq!(report.sound_storage.sounds_with_empty_payload, 0);
        assert_eq!(report.sound_storage.min_payload_bytes, Some(3));
        assert_eq!(report.sound_storage.max_payload_bytes, Some(3));
        assert_eq!(report.sound_storage.total_payload_bytes, 6);
        assert_eq!(report.duplicate_payload_groups.len(), 2);
        assert_eq!(report.potentially_unreferenced_images.len(), 2);
        let computed_name_candidate = report
            .potentially_unreferenced_images
            .iter()
            .find(|candidate| candidate.name == "First")
            .context("Computed-name image candidate missing")?;
        assert_eq!(
            computed_name_candidate.certainty,
            "potentially_unreferenced"
        );
        assert!(report.limitations.iter().any(|limitation| {
            limitation.contains("dynamic names") && limitation.contains("may still depend")
        }));
        assert_eq!(report.potentially_unreferenced_materials.len(), 1);
        assert_eq!(report.material_storage, "modern_combined");
        assert_eq!(
            report
                .material_type_counts
                .iter()
                .map(|profile| profile.count)
                .sum::<usize>(),
            report.material_count
        );
        assert_eq!(report.source, before);
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }

    #[test]
    fn refuses_sound_candidates_for_ambiguous_names_or_incomplete_scripts() {
        let rows = vec![(0, "Bell".into(), false)];
        let (dynamic, candidates) = sound_reference_candidates("PlaySound soundName", &rows);
        assert!(candidates.is_empty());
        assert_eq!(
            dynamic.candidate_assessment_status,
            "incomplete_dynamic_calls"
        );
        assert_eq!(dynamic.unassessed_sound_names, 1);

        let rows = vec![(0, "Bell".into(), false), (1, "BELL".into(), false)];
        let (ambiguous, candidates) = sound_reference_candidates("", &rows);
        assert!(candidates.is_empty());
        assert_eq!(ambiguous.unassessed_sound_names, 2);

        let oversized_script = "x".repeat(8 * 1024 * 1024 + 1);
        let rows = vec![(0, "Bell".into(), false)];
        let (incomplete, candidates) = sound_reference_candidates(&oversized_script, &rows);
        assert!(candidates.is_empty());
        assert_eq!(incomplete.script_analysis_status, "incomplete");
        assert_eq!(
            incomplete.candidate_assessment_status,
            "incomplete_script_scan"
        );
        assert!(incomplete.script_scan_error.is_some());
        assert_eq!(incomplete.unassessed_sound_names, 1);
    }
}
