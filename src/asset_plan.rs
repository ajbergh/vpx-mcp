//! Read-only replacement previews. This module never applies payloads,
//! executes them, or opens arbitrary host paths.
use crate::change_plan::{self, Fingerprint, PlanValidation};
use anyhow::{Context, Result, bail};
use image::{ColorType, ImageFormat, ImageReader, Limits};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    env,
    fs::File,
    io::{Cursor, Read},
    path::{Component, Path, PathBuf},
};
use vpin::vpx::{self, sound::SoundData};

const MAX_BYTES: usize = 32 * 1024 * 1024;
const MAX_DIM: u32 = 4096;
const MAX_DECODE_ALLOC: u64 = 128 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Image,
    Sound,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Png,
    Jpeg,
    PcmWav,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Media {
    Image {
        format: Format,
        width: u32,
        height: u32,
        color_type: String,
        transparent_pixels: bool,
    },
    Sound {
        format: Format,
        channels: u16,
        sample_rate_hz: u32,
        bits_per_sample: u16,
        block_align: u16,
        sample_frames: u64,
    },
}

impl Media {
    fn kind(&self) -> Kind {
        match self {
            Self::Image { .. } => Kind::Image,
            Self::Sound { .. } => Kind::Sound,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Replacement {
    pub schema_version: u32,
    pub path: String,
    pub fingerprint: Fingerprint,
    pub media: Media,
    /// Encoded image bytes, or raw PCM sample bytes (not the RIFF header).
    pub payload_sha256: String,
    pub payload_bytes: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub expected_source_sha256: String,
    /// Zero-based image or sound catalog index for this exact source revision.
    pub index: usize,
    /// Exact stored name, also required to be unique ignoring ASCII case.
    pub expected_name: String,
    /// Relative path under explicitly configured VPX_ASSETS_ROOT.
    pub replacement_path: String,
    pub expected_replacement_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Routing {
    pub output_target: u8,
    pub volume_offset: i32,
    pub balance_offset: i32,
    pub fade_offset: i32,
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
    pub index: usize,
    pub asset_name: String,
    pub existing_payload_sha256: String,
    pub existing_payload_bytes: usize,
    pub existing_media: Media,
    pub sound_routing: Option<Routing>,
    pub replacement: Replacement,
    pub compatibility_policy: String,
    pub apply_enabled: bool,
}

fn valid_hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(crate) fn extension(s: &str) -> Result<Format> {
    match s
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => Ok(Format::Png),
        Some("jpg" | "jpeg") => Ok(Format::Jpeg),
        Some("wav") => Ok(Format::PcmWav),
        _ => bail!(
            "Only PNG, JPEG and canonical PCM WAV are supported by the initial replacement policy"
        ),
    }
}

pub(crate) fn resolve(root: &Path, input: &str) -> Result<PathBuf> {
    let path = resolve_file(root, input)?;
    let resolved = path.to_str().context("Replacement path must be Unicode")?;
    if extension(input)? != extension(resolved)? {
        bail!("Replacement extension differs from resolved file");
    }
    Ok(path)
}

/// Shared rooted regular-file resolution; callers enforce their own format.
pub(crate) fn resolve_file(root: &Path, input: &str) -> Result<PathBuf> {
    let p = Path::new(input);
    if input.is_empty()
        || input.len() > 512
        || input.contains(['\\', ':', '*', '?', '[', ']', '<', '>', '|', '"'])
        || input.chars().any(char::is_control)
        || input
            .split('/')
            .any(|s| s.is_empty() || s == "." || s == ".." || s.trim() != s)
        || p.components().any(|c| !matches!(c, Component::Normal(_)))
    {
        bail!(
            "Use a relative replacement path with forward slashes, no traversal or special characters"
        );
    }
    let root = dunce::canonicalize(root)
        .with_context(|| format!("Cannot resolve VPX_ASSETS_ROOT {}", root.display()))?;
    if !root.is_dir() {
        bail!(
            "VPX_ASSETS_ROOT ({}) must be an existing directory",
            root.display()
        );
    }
    let path = dunce::canonicalize(root.join(p)).with_context(|| {
        format!(
            "Replacement file '{}' not found under VPX_ASSETS_ROOT ({})",
            input,
            root.display()
        )
    })?;
    if !path.starts_with(&root) || !path.is_file() {
        bail!(
            "Replacement '{}' must be a regular file inside VPX_ASSETS_ROOT ({})",
            input,
            root.display()
        );
    }
    Ok(path)
}

pub(crate) fn configured_root() -> Result<PathBuf> {
    match env::var_os("VPX_ASSETS_ROOT").filter(|value| !value.is_empty()) {
        Some(root) => Ok(PathBuf::from(root)),
        None => bail!(
            "VPX_ASSETS_ROOT is not set; set VPX_ASSETS_ROOT to an existing directory disjoint from VPX_OUTPUT_ROOT (for example a sibling vpx-assets folder) to enable asset and large-script replacement planning. Run `vpx-mcp --doctor` to check readiness."
        ),
    }
}

fn u16_at(data: &[u8], at: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(
        data.get(at..at + 2)
            .context("Truncated WAV field")?
            .try_into()?,
    ))
}

fn u32_at(data: &[u8], at: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        data.get(at..at + 4)
            .context("Truncated WAV field")?
            .try_into()?,
    ))
}

