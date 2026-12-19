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

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct ImageContentSummary {
    pub encoded_payloads: usize,
    pub validated_payloads: usize,
    pub unvalidated_payloads: usize,
    pub stored_dimension_mismatches: usize,
    pub skipped_unknown_formats: usize,
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct SoundContentSummary {
    pub nonempty_payloads: usize,
    pub validated_pcm_payloads: usize,
    pub not_validated_by_pcm_policy: usize,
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

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct MaterialParameterSummary {
    pub finite_values: usize,
    pub values_not_reported: usize,
    pub minimum: Option<f32>,
    pub maximum: Option<f32>,
}

impl MaterialParameterSummary {
    fn add(&mut self, value: Option<f32>) {
        if let Some(value) = value {
            self.finite_values += 1;
            self.minimum = Some(self.minimum.map_or(value, |current| current.min(value)));
            self.maximum = Some(self.maximum.map_or(value, |current| current.max(value)));
        } else {
            self.values_not_reported += 1;
        }
    }
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct AssetObservation {
    pub kind: String,
    pub index: usize,
    pub name: String,
    pub code: String,
    pub evidence: String,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Report {
    pub schema_version: u32,
    pub source: Fingerprint,
    pub image_count: usize,
    pub sound_count: usize,
    pub material_count: usize,
    pub image_storage: ImageStorageSummary,
    pub image_content: ImageContentSummary,
    pub sound_content: SoundContentSummary,
    pub sound_storage: SoundStorageSummary,
    pub sound_format_profiles: Vec<SoundFormatCount>,
    pub sound_format_profiles_truncated: bool,
    pub sounds_without_wav_header: usize,
    pub sound_references: SoundReferenceSummary,
    pub material_storage: String,
    pub material_type_counts: Vec<MaterialTypeCount>,
    pub material_roughness: MaterialParameterSummary,
    pub material_wrap_lighting: MaterialParameterSummary,
    pub material_opacity: MaterialParameterSummary,
    pub asset_observations: Vec<AssetObservation>,
    pub asset_observations_total: usize,
    pub asset_observations_truncated: bool,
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
const MAX_ASSET_OBSERVATIONS: usize = 200;

fn observe(
    observations: &mut Vec<AssetObservation>,
    total: &mut usize,
    kind: &str,
    index: usize,
    name: &str,
    code: &str,
    evidence: String,
) -> Result<()> {
    *total = total
        .checked_add(1)
        .context("Asset observation count overflow")?;
    if observations.len() < MAX_ASSET_OBSERVATIONS {
        observations.push(AssetObservation {
            kind: kind.into(),
            index,
            name: name.into(),
            code: code.into(),
            evidence,
        });
    }
    Ok(())
}

fn display_name(name: &str) -> (String, bool) {
    let mut end = name.len().min(256);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    (name[..end].to_owned(), end < name.len())
}

fn bounded_detail(detail: &str) -> String {
    let mut chars = detail.chars();
    let bounded = chars.by_ref().take(160).collect::<String>();
    if chars.next().is_some() {
        format!("{bounded}...")
    } else {
        bounded
    }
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
    let mut image_content = ImageContentSummary::default();
    let mut sound_content = SoundContentSummary::default();
    let mut asset_observations = Vec::new();
    let mut asset_observations_total = 0usize;
    for (index, image) in images.iter().enumerate() {
        let Some(payload) = image
            .jpeg
            .as_ref()
            .filter(|payload| !payload.data.is_empty())
        else {
            continue;
        };
        image_content.encoded_payloads += 1;
        let extension = image
            .path
            .rsplit(['/', '\\'])
            .next()
            .and_then(|path| path.rsplit_once('.').map(|(_, extension)| extension))
            .map(str::to_ascii_lowercase);
        let format = match extension.as_deref() {
            Some("png") => Some(crate::asset_plan::Format::Png),
            Some("jpg" | "jpeg") => Some(crate::asset_plan::Format::Jpeg),
            _ => None,
        };
        let Some(format) = format else {
            image_content.skipped_unknown_formats += 1;
            continue;
        };
        match crate::asset_plan::image_media(&payload.data, format) {
            Ok(crate::asset_plan::Media::Image { width, height, .. }) => {
                image_content.validated_payloads += 1;
                if image.width != width || image.height != height {
                    image_content.stored_dimension_mismatches += 1;
                    observe(
                        &mut asset_observations,
                        &mut asset_observations_total,
                        "image",
                        index,
                        &image.name,
                        "encoded_payload_dimension_mismatch",
                        format!(
                            "Stored dimensions are {}x{}; bounded payload validation found {}x{}.",
                            image.width, image.height, width, height
                        ),
                    )?;
                }
            }
            Err(error) => {
                image_content.unvalidated_payloads += 1;
                observe(
                    &mut asset_observations,
                    &mut asset_observations_total,
                    "image",
                    index,
                    &image.name,
                    "encoded_payload_unvalidated",
                    format!(
                        "Payload could not be validated within supported image format, size, dimension and decoding policies. Validator detail: {}",
                        bounded_detail(&error.to_string())
                    ),
                )?;
            }
            Ok(crate::asset_plan::Media::Sound { .. }) => {
                bail!("Image validator returned a sound payload result");
            }
        }
    }
    for (index, sound) in sounds.iter().enumerate() {
        if sound.data.is_empty() {
            continue;
        }
        sound_content.nonempty_payloads += 1;
        match crate::asset_plan::stored_pcm(sound) {
            Ok(crate::asset_plan::Media::Sound { .. }) => {
                sound_content.validated_pcm_payloads += 1;
            }
            Ok(crate::asset_plan::Media::Image { .. }) => {
                bail!("Stored PCM validator returned an image payload result");
            }
            Err(error) => {
                sound_content.not_validated_by_pcm_policy += 1;
                observe(
                    &mut asset_observations,
                    &mut asset_observations_total,
                    "sound",
                    index,
                    &sound.name,
                    "payload_not_validated_as_supported_pcm",
                    format!(
                        "Stored payload or waveform metadata does not satisfy the bounded plain-PCM validation policy; it may use another format or unsupported PCM parameters. Validator detail: {}",
                        bounded_detail(&error.to_string())
                    ),
                )?;
            }
        }
    }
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
            if row.stored_width == 0 || row.stored_height == 0 {
                observe(
                    &mut asset_observations,
                    &mut asset_observations_total,
                    "image",
                    row.index,
                    &row.name,
                    "zero_stored_dimension",
                    format!(
                        "Stored dimensions are {}x{} pixels.",
                        row.stored_width, row.stored_height
                    ),
                )?;
            }
            if !row.linked && !has_inline_payload {
                observe(
                    &mut asset_observations,
                    &mut asset_observations_total,
                    "image",
                    row.index,
                    &row.name,
                    "no_inline_payload",
                    "Image is unlinked and has no inline encoded or bitmap payload.".into(),
                )?;
            }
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
            sound_rows.push((sound.index, sound.name.clone(), sound.truncated));
            sound_storage.sounds_with_empty_payload += usize::from(sound.payload_bytes == 0);
            if sound.payload_bytes == 0 {
                observe(
                    &mut asset_observations,
                    &mut asset_observations_total,
                    "sound",
                    sound.index,
                    &sound.name,
                    "empty_payload",
                    "Stored sound payload is empty.".into(),
                )?;
            }
            if let Some(header) = sound.wav_header.as_ref().filter(|header| {
                sound.import_extension.as_deref() == Some("wav")
                    && (header.channels == 0
                        || header.sample_rate_hz == 0
                        || header.bits_per_sample == 0)
            }) {
                observe(
                    &mut asset_observations,
                    &mut asset_observations_total,
                    "sound",
                    sound.index,
                    &sound.name,
                    "zero_wav_format_field",
                    format!(
                        "Stored WAV metadata has channels={}, sample_rate_hz={}, bits_per_sample={}.",
                        header.channels, header.sample_rate_hz, header.bits_per_sample
                    ),
                )?;
            }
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
    let mut material_roughness = MaterialParameterSummary::default();
    let mut material_wrap_lighting = MaterialParameterSummary::default();
    let mut material_opacity = MaterialParameterSummary::default();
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
            material_roughness.add(row.roughness);
            material_wrap_lighting.add(row.wrap_lighting);
            material_opacity.add(row.opacity);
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
        schema_version: 3,
        source,
        image_count,
        sound_count,
        material_count,
        image_storage,
        image_content,
        sound_content,
        sound_storage,
        sound_format_profiles,
        sound_format_profiles_truncated,
        sounds_without_wav_header,
        sound_references,
        material_storage: material_storage.unwrap_or_else(|| "unavailable".into()),
        material_type_counts,
        material_roughness,
        material_wrap_lighting,
        material_opacity,
        asset_observations,
        asset_observations_total,
        asset_observations_truncated: asset_observations_total > MAX_ASSET_OBSERVATIONS,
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
            "Asset observations identify bounded structural conditions in stored metadata or recognized image payloads; they are not texture, audio, material, rendering, or gameplay quality verdicts.".into(),
            "Material parameter summaries include only finite stored values; values_not_reported may represent absent or non-finite fields.".into(),
            "Sound payload sizes are stored-byte counts; they do not estimate decoded memory or playback quality.".into(),
            "At most 64 distinct WAV metadata profiles are returned; sound_format_profiles_truncated reports omitted profiles.".into(),
            "No asset is modified or deleted.".into(),
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use vpin::vpx::{
        image::ImageData,
        material::Material,
        sound::{OutputTarget, SoundData, WaveForm},
    };

    fn png_payload(width: u32, height: u32) -> Result<Vec<u8>> {
        let image = image::RgbaImage::from_pixel(width, height, image::Rgba([1, 2, 3, 255]));
        let mut output = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image).write_to(&mut output, image::ImageFormat::Png)?;
        Ok(output.into_inner())
    }

    #[test]
    fn reports_exact_payload_duplicates_and_candidate_references_read_only() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("assets.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        let payload = png_payload(1, 1)?;
        for name in ["First", "Second"] {
            table.add_or_replace_image(ImageData {
                name: name.into(),
                path: format!("{name}.png"),
                jpeg: Some(vpin::vpx::pinbinary::PinBinary {
                    name: name.into(),
                    path: format!("{name}.png"),
                    internal_name: None,
                    data: payload.clone(),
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
        assert_eq!(report.schema_version, 3);
        assert_eq!(report.image_count, 2);
        assert_eq!(report.sound_count, 2);
        assert_eq!(report.image_content.encoded_payloads, 2);
        assert_eq!(report.image_content.validated_payloads, 2);
        assert_eq!(report.image_content.unvalidated_payloads, 0);
        assert_eq!(report.image_content.stored_dimension_mismatches, 2);
        assert_eq!(report.sound_content.nonempty_payloads, 2);
        assert_eq!(report.sound_content.validated_pcm_payloads, 0);
        assert_eq!(report.sound_content.not_validated_by_pcm_policy, 2);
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
        assert_eq!(report.asset_observations_total, 6);
        assert!(!report.asset_observations_truncated);
        assert_eq!(report.asset_observations.len(), 6);
        assert_eq!(
            report
                .asset_observations
                .iter()
                .filter(|finding| finding.code == "zero_stored_dimension")
                .count(),
            2
        );
        assert_eq!(
            report
                .asset_observations
                .iter()
                .filter(|finding| finding.code == "payload_not_validated_as_supported_pcm")
                .count(),
            2
        );
        assert_eq!(
            report
                .asset_observations
                .iter()
                .filter(|finding| finding.code == "encoded_payload_dimension_mismatch")
                .count(),
            2
        );
        assert_eq!(
            report
                .asset_observations
                .iter()
                .filter(|finding| finding.kind == "image")
                .count(),
            4
        );
        assert_eq!(
            report
                .asset_observations
                .iter()
                .filter(|finding| finding.kind == "sound")
                .count(),
            2
        );
        assert_eq!(report.schema_version, 3);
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
        assert_eq!(report.material_roughness.finite_values, 1);
        assert_eq!(report.material_wrap_lighting.finite_values, 1);
        assert_eq!(report.material_opacity.finite_values, 1);
        assert_eq!(report.source, before);
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }

    #[test]
    fn reports_empty_sound_payload_without_classifying_quality() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("empty-sound.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        table.sounds.push(SoundData {
            name: "EmptySound".into(),
            path: "EmptySound.wav".into(),
            wave_form: WaveForm::default(),
            data: Vec::new(),
            internal_name: String::new(),
            fade: 0,
            volume: 0,
            balance: 0,
            output_target: OutputTarget::Table,
        });
        table.gamedata.sounds_size = table.sounds.len() as u32;
        vpx::write(&path, &table)?;

        let report = audit(&path)?;
        assert_eq!(report.sound_storage.sounds_with_empty_payload, 1);
        assert_eq!(report.asset_observations_total, 1);
        assert_eq!(report.asset_observations[0].kind, "sound");
        assert_eq!(report.asset_observations[0].code, "empty_payload");
        assert!(report.limitations.iter().any(|limitation| {
            limitation.contains("not texture, audio") && limitation.contains("quality verdicts")
        }));
        Ok(())
    }

    #[test]
    fn reports_malformed_payloads_and_skips_unknown_image_formats() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("image-content.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        for (name, image_path) in [("Malformed", "bad.png"), ("Unknown", "asset.webp")] {
            table.add_or_replace_image(ImageData {
                name: name.into(),
                path: image_path.into(),
                jpeg: Some(vpin::vpx::pinbinary::PinBinary {
                    name: name.into(),
                    path: image_path.into(),
                    internal_name: None,
                    data: vec![1, 2, 3, 4],
                }),
                ..Default::default()
            });
        }
        vpx::write(&path, &table)?;

        let report = audit(&path)?;
        assert_eq!(report.image_content.encoded_payloads, 2);
        assert_eq!(report.image_content.validated_payloads, 0);
        assert_eq!(report.image_content.unvalidated_payloads, 1);
        assert_eq!(report.image_content.skipped_unknown_formats, 1);
        assert_eq!(report.asset_observations_total, 3);
        let finding = report
            .asset_observations
            .iter()
            .find(|finding| finding.code == "encoded_payload_unvalidated")
            .context("Malformed payload observation missing")?;
        assert!(finding.evidence.contains("Validator detail:"));
        assert!(finding.evidence.len() <= 400);
        Ok(())
    }

    #[test]
    fn validates_bounded_stored_pcm_parameters_without_quality_claims() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("sound-content.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        table.sounds.push(SoundData {
            name: "SupportedPcm".into(),
            path: "supported.wav".into(),
            wave_form: WaveForm {
                format_tag: 1,
                channels: 1,
                samples_per_sec: 8000,
                avg_bytes_per_sec: 8000,
                block_align: 1,
                bits_per_sample: 8,
                cb_size: 0,
            },
            data: vec![0; 4],
            internal_name: String::new(),
            fade: 0,
            volume: 0,
            balance: 0,
            output_target: OutputTarget::Table,
        });
        table.sounds.push(SoundData {
            name: "UnsupportedPcm".into(),
            path: "unsupported.wav".into(),
            wave_form: WaveForm {
                format_tag: 1,
                channels: 1,
                samples_per_sec: 8000,
                avg_bytes_per_sec: 24000,
                block_align: 3,
                bits_per_sample: 24,
                cb_size: 0,
            },
            data: vec![0; 6],
            internal_name: String::new(),
            fade: 0,
            volume: 0,
            balance: 0,
            output_target: OutputTarget::Table,
        });
        table.gamedata.sounds_size = table.sounds.len() as u32;
        vpx::write(&path, &table)?;

        let report = audit(&path)?;
        assert_eq!(report.sound_content.nonempty_payloads, 2);
        assert_eq!(report.sound_content.validated_pcm_payloads, 1);
        assert_eq!(report.sound_content.not_validated_by_pcm_policy, 1);
        let finding = report
            .asset_observations
            .iter()
            .find(|finding| finding.code == "payload_not_validated_as_supported_pcm")
            .context("Unsupported PCM policy observation missing")?;
        assert_eq!(finding.name, "UnsupportedPcm");
        assert!(finding.evidence.contains("may use another format"));
        Ok(())
    }

    #[test]
    fn asset_observations_are_bounded_and_count_omitted_rows() -> Result<()> {
        let mut observations = Vec::new();
        let mut total = 0;
        for index in 0..=MAX_ASSET_OBSERVATIONS {
            observe(
                &mut observations,
                &mut total,
                "image",
                index,
                "Texture",
                "zero_stored_dimension",
                "Stored dimensions are 0x0 pixels.".into(),
            )?;
        }
        assert_eq!(observations.len(), MAX_ASSET_OBSERVATIONS);
        assert_eq!(total, MAX_ASSET_OBSERVATIONS + 1);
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
