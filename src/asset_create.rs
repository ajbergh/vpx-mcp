//! Append a single reviewed external PNG/JPEG or canonical PCM WAV.
use crate::{
    apply_asset, apply_plan,
    asset_plan::{self, Format, Kind, Media, Replacement},
    change_plan::{self, Fingerprint, PlanValidation},
    table_plan,
};
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use vpin::vpx::{
    self,
    image::ImageData,
    pinbinary::PinBinary,
    sound::{OutputTarget, SoundData, WaveForm},
};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub expected_source_sha256: String,
    pub asset_name: String,
    pub asset_path: String,
    pub expected_asset_sha256: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub schema_version: u32,
    pub plan_id: String,
    pub operation: String,
    pub source_path: String,
    pub source: Fingerprint,
    pub asset_kind: Kind,
    pub asset_name: String,
    pub new_index: usize,
    pub original_asset_count: u32,
    pub version: u32,
    pub media_input: Replacement,
    pub new_stream_sha256: String,
    pub new_stream_bytes: usize,
    pub apply_enabled: bool,
}
pub(crate) fn prefix(kind: Kind) -> &'static str {
    match kind {
        Kind::Image => "Image",
        Kind::Sound => "Sound",
    }
}
pub(crate) fn count_tag(kind: Kind) -> &'static [u8; 4] {
    match kind {
        Kind::Image => b"SIMG",
        Kind::Sound => b"SSND",
    }
}
pub(crate) fn slot(kind: Kind, index: usize) -> PathBuf {
    Path::new(std::path::MAIN_SEPARATOR_STR)
        .join("GameStg")
        .join(format!("{}{index}", prefix(kind)))
}
fn name_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.as_bytes()[0].is_ascii_alphabetic()
        && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}