fn pcm(
    channels: u16,
    rate: u32,
    bits: u16,
    align: u16,
    average: u32,
    bytes: usize,
) -> Result<Media> {
    if !matches!(channels, 1 | 2)
        || !matches!(bits, 8 | 16)
        || !(8000..=192000).contains(&rate)
        || align != channels * (bits / 8)
        || average != rate * u32::from(align)
        || bytes == 0
        || bytes > MAX_BYTES
        || bytes % usize::from(align) != 0
    {
        bail!("Unsupported or inconsistent PCM parameters");
    }
    Ok(Media::Sound {
        format: Format::PcmWav,
        channels,
        sample_rate_hz: rate,
        bits_per_sample: bits,
        block_align: align,
        sample_frames: (bytes / usize::from(align)) as u64,
    })
}

pub(crate) fn wav(data: &[u8]) -> Result<(Media, &[u8])> {
    // Intentionally restricted to a canonical 44-byte PCM header, with no
    // metadata/extra chunks or odd-sized payload requiring a RIFF padding byte.
    if data.len() < 44
        || &data[..4] != b"RIFF"
        || &data[8..16] != b"WAVEfmt "
        || u32_at(data, 4)? as usize != data.len() - 8
        || u32_at(data, 16)? != 16
        || u16_at(data, 20)? != 1
        || &data[36..40] != b"data"
        || u32_at(data, 40)? as usize != data.len() - 44
        || (data.len() - 44) % 2 != 0
    {
        bail!(
            "Expected canonical 44-byte-header PCM WAV with consistent lengths and no extra chunks"
        );
    }
    Ok((
        pcm(
            u16_at(data, 22)?,
            u32_at(data, 24)?,
            u16_at(data, 34)?,
            u16_at(data, 32)?,
            u32_at(data, 28)?,
            data.len() - 44,
        )?,
        &data[44..],
    ))
}

pub(crate) fn stored_pcm(sound: &SoundData) -> Result<Media> {
    let w = &sound.wave_form;
    if w.format_tag != 1 || w.cb_size != 0 {
        bail!("Existing WAV is not supported plain PCM");
    }
    pcm(
        w.channels,
        w.samples_per_sec,
        w.bits_per_sample,
        w.block_align,
        w.avg_bytes_per_sec,
        sound.data.len(),
    )
}