fn import_name(name: &str, media: &Media) -> String {
    let ext = match media {
        Media::Image {
            format: Format::Png,
            ..
        } => "png",
        Media::Image { .. } => "jpg",
        Media::Sound { .. } => "wav",
    };
    format!("{name}.{ext}")
}
pub(crate) fn generate(
    assets: &Path,
    name: &str,
    input: &Replacement,
    version: u32,
) -> Result<(u32, Kind, Vec<u8>)> {
    if !matches!(version, 1072 | 1080) {
        bail!("Unsupported asset authoring format");
    }
    let payload = apply_asset::reviewed_payload(assets, input)?;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("template.vpx");
    vpx::new_minimal_vpx(&path)?;
    let mut table = vpx::read(&path)?;
    table.version = vpx::version::Version::new(version);
    let filename = import_name(name, &input.media);
    let kind = match &input.media {
        Media::Image {
            width,
            height,
            transparent_pixels,
            ..
        } => {
            table.add_or_replace_image(ImageData {
                name: name.into(),
                path: filename.clone(),
                width: *width,
                height: *height,
                is_opaque: Some(!*transparent_pixels),
                jpeg: Some(PinBinary {
                    name: name.into(),
                    path: filename,
                    internal_name: None,
                    data: payload,
                }),
                ..Default::default()
            });
            Kind::Image
        }
        Media::Sound {
            channels,
            sample_rate_hz,
            bits_per_sample,
            block_align,
            ..
        } => {
            table.sounds.push(SoundData {
                name: name.into(),
                path: filename,
                internal_name: String::new(),
                wave_form: WaveForm {
                    format_tag: 1,
                    channels: *channels,
                    samples_per_sec: *sample_rate_hz,
                    avg_bytes_per_sec: *sample_rate_hz * u32::from(*block_align),
                    block_align: *block_align,
                    bits_per_sample: *bits_per_sample,
                    cb_size: 0,
                },
                data: payload,
                volume: 0,
                balance: 0,
                fade: 0,
                output_target: OutputTarget::Table,
            });
            table.gamedata.sounds_size = 1;
            Kind::Sound
        }
    };
    vpx::write(&path, &table)?;
    let version = vpx::open(&path)?.read_version()?.u32();
    let raw = apply_asset::read_stream(&path, &slot(kind, 0))?;
    if !matches_payload(&path, kind, 0, name, input)? {
        bail!("Generated media readback mismatch");
    }
    Ok((version, kind, raw))
}
pub(crate) fn matches_payload(
    path: &Path,
    kind: Kind,
    index: usize,
    name: &str,
    input: &Replacement,
) -> Result<bool> {
    let mut f = vpx::open(path)?;
    let filename = import_name(name, &input.media);
    match kind {
        Kind::Image => {
            let entries = f.read_images()?;
            let i = entries.get(index).context("Image slot missing")?;
            let bin = i.jpeg.as_ref().context("Inline payload missing")?;
            let media = asset_plan::image_media(&bin.data, asset_plan::extension(&i.path)?)?;
            let dimensions = match &media {
                Media::Image {
                    width,
                    height,
                    transparent_pixels,
                    ..
                } => {
                    i.width == *width
                        && i.height == *height
                        && i.is_opaque == Some(!*transparent_pixels)
                }
                _ => false,
            };
            Ok(i.name == name
                && entries
                    .iter()
                    .filter(|v| v.name.eq_ignore_ascii_case(name))
                    .count()
                    == 1
                && i.path == filename
                && bin.path == filename
                && bin.name == name
                && dimensions
                && i.link.is_none()
                && i.bits.is_none()
                && i.md5_hash.is_none()
                && media == input.media
                && bin.data.len() == input.payload_bytes
                && change_plan::sha(&bin.data) == input.payload_sha256)
        }
        Kind::Sound => {
            let entries = f.read_sounds()?;
            let s = entries.get(index).context("Sound slot missing")?;
            Ok(s.name == name
                && entries
                    .iter()
                    .filter(|v| v.name.eq_ignore_ascii_case(name))
                    .count()
                    == 1
                && s.path == filename
                && asset_plan::stored_pcm(s)? == input.media
                && s.volume == 0
                && s.balance == 0
                && s.fade == 0
                && u8::from(&s.output_target) == 0
                && s.data.len() == input.payload_bytes
                && change_plan::sha(&s.data) == input.payload_sha256)
        }
    }
}
pub(crate) fn plan_at(path: &Path, relative: &str, assets: &Path, e: &Edit) -> Result<Plan> {
    if !name_ok(&e.asset_name) {
        bail!("Use a 1–64 character ASCII asset identifier");
    }
    let source = change_plan::fingerprint(path)?;
    if source.sha256 != e.expected_source_sha256 {
        bail!("Source fingerprint mismatch");
    }
    let media_input = asset_plan::load(assets, &e.asset_path)?;
    if media_input.fingerprint.sha256 != e.expected_asset_sha256 {
        bail!("External media fingerprint mismatch");
    }
    let mut f = vpx::open(path)?;
    let version = f.read_version()?.u32();
    let d = f.read_gamedata()?;
    if d.locked.unwrap_or(0) & 1 != 0 {
        bail!("Table editor-locked");
    }
    let (generated_version, kind, generated) =
        generate(assets, &e.asset_name, &media_input, version)?;
    if version != generated_version {
        bail!("Source version differs from pinned media template");
    }
    let (count, names): (u32, Vec<String>) = match kind {
        Kind::Image => (
            d.images_size,
            f.read_images()?.into_iter().map(|i| i.name).collect(),
        ),
        Kind::Sound => (
            d.sounds_size,
            f.read_sounds()?.into_iter().map(|i| i.name).collect(),
        ),
    };
    if count as usize != names.len()
        || count >= 10000
        || names.iter().any(|n| n.eq_ignore_ascii_case(&e.asset_name))
    {
        bail!("Asset count unsupported or name already exists");
    }
    let (raw, streams) = apply_plan::snapshot(path)?;
    let storage = Path::new(std::path::MAIN_SEPARATOR_STR).join("GameStg");
    let pre = prefix(kind).to_ascii_lowercase();
    let n = streams
        .keys()
        .filter(|p| {
            p.parent() == Some(storage.as_path())
                && p.file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.to_ascii_lowercase().starts_with(&pre))
        })
        .count();
    if n != count as usize || (0..count as usize).any(|i| !streams.contains_key(&slot(kind, i))) {
        bail!("Noncanonical asset slots");
    }
    table_plan::patch_u32(&raw, count_tag(kind), count, count + 1)?;
    if change_plan::fingerprint(path)? != source
        || change_plan::fingerprint(&asset_plan::resolve(assets, &e.asset_path)?)?
            != media_input.fingerprint
    {
        bail!("Source or media changed during planning");
    }
    let mut p = Plan {
        schema_version: 1,
        plan_id: String::new(),
        operation: "preview_asset_append".into(),
        source_path: relative.into(),
        source,
        asset_kind: kind,
        asset_name: e.asset_name.clone(),
        new_index: count as usize,
        original_asset_count: count,
        version,
        media_input,
        new_stream_sha256: change_plan::sha(&generated),
        new_stream_bytes: generated.len(),
        apply_enabled: false,
    };
    let mut bytes = b"vpx-mcp-asset-append-v1\0".to_vec();
    bytes.extend(serde_json::to_vec(&p)?);
    p.plan_id = change_plan::sha(&bytes);
    Ok(p)
}
pub fn plan(path: &Path, relative: &str, e: &Edit) -> Result<Plan> {
    plan_at(path, relative, &asset_plan::configured_root()?, e)
}
pub(crate) fn validate_at(
    path: &Path,
    relative: &str,
    assets: &Path,
    p: &Plan,
) -> Result<PlanValidation> {
    let rebuilt = plan_at(
        path,
        relative,
        assets,
        &Edit {
            expected_source_sha256: p.source.sha256.clone(),
            asset_name: p.asset_name.clone(),
            asset_path: p.media_input.path.clone(),
            expected_asset_sha256: p.media_input.fingerprint.sha256.clone(),
        },
    )?;
    if &rebuilt != p {
        bail!("Asset append manifest differs from recomputed preview");
    }
    Ok(PlanValidation {
        schema_version: 1,
        plan_id: rebuilt.plan_id,
        source: rebuilt.source,
        status: "matches_current_source_and_inputs_preview_only".into(),
        apply_enabled: false,
    })
}
pub fn validate_plan(path: &Path, relative: &str, p: &Plan) -> Result<PlanValidation> {
    validate_at(path, relative, &asset_plan::configured_root()?, p)
}