fn reject_apng(data: &[u8]) -> Result<()> {
    // Check chunk framing, not CRCs (the actual decoder handles image data).
    let mut at = 8usize;
    while at < data.len() {
        let header = data.get(at..at + 8).context("Truncated PNG chunk header")?;
        let len = u32::from_be_bytes(header[..4].try_into()?) as usize;
        let end = at
            .checked_add(12)
            .and_then(|n| n.checked_add(len))
            .context("PNG chunk overflow")?;
        if end > data.len() {
            bail!("Truncated PNG chunk");
        }
        if &header[4..8] == b"acTL" {
            bail!("Animated PNG is not supported");
        }
        if &header[4..8] == b"IEND" {
            if len != 0 || end != data.len() {
                bail!("Noncanonical PNG end");
            }
            return Ok(());
        }
        at = end;
    }
    bail!("PNG lacks IEND")
}

pub(crate) fn image_media(data: &[u8], format: Format) -> Result<Media> {
    if data.is_empty() || data.len() > MAX_BYTES {
        bail!("Encoded image exceeds size policy or is empty");
    }
    let expected = match format {
        Format::Png => ImageFormat::Png,
        Format::Jpeg => ImageFormat::Jpeg,
        _ => bail!("Unsupported image format"),
    };
    if image::guess_format(data)? != expected {
        bail!("Image signature differs from filename format");
    }
    if format == Format::Png {
        reject_apng(data)?;
    }
    let (width, height) =
        ImageReader::with_format(Cursor::new(data), expected).into_dimensions()?;
    if width == 0 || height == 0 || width > MAX_DIM || height > MAX_DIM {
        bail!("Image dimensions outside 1–4096 pixel policy");
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_DIM);
    limits.max_image_height = Some(MAX_DIM);
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    let mut reader = ImageReader::with_format(Cursor::new(data), expected);
    reader.limits(limits);
    let decoded = reader.decode().context("Cannot decode image")?;
    if decoded.width() != width || decoded.height() != height {
        bail!("Decoded image dimensions changed");
    }
    let color = decoded.color();
    if !matches!(
        color,
        ColorType::L8 | ColorType::La8 | ColorType::Rgb8 | ColorType::Rgba8
    ) {
        bail!("Only decoded 8-bit grayscale/RGB and alpha variants are supported");
    }
    let transparent_pixels = color.has_alpha() && decoded.to_rgba8().pixels().any(|p| p[3] != 255);
    Ok(Media::Image {
        format,
        width,
        height,
        color_type: format!("{color:?}"),
        transparent_pixels,
    })
}

pub(crate) fn load(root: &Path, input: &str) -> Result<Replacement> {
    let path = resolve(root, input)?;
    let mut file = File::open(&path)?;
    let expected_size = file.metadata()?.len();
    if expected_size == 0 || expected_size > MAX_BYTES as u64 {
        bail!("Replacement must be 1–32 MiB");
    }
    let mut bytes = Vec::new();
    (&mut file)
        .take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 != expected_size || file.metadata()?.len() != expected_size {
        bail!("Replacement size changed while reading");
    }
    let fingerprint = Fingerprint {
        schema_version: 1,
        sha256: change_plan::sha(&bytes),
        bytes: bytes.len() as u64,
    };
    let (media, payload) = match extension(input)? {
        Format::PcmWav => wav(&bytes)?,
        format => (image_media(&bytes, format)?, bytes.as_slice()),
    };
    let result = Replacement {
        schema_version: 1,
        path: input.into(),
        fingerprint,
        media,
        payload_sha256: change_plan::sha(payload),
        payload_bytes: payload.len(),
    };
    // Detect ordinary concurrent replacement edits; not a filesystem lock.
    if change_plan::fingerprint(&resolve(root, input)?)? != result.fingerprint {
        bail!("Replacement changed during inspection");
    }
    Ok(result)
}

pub fn inspect(input: &str) -> Result<Replacement> {
    load(&configured_root()?, input)
}

pub(crate) fn compatible(old: &Media, new: &Media) -> bool {
    match (old, new) {
        // Preserve exact dimensions, decoded color type and transparency class.
        (Media::Image { .. }, Media::Image { .. }) => old == new,
        (
            Media::Sound {
                channels: c1,
                sample_rate_hz: r1,
                bits_per_sample: b1,
                block_align: a1,
                ..
            },
            Media::Sound {
                channels: c2,
                sample_rate_hz: r2,
                bits_per_sample: b2,
                block_align: a2,
                ..
            },
        ) => (c1, r1, b1, a1) == (c2, r2, b2, a2),
        _ => false,
    }
}

pub(crate) fn plan_at(
    path: &Path,
    relative: &str,
    assets_root: &Path,
    kind: Kind,
    edit: &Edit,
) -> Result<Plan> {
    if !valid_hash(&edit.expected_source_sha256) || !valid_hash(&edit.expected_replacement_sha256) {
        bail!("Expected lowercase SHA-256 fingerprints");
    }
    if edit.expected_name.is_empty()
        || edit.expected_name.len() > 256
        || edit.expected_name.contains('\0')
    {
        bail!("Expected asset name must contain 1–256 UTF-8 bytes without NUL");
    }
    let source = change_plan::fingerprint(path)?;
    if source.sha256 != edit.expected_source_sha256 {
        bail!("Source fingerprint mismatch");
    }
    let replacement = load(assets_root, &edit.replacement_path)?;
    if replacement.fingerprint.sha256 != edit.expected_replacement_sha256 {
        bail!("Replacement fingerprint mismatch");
    }
    if replacement.media.kind() != kind {
        bail!("Replacement kind does not match target catalog");
    }
    let mut table = vpx::open(path)?;
    if table.read_gamedata()?.locked.unwrap_or(0) & 1 != 0 {
        bail!("Table is editor-locked");
    }
    let (old_media, old_hash, old_bytes, routing) = match kind {
        Kind::Image => {
            let images = table.read_images()?;
            let item = images.get(edit.index).context("Image index out of range")?;
            if item.name != edit.expected_name
                || images
                    .iter()
                    .filter(|i| i.name.eq_ignore_ascii_case(&item.name))
                    .count()
                    != 1
            {
                bail!("Image name mismatch or ambiguous catalog name");
            }
            if item.link.is_some() || item.bits.is_some() || item.md5_hash.is_some() {
                bail!("Linked, hashed or LZW bitmap image not supported");
            }
            let binary = item
                .jpeg
                .as_ref()
                .context("Image has no inline encoded payload")?;
            let format = extension(&item.path)?;
            if format != extension(&binary.path)? {
                bail!("Stored image paths disagree on format");
            }
            let media = image_media(&binary.data, format)?;
            if let Media::Image {
                width,
                height,
                transparent_pixels,
                ..
            } = &media
            {
                if *width != item.width
                    || *height != item.height
                    || item.is_opaque.is_some_and(|o| o == *transparent_pixels)
                {
                    bail!("Stored image dimensions or opacity disagree with decoded payload");
                }
            }
            (
                media,
                change_plan::sha(&binary.data),
                binary.data.len(),
                None,
            )
        }
        Kind::Sound => {
            let sounds = table.read_sounds()?;
            let item = sounds.get(edit.index).context("Sound index out of range")?;
            if item.name != edit.expected_name
                || sounds
                    .iter()
                    .filter(|s| s.name.eq_ignore_ascii_case(&item.name))
                    .count()
                    != 1
            {
                bail!("Sound name mismatch or ambiguous catalog name");
            }
            if extension(&item.path)? != Format::PcmWav {
                bail!("Only existing PCM WAV sounds are supported");
            }
            let routing = Routing {
                output_target: u8::from(&item.output_target),
                volume_offset: item.volume,
                balance_offset: item.balance,
                fade_offset: item.fade,
            };
            (
                stored_pcm(item)?,
                change_plan::sha(&item.data),
                item.data.len(),
                Some(routing),
            )
        }
    };
    if !compatible(&old_media, &replacement.media) {
        bail!(
            "Replacement differs in format, dimensions, color/transparency or PCM audio parameters"
        );
    }
    if old_hash == replacement.payload_sha256 {
        bail!("Replacement payload is unchanged");
    }
    if change_plan::fingerprint(path)? != source
        || change_plan::fingerprint(&resolve(assets_root, &edit.replacement_path)?)?
            != replacement.fingerprint
    {
        bail!("Source or replacement changed during planning");
    }
    let mut p = Plan {
        schema_version: 1,
        plan_id: String::new(),
        operation: "preview_asset_replacement".into(),
        source_path: relative.into(),
        source,
        asset_kind: kind,
        index: edit.index,
        asset_name: edit.expected_name.clone(),
        existing_payload_sha256: old_hash,
        existing_payload_bytes: old_bytes,
        existing_media: old_media,
        sound_routing: routing,
        replacement,
        compatibility_policy: "same_format_and_media_parameters_v1".into(),
        apply_enabled: false,
    };
    let mut bytes = b"vpx-mcp-asset-plan-v1\0".to_vec();
    bytes.extend(serde_json::to_vec(&p)?);
    p.plan_id = change_plan::sha(&bytes);
    Ok(p)
}

pub fn plan(path: &Path, relative: &str, kind: Kind, edit: &Edit) -> Result<Plan> {
    plan_at(path, relative, &configured_root()?, kind, edit)
}

pub(crate) fn validate_at(
    path: &Path,
    relative: &str,
    root: &Path,
    supplied: &Plan,
) -> Result<PlanValidation> {
    if supplied.schema_version != 1
        || supplied.operation != "preview_asset_replacement"
        || supplied.source_path != relative
        || supplied.apply_enabled
    {
        bail!("Unsupported asset plan");
    }
    let regenerated = plan_at(
        path,
        relative,
        root,
        supplied.asset_kind,
        &Edit {
            expected_source_sha256: supplied.source.sha256.clone(),
            index: supplied.index,
            expected_name: supplied.asset_name.clone(),
            replacement_path: supplied.replacement.path.clone(),
            expected_replacement_sha256: supplied.replacement.fingerprint.sha256.clone(),
        },
    )?;
    if &regenerated != supplied {
        bail!("Asset plan differs from recomputed preview");
    }
    Ok(PlanValidation {
        schema_version: 1,
        plan_id: regenerated.plan_id,
        source: regenerated.source,
        status: "matches_current_source_and_replacement_preview_only".into(),
        apply_enabled: false,
    })
}

pub fn validate_plan(path: &Path, relative: &str, supplied: &Plan) -> Result<PlanValidation> {
    validate_at(path, relative, &configured_root()?, supplied)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, Rgb, RgbImage};
    use vpin::vpx::{
        image::ImageData,
        pinbinary::PinBinary,
        sound::{OutputTarget, WaveForm},
    };

    fn png(width: u32, value: u8) -> Result<Vec<u8>> {
        let mut out = Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(RgbImage::from_pixel(width, 2, Rgb([value, 0, 0])))
            .write_to(&mut out, ImageFormat::Png)?;
        Ok(out.into_inner())
    }

    fn pcm_file(samples: &[u8]) -> Vec<u8> {
        let mut b = b"RIFF".to_vec();
        b.extend((36u32 + samples.len() as u32).to_le_bytes());
        b.extend(b"WAVEfmt ");
        b.extend(16u32.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(44100u32.to_le_bytes());
        b.extend(88200u32.to_le_bytes());
        b.extend(2u16.to_le_bytes());
        b.extend(16u16.to_le_bytes());
        b.extend(b"data");
        b.extend((samples.len() as u32).to_le_bytes());
        b.extend(samples);
        b
    }

    #[test]
    fn image_and_wav_preview_bind_both_inputs_and_preserve_source() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = tempfile::tempdir()?;
        let path = dir.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        let old = png(2, 20)?;
        table.add_or_replace_image(ImageData {
            name: "Texture".into(),
            path: "texture.png".into(),
            width: 2,
            height: 2,
            jpeg: Some(PinBinary {
                name: "Texture".into(),
                path: "texture.png".into(),
                internal_name: None,
                data: old,
            }),
            ..Default::default()
        });
        table.sounds.push(SoundData {
            name: "Bell".into(),
            path: "bell.wav".into(),
            wave_form: WaveForm::default(),
            data: vec![0, 0, 1, 0],
            internal_name: String::new(),
            fade: 10,
            volume: 20,
            balance: -5,
            output_target: OutputTarget::Table,
        });
        table.gamedata.sounds_size = 1;
        vpx::write(&path, &table)?;
        let source = change_plan::fingerprint(&path)?;
        std::fs::write(root.path().join("new.png"), png(2, 100)?)?;
        std::fs::write(root.path().join("new.wav"), pcm_file(&[1, 0, 2, 0, 3, 0]))?;
        let replacement = load(root.path(), "new.png")?;
        let mut edit = Edit {
            expected_source_sha256: source.sha256.clone(),
            index: 0,
            expected_name: "Texture".into(),
            replacement_path: "new.png".into(),
            expected_replacement_sha256: replacement.fingerprint.sha256,
        };
        let p = plan_at(&path, "source.vpx", root.path(), Kind::Image, &edit)?;
        assert!(!p.apply_enabled);
        let decoded: Plan = serde_json::from_slice(&serde_json::to_vec(&p)?)?;
        assert_eq!(
            validate_at(&path, "source.vpx", root.path(), &decoded)?.plan_id,
            p.plan_id
        );
        std::fs::write(root.path().join("new.png"), png(3, 100)?)?;
        assert!(validate_at(&path, "source.vpx", root.path(), &p).is_err());
        edit.expected_replacement_sha256 = load(root.path(), "new.png")?.fingerprint.sha256;
        assert!(plan_at(&path, "source.vpx", root.path(), Kind::Image, &edit).is_err());
        edit.expected_name = "Bell".into();
        edit.replacement_path = "new.wav".into();
        edit.expected_replacement_sha256 = load(root.path(), "new.wav")?.fingerprint.sha256;
        let sound = plan_at(&path, "source.vpx", root.path(), Kind::Sound, &edit)?;
        assert_eq!(sound.sound_routing.as_ref().unwrap().volume_offset, 20);
        assert_eq!(sound.replacement.payload_bytes, 6);
        let mut tampered = sound.clone();
        tampered.existing_payload_bytes = 99;
        assert!(validate_at(&path, "source.vpx", root.path(), &tampered).is_err());
        assert_eq!(change_plan::fingerprint(&path)?, source);
        Ok(())
    }

    #[test]
    fn rejects_truncated_and_inconsistent_media() -> Result<()> {
        let mut b = pcm_file(&[1, 0, 2, 0]);
        assert!(wav(&b).is_ok());
        b[32] = 1;
        assert!(wav(&b).is_err());
        b.pop();
        assert!(wav(&b).is_err());
        let p = png(2, 10)?;
        assert!(image_media(&p, Format::Png).is_ok());
        assert!(image_media(&p, Format::Jpeg).is_err());
        assert!(image_media(&p[..p.len() - 5], Format::Png).is_err());
        Ok(())
    }

    #[test]
    fn replacement_paths_are_confined() -> Result<()> {
        let root = tempfile::tempdir()?;
        std::fs::write(root.path().join("image.png"), png(2, 10)?)?;
        assert!(load(root.path(), "image.png").is_ok());
        for path in [
            "../image.png",
            "/image.png",
            "a/../image.png",
            "a\\image.png",
            "image.png:stream",
        ] {
            assert!(resolve(root.path(), path).is_err());
        }
        #[cfg(unix)]
        {
            let outside = tempfile::tempdir()?;
            let target = outside.path().join("outside.png");
            std::fs::write(&target, png(2, 10)?)?;
            std::os::unix::fs::symlink(target, root.path().join("link.png"))?;
            assert!(resolve(root.path(), "link.png").is_err());
        }
        Ok(())
    }
}
