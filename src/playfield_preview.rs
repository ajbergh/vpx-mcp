//! Reviewed playfield replacement preview (read-only).
//!
//! Extracts and decodes the table's stored playfield image, validates a
//! proposed PNG/JPEG with the existing playfield audit, reports bounded image
//! metrics against the current stored pixels, and writes fresh bounded PNG
//! preview/difference images. The table is never modified and optional plan
//! metadata is preview-only.
use crate::image_metrics;
use crate::playfield_audit::{self, MAX_DIMENSION, MAX_IMAGE_BYTES, MAX_RGBA_BYTES, Warning};
use anyhow::{Context, Result, bail};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::ffi::OsString;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use vpin::vpx::{self, image::ImageData};

const PREVIEW_MAX_PANEL_WIDTH: u32 = 512;
const PREVIEW_MAX_PANEL_HEIGHT: u32 = 768;
const PREVIEW_PADDING: u32 = 8;
const PREVIEW_GAP: u32 = 8;
const PREVIEW_LABEL_HEIGHT: u32 = 16;
const DIFF_MAX_DIMENSION: u32 = 1024;

#[derive(Debug)]
pub enum PreviewError {
    InvalidInput(String),
    Execution(anyhow::Error),
    Output(anyhow::Error),
}

impl PreviewError {
    fn invalid(message: impl Into<String>) -> Self {
        Self::InvalidInput(message.into())
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PreviewLayout {
    pub layout: String,
    pub current_panel: Rect,
    pub proposed_panel: Rect,
    pub label_height: u32,
    pub padding: u32,
    pub gap: u32,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PreviewOutput {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub bytes: usize,
    pub sha256: String,
    #[serde(flatten)]
    pub layout: PreviewLayout,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct DiffOutput {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub bytes: usize,
    pub sha256: String,
    pub current_resized: bool,
    pub proposed_resized: bool,
    pub max_dimension: u32,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct FileOutput {
    pub path: String,
    pub bytes: usize,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Outputs {
    pub preview: PreviewOutput,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diff: Option<DiffOutput>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<FileOutput>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SelectedImage {
    pub name: String,
    pub index: usize,
    pub selection_basis: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gamedata_playfield_image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stored_width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stored_height: Option<u32>,
    pub decoded_width: u32,
    pub decoded_height: u32,
    pub stored_form: String,
    pub payload_bytes: usize,
    pub payload_sha256: String,
    pub linked: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct DimensionComparison {
    pub current_width: u32,
    pub current_height: u32,
    pub proposed_width: u32,
    pub proposed_height: u32,
    pub same_dimensions: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stored_width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stored_height: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stored_metadata_matches_decoded: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub schema_version: u32,
    pub preview_only: bool,
    pub table: String,
    pub table_sha256: String,
    pub table_bytes: u64,
    pub selected_image: SelectedImage,
    pub proposed_image: playfield_audit::ImageSummary,
    pub proposed_sha256: String,
    pub audit: playfield_audit::Report,
    pub metrics_comparison: image_metrics::Report,
    pub dimensions: DimensionComparison,
    pub outputs: Outputs,
    pub warnings: Vec<Warning>,
    pub limitations: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
struct AssetPolicyPreview {
    compatible: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    expected_edit: Option<ExpectedEditPreview>,
}

#[derive(Debug, Clone, Serialize)]
struct ExpectedEditPreview {
    expected_source_sha256: String,
    index: usize,
    expected_name: String,
    expected_replacement_sha256: String,
    replacement_path_note: String,
}

#[derive(Debug, Clone, Serialize)]
struct PlanPreview {
    schema_version: u32,
    preview_only: bool,
    apply_enabled: bool,
    operation: &'static str,
    note: &'static str,
    table: String,
    table_sha256: String,
    table_bytes: u64,
    selected_image: SelectedImage,
    proposed_image: ProposedPlanImage,
    asset_replacement_policy: AssetPolicyPreview,
    preview_output: PreviewOutput,
    diff_output: Option<DiffOutput>,
    metrics_comparison: image_metrics::Report,
    warnings: Vec<Warning>,
    limitations: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
struct ProposedPlanImage {
    path: String,
    sha256: String,
    bytes: u64,
    format: String,
    width: u32,
    height: u32,
    decoded_rgba_bytes: u64,
}

struct Options {
    table: PathBuf,
    image: PathBuf,
    image_name: Option<String>,
    out: PathBuf,
    diff_out: Option<PathBuf>,
    plan_out: Option<PathBuf>,
    json: bool,
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn extension_of(path: &Path) -> String {
    path.extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| extension.to_ascii_lowercase())
        .unwrap_or_default()
}

struct Selection {
    index: usize,
    name: String,
    basis: &'static str,
}

fn select_playfield_image(
    images: &[ImageData],
    gamedata_image: &str,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    explicit_name: Option<&str>,
) -> std::result::Result<Selection, PreviewError> {
    if let Some(requested) = explicit_name {
        if requested.trim().is_empty() || requested.len() > 256 || requested.contains('\0') {
            return Err(PreviewError::invalid(
                "--image-name must contain 1-256 bytes without NUL",
            ));
        }
        let matches: Vec<usize> = images
            .iter()
            .enumerate()
            .filter(|(_, image)| image.name.eq_ignore_ascii_case(requested))
            .map(|(index, _)| index)
            .collect();
        return match matches.as_slice() {
            [] => Err(PreviewError::invalid(format!(
                "no stored image named '{requested}' in the table"
            ))),
            [index] => Ok(Selection {
                index: *index,
                name: images[*index].name.clone(),
                basis: "explicit-image-name",
            }),
            _ => Err(PreviewError::invalid(format!(
                "{} stored images are named '{requested}'; use a unique name",
                matches.len()
            ))),
        };
    }

    let wanted = gamedata_image.trim();
    if !wanted.is_empty() {
        if let Some((index, image)) = images
            .iter()
            .enumerate()
            .find(|(_, image)| image.name.eq_ignore_ascii_case(wanted))
        {
            return Ok(Selection {
                index,
                name: image.name.clone(),
                basis: "gamedata-image",
            });
        }
    }

    let bounds_width = right - left;
    let bounds_height = bottom - top;
    let table_aspect = (bounds_width > 0.0
        && bounds_height > 0.0
        && bounds_width.is_finite()
        && bounds_height.is_finite())
    .then(|| f64::from(bounds_width) / f64::from(bounds_height));

    let mut candidates: Vec<(usize, &ImageData)> = images
        .iter()
        .enumerate()
        .filter(|(_, image)| image.jpeg.is_some() || image.bits.is_some() || image.link == Some(1))
        .collect();
    if candidates.is_empty() {
        return Err(PreviewError::Execution(anyhow::anyhow!(
            "the table stores no image payload usable as a playfield texture"
        )));
    }
    if let Some(table_aspect) = table_aspect {
        let compatible: Vec<(usize, &ImageData)> = candidates
            .iter()
            .copied()
            .filter(|(_, image)| {
                image.width > 0
                    && image.height > 0
                    && (f64::from(image.width) / f64::from(image.height) - table_aspect).abs()
                        / table_aspect
                        <= 0.02
            })
            .collect();
        if !compatible.is_empty() {
            candidates = compatible;
        }
    }
    let (index, image) = candidates
        .into_iter()
        .max_by_key(|(index, image)| {
            (
                u64::from(image.width) * u64::from(image.height),
                image.width,
                image.height,
                usize::MAX - *index,
            )
        })
        .context("no playfield image candidate")
        .map_err(PreviewError::Execution)?;
    Ok(Selection {
        index,
        name: image.name.clone(),
        basis: "heuristic-dimensions",
    })
}

fn decode_encoded_bounded(data: &[u8], path_hint: &str) -> Result<image::RgbaImage> {
    if data.is_empty() {
        bail!("stored image payload is empty");
    }
    if data.len() as u64 > MAX_IMAGE_BYTES {
        bail!("stored image payload exceeds the 32 MiB bound");
    }
    let mut reader = image::ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .context("Cannot determine stored image format")?;
    if reader.format().is_none() {
        let by_extension = Path::new(path_hint)
            .extension()
            .and_then(|extension| extension.to_str())
            .and_then(image::ImageFormat::from_extension);
        match by_extension {
            Some(format) => reader.set_format(format),
            None => bail!("Cannot determine stored image format"),
        }
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DIMENSION);
    limits.max_image_height = Some(MAX_DIMENSION);
    limits.max_alloc = Some(MAX_RGBA_BYTES);
    reader.limits(limits);
    let decoded = reader.decode().context("Cannot decode stored image")?;
    let (width, height) = (decoded.width(), decoded.height());
    if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION {
        bail!(
            "decoded image dimensions {}x{} exceed the {} px bound",
            width,
            height,
            MAX_DIMENSION
        );
    }
    if u64::from(width) * u64::from(height) * 4 > MAX_RGBA_BYTES {
        bail!("decoded image exceeds the 128 MiB allocation bound");
    }
    Ok(decoded.to_rgba8())
}

struct DecodedStored {
    image: image::RgbaImage,
    stored_form: String,
    payload_bytes: usize,
    payload_sha256: String,
}

fn decode_stored_image(table: &Path, image: &ImageData) -> Result<DecodedStored> {
    if let Some(bits) = &image.bits {
        let width = image.width;
        let height = image.height;
        if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION {
            bail!(
                "stored LZW bitmap dimensions {}x{} are outside the 1-{} px bound",
                width,
                height,
                MAX_DIMENSION
            );
        }
        if bits.lzw_compressed_data.len() as u64 > MAX_IMAGE_BYTES {
            bail!("stored LZW bitmap payload exceeds the 32 MiB bound");
        }
        if u64::from(width) * u64::from(height) * 4 > MAX_RGBA_BYTES {
            bail!("stored LZW bitmap decoded estimate exceeds the 128 MiB bound");
        }
        let decoded = image
            .decode()
            .context("Cannot decode stored LZW playfield bitmap")?;
        return Ok(DecodedStored {
            image: decoded.to_rgba8(),
            stored_form: "lzw-bitmap".into(),
            payload_bytes: bits.lzw_compressed_data.len(),
            payload_sha256: sha256(&bits.lzw_compressed_data),
        });
    }
    if let Some(encoded) = &image.jpeg {
        let decoded = decode_encoded_bounded(&encoded.data, &image.path)?;
        return Ok(DecodedStored {
            image: decoded,
            stored_form: "encoded".into(),
            payload_bytes: encoded.data.len(),
            payload_sha256: sha256(&encoded.data),
        });
    }
    if image.link == Some(1) {
        let mut file = vpx::open(table).context("Cannot open VPX for linked screenshot")?;
        let info = file
            .read_tableinfo()
            .context("Cannot read TableInfo for linked screenshot")?;
        let screenshot = info
            .screenshot
            .context("Linked playfield image has no stored TableInfo screenshot")?;
        let decoded = decode_encoded_bounded(&screenshot, "")?;
        return Ok(DecodedStored {
            image: decoded,
            stored_form: "screenshot-link".into(),
            payload_bytes: screenshot.len(),
            payload_sha256: sha256(&screenshot),
        });
    }
    bail!(
        "stored playfield image '{}' has no inline payload and is not a screenshot link",
        image.name
    )
}

fn scaled_dimensions(width: u32, height: u32, max_width: u32, max_height: u32) -> (u32, u32) {
    if width == 0 || height == 0 {
        return (1, 1);
    }
    let scale = (f64::from(max_width) / f64::from(width))
        .min(f64::from(max_height) / f64::from(height))
        .min(1.0);
    let scaled_width = (f64::from(width) * scale)
        .round()
        .clamp(1.0, f64::from(max_width.min(width))) as u32;
    let scaled_height = (f64::from(height) * scale)
        .round()
        .clamp(1.0, f64::from(max_height.min(height))) as u32;
    (scaled_width, scaled_height)
}

fn resize_to(image: &image::RgbaImage, width: u32, height: u32) -> image::RgbaImage {
    if image.dimensions() == (width, height) {
        image.clone()
    } else {
        image::imageops::resize(image, width, height, image::imageops::FilterType::Triangle)
    }
}

fn fill_rect(
    image: &mut image::RgbaImage,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    color: [u8; 4],
) {
    let (image_width, image_height) = image.dimensions();
    for py in y..y.saturating_add(height).min(image_height) {
        for px in x..x.saturating_add(width).min(image_width) {
            image.put_pixel(px, py, image::Rgba(color));
        }
    }
}

fn draw_label(
    image: &mut image::RgbaImage,
    x: u32,
    y: u32,
    max_width: u32,
    text: &str,
    foreground: [u8; 4],
    background: [u8; 4],
) {
    let max_chars = (max_width / 6) as usize;
    let chars: Vec<char> = text.chars().take(max_chars).collect();
    if chars.is_empty() {
        return;
    }
    let text_width = chars.len() as u32 * 6 - 1;
    fill_rect(image, x, y, text_width, 7, background);
    let (image_width, image_height) = image.dimensions();
    for (position, character) in chars.iter().enumerate() {
        let rows = crate::overlay::glyph(*character);
        let base_x = x + position as u32 * 6;
        for (row_index, row) in rows.iter().enumerate() {
            for column in 0..5u32 {
                if row & (1 << (4 - column)) != 0 {
                    let px = base_x + column;
                    let py = y + row_index as u32;
                    if px < image_width && py < image_height {
                        image.put_pixel(px, py, image::Rgba(foreground));
                    }
                }
            }
        }
    }
}

fn blit_over(
    destination: &mut image::RgbaImage,
    source: &image::RgbaImage,
    origin_x: u32,
    origin_y: u32,
    background: [u8; 4],
) {
    let (dest_width, dest_height) = destination.dimensions();
    for (x, y, pixel) in source.enumerate_pixels() {
        let px = origin_x + x;
        let py = origin_y + y;
        if px >= dest_width || py >= dest_height {
            continue;
        }
        let alpha = f64::from(pixel[3]) / 255.0;
        let blend = |channel: usize| -> u8 {
            (f64::from(pixel[channel]) * alpha + f64::from(background[channel]) * (1.0 - alpha))
                .round() as u8
        };
        destination.put_pixel(px, py, image::Rgba([blend(0), blend(1), blend(2), 255]));
    }
}

fn render_side_by_side(
    current: &image::RgbaImage,
    proposed: &image::RgbaImage,
    selected_name: &str,
) -> (image::RgbaImage, PreviewLayout) {
    let (current_width, current_height) = current.dimensions();
    let (proposed_width, proposed_height) = proposed.dimensions();
    let (cw, ch) = scaled_dimensions(
        current_width,
        current_height,
        PREVIEW_MAX_PANEL_WIDTH,
        PREVIEW_MAX_PANEL_HEIGHT,
    );
    let (pw, ph) = scaled_dimensions(
        proposed_width,
        proposed_height,
        PREVIEW_MAX_PANEL_WIDTH,
        PREVIEW_MAX_PANEL_HEIGHT,
    );
    let panel_height = ch.max(ph);
    let canvas_width = PREVIEW_PADDING * 2 + cw + PREVIEW_GAP + pw;
    let canvas_height = PREVIEW_PADDING * 2 + PREVIEW_LABEL_HEIGHT + panel_height;
    let mut canvas =
        image::RgbaImage::from_pixel(canvas_width, canvas_height, image::Rgba([18, 18, 22, 255]));
    let current_x = PREVIEW_PADDING;
    let proposed_x = PREVIEW_PADDING + cw + PREVIEW_GAP;
    let panels_y = PREVIEW_PADDING + PREVIEW_LABEL_HEIGHT;

    fill_rect(
        &mut canvas,
        current_x,
        PREVIEW_PADDING,
        cw,
        PREVIEW_LABEL_HEIGHT.saturating_sub(4),
        [30, 30, 38, 255],
    );
    fill_rect(
        &mut canvas,
        proposed_x,
        PREVIEW_PADDING,
        pw,
        PREVIEW_LABEL_HEIGHT.saturating_sub(4),
        [30, 30, 38, 255],
    );
    let current_label = format!("CURRENT {selected_name} {current_width}X{current_height}");
    let proposed_label = format!("PROPOSED {proposed_width}X{proposed_height}");
    draw_label(
        &mut canvas,
        current_x + 2,
        PREVIEW_PADDING + 2,
        cw.saturating_sub(4),
        &current_label,
        [255, 255, 255, 255],
        [30, 30, 38, 255],
    );
    draw_label(
        &mut canvas,
        proposed_x + 2,
        PREVIEW_PADDING + 2,
        pw.saturating_sub(4),
        &proposed_label,
        [255, 255, 255, 255],
        [30, 30, 38, 255],
    );

    let current_scaled = resize_to(current, cw, ch);
    let proposed_scaled = resize_to(proposed, pw, ph);
    blit_over(
        &mut canvas,
        &current_scaled,
        current_x,
        panels_y,
        [0, 0, 0, 255],
    );
    blit_over(
        &mut canvas,
        &proposed_scaled,
        proposed_x,
        panels_y,
        [0, 0, 0, 255],
    );

    let layout = PreviewLayout {
        layout: "side_by_side".into(),
        current_panel: Rect {
            x: current_x,
            y: panels_y,
            width: cw,
            height: ch,
        },
        proposed_panel: Rect {
            x: proposed_x,
            y: panels_y,
            width: pw,
            height: ph,
        },
        label_height: PREVIEW_LABEL_HEIGHT,
        padding: PREVIEW_PADDING,
        gap: PREVIEW_GAP,
    };
    (canvas, layout)
}

fn render_diff(
    current: &image::RgbaImage,
    proposed: &image::RgbaImage,
) -> (image::RgbaImage, bool, bool) {
    let (current_width, current_height) = current.dimensions();
    let (width, height) = scaled_dimensions(
        current_width,
        current_height,
        DIFF_MAX_DIMENSION,
        DIFF_MAX_DIMENSION,
    );
    let current_resized = (current_width, current_height) != (width, height);
    let proposed_resized = proposed.dimensions() != (width, height);
    let current_working = resize_to(current, width, height);
    let proposed_working = resize_to(proposed, width, height);
    let mut diff = image::RgbaImage::new(width, height);
    for (x, y, current_pixel) in current_working.enumerate_pixels() {
        let proposed_pixel = proposed_working.get_pixel(x, y);
        let channel = |channel: usize| current_pixel[channel].abs_diff(proposed_pixel[channel]);
        diff.put_pixel(x, y, image::Rgba([channel(0), channel(1), channel(2), 255]));
    }
    (diff, current_resized, proposed_resized)
}

fn encode_png(image: &image::RgbaImage) -> Result<Vec<u8>> {
    let mut png = Vec::new();
    {
        use image::ImageEncoder;
        let encoder = image::codecs::png::PngEncoder::new(&mut png);
        encoder
            .write_image(
                image.as_raw(),
                image.width(),
                image.height(),
                image::ExtendedColorType::Rgba8,
            )
            .context("Cannot encode preview PNG")?;
    }
    Ok(png)
}

fn write_fresh(path: &Path, bytes: &[u8], created: &mut Vec<PathBuf>) -> Result<()> {
    if path.exists() {
        bail!("{} already exists", path.display());
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Cannot create {}", parent.display()))?;
    }
    let mut file = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            bail!("{} already exists", path.display())
        }
        Err(error) => {
            return Err(error).with_context(|| format!("Cannot create {}", path.display()));
        }
    };
    if let Err(error) = file
        .write_all(bytes)
        .and_then(|_| file.flush())
        .with_context(|| format!("Cannot write {}", path.display()))
    {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(error);
    }
    created.push(path.to_path_buf());
    Ok(())
}

fn cleanup(paths: &[PathBuf]) {
    for path in paths.iter().rev() {
        let _ = std::fs::remove_file(path);
    }
}

fn ensure_fresh(path: &Path, label: &str) -> std::result::Result<(), PreviewError> {
    if path.exists() {
        return Err(PreviewError::Output(anyhow::anyhow!(
            "{label} {} already exists",
            path.display()
        )));
    }
    Ok(())
}

fn asset_policy_preview(
    images: &[ImageData],
    index: usize,
    proposed_path: &Path,
    proposed_bytes: &[u8],
    source_sha256: &str,
) -> AssetPolicyPreview {
    let item = &images[index];
    let incompatible = |reason: &str| AssetPolicyPreview {
        compatible: false,
        reason: Some(reason.to_string()),
        expected_edit: None,
    };
    if item.link.is_some() {
        return incompatible(
            "stored image is linked; asset_plan supports only inline encoded PNG/JPEG images",
        );
    }
    if item.bits.is_some() {
        return incompatible(
            "stored image is an LZW bitmap; asset_plan supports only inline encoded PNG/JPEG images",
        );
    }
    if item.md5_hash.is_some() {
        return incompatible(
            "stored image has an MD5 hash record; asset_plan supports only canonical inline PNG/JPEG images",
        );
    }
    if images
        .iter()
        .filter(|image| image.name.eq_ignore_ascii_case(&item.name))
        .count()
        != 1
    {
        return incompatible("stored image name is ambiguous");
    }
    let Some(binary) = item.jpeg.as_ref() else {
        return incompatible("stored image has no inline encoded payload");
    };
    let format = match crate::asset_plan::extension(&item.path) {
        Ok(format) => format,
        Err(error) => return incompatible(&format!("{error:#}")),
    };
    let binary_format = match crate::asset_plan::extension(&binary.path) {
        Ok(format) => format,
        Err(error) => return incompatible(&format!("{error:#}")),
    };
    if format != binary_format {
        return incompatible("stored image paths disagree on format");
    }
    let old_media = match crate::asset_plan::image_media(&binary.data, format) {
        Ok(media) => media,
        Err(error) => return incompatible(&format!("{error:#}")),
    };
    let Some(proposed_text) = proposed_path.to_str() else {
        return incompatible("proposed image path must be Unicode");
    };
    let proposed_format = match crate::asset_plan::extension(proposed_text) {
        Ok(format) => format,
        Err(error) => return incompatible(&format!("{error:#}")),
    };
    let new_media = match crate::asset_plan::image_media(proposed_bytes, proposed_format) {
        Ok(media) => media,
        Err(error) => return incompatible(&format!("{error:#}")),
    };
    if !crate::asset_plan::compatible(&old_media, &new_media) {
        return incompatible(
            "proposed image differs in format, dimensions, color or transparency from the stored image",
        );
    }
    AssetPolicyPreview {
        compatible: true,
        reason: None,
        expected_edit: Some(ExpectedEditPreview {
            expected_source_sha256: source_sha256.to_string(),
            index,
            expected_name: item.name.clone(),
            expected_replacement_sha256: sha256(proposed_bytes),
            replacement_path_note: "Supply a relative path under VPX_ASSETS_ROOT to vpx_plan_image_replacement or the reviewed asset workflow; this preview file grants no apply authorization.".into(),
        }),
    }
}

fn run(table: &Path, options: &Options) -> std::result::Result<Report, PreviewError> {
    ensure_fresh(&options.out, "--out")?;
    if let Some(diff_out) = &options.diff_out {
        ensure_fresh(diff_out, "--diff-out")?;
    }
    if let Some(plan_out) = &options.plan_out {
        ensure_fresh(plan_out, "--plan-out")?;
    }

    let table_fingerprint =
        crate::change_plan::fingerprint(table).map_err(PreviewError::Execution)?;
    let mut file = vpx::open(table)
        .context("Cannot open VPX")
        .map_err(PreviewError::Execution)?;
    let gamedata = file
        .read_gamedata()
        .context("Cannot read GameData")
        .map_err(PreviewError::Execution)?;
    let images = file
        .read_images()
        .context("Cannot read images")
        .map_err(PreviewError::Execution)?;
    drop(file);

    let selection = select_playfield_image(
        &images,
        &gamedata.image,
        gamedata.left,
        gamedata.top,
        gamedata.right,
        gamedata.bottom,
        options.image_name.as_deref(),
    )?;
    let selected_stored = &images[selection.index];
    let decoded_stored =
        decode_stored_image(table, selected_stored).map_err(PreviewError::Execution)?;
    let current = &decoded_stored.image;

    let audit_report = playfield_audit::audit_with_playfield_name(
        table,
        &options.image,
        None,
        Some(&selection.name),
    )
    .map_err(PreviewError::Execution)?;
    let proposed_image = image_metrics::decode(&options.image).map_err(PreviewError::Execution)?;

    let proposed_metadata = std::fs::metadata(&options.image).map_err(|error| {
        PreviewError::Execution(anyhow::Error::new(error).context(format!(
            "Cannot read proposed image {}",
            options.image.display()
        )))
    })?;
    if proposed_metadata.len() > MAX_IMAGE_BYTES {
        return Err(PreviewError::InvalidInput(
            "proposed image exceeds the 32 MiB encoded-size limit".into(),
        ));
    }
    let proposed_bytes = std::fs::read(&options.image).map_err(|error| {
        PreviewError::Execution(anyhow::Error::new(error).context(format!(
            "Cannot read proposed image {}",
            options.image.display()
        )))
    })?;
    let proposed_sha256 = sha256(&proposed_bytes);

    let reference_dir = tempfile::tempdir().map_err(|error| {
        PreviewError::Execution(
            anyhow::Error::new(error).context("Cannot create reference directory"),
        )
    })?;
    let reference_path = reference_dir.path().join("current-playfield.png");
    let mut reference_png = Vec::new();
    {
        use image::ImageEncoder;
        let encoder = image::codecs::png::PngEncoder::new(&mut reference_png);
        encoder
            .write_image(
                current.as_raw(),
                current.width(),
                current.height(),
                image::ExtendedColorType::Rgba8,
            )
            .context("Cannot encode current playfield reference")
            .map_err(PreviewError::Execution)?;
    }
    std::fs::write(&reference_path, &reference_png)
        .with_context(|| format!("Cannot write {}", reference_path.display()))
        .map_err(PreviewError::Execution)?;
    let mut metrics_comparison = image_metrics::analyze(&options.image, Some(&reference_path))
        .map_err(PreviewError::Execution)?;
    if let Some(reference) = &mut metrics_comparison.reference {
        reference.path = format!("{}#{}", table.display(), selection.name);
    }

    let mut warnings = audit_report.warnings.clone();
    let configured_name = gamedata.image.trim();
    if !configured_name.is_empty()
        && !selection.name.eq_ignore_ascii_case(configured_name)
        && selection.basis == "heuristic-dimensions"
    {
        warnings.push(Warning {
            code: "stored-playfield-image-missing".into(),
            message: format!(
                "gamedata playfield image '{configured_name}' is not present in the stored image catalog; preview used '{}' by dimensions heuristic",
                selection.name
            ),
        });
    }
    let stored_width = (selected_stored.width > 0).then_some(selected_stored.width);
    let stored_height = (selected_stored.height > 0).then_some(selected_stored.height);
    let stored_metadata_matches_decoded = stored_width
        .zip(stored_height)
        .map(|(width, height)| (width, height) == current.dimensions());
    if stored_metadata_matches_decoded == Some(false) {
        warnings.push(Warning {
            code: "stored-metadata-dimensions-mismatch".into(),
            message: format!(
                "stored image '{}' metadata says {}x{} but its decoded pixels are {}x{}",
                selection.name,
                stored_width.unwrap_or_default(),
                stored_height.unwrap_or_default(),
                current.width(),
                current.height()
            ),
        });
    }
    let same_dimensions = proposed_image.dimensions() == current.dimensions();
    if !same_dimensions {
        warnings.push(Warning {
            code: "proposed-dimensions-differ-from-current".into(),
            message: format!(
                "proposed image is {}x{} but the current stored playfield image '{}' decodes to {}x{}",
                proposed_image.width(),
                proposed_image.height(),
                selection.name,
                current.width(),
                current.height()
            ),
        });
    }

    let selected_image = SelectedImage {
        name: selection.name.clone(),
        index: selection.index,
        selection_basis: selection.basis.to_string(),
        gamedata_playfield_image: (!gamedata.image.trim().is_empty())
            .then(|| gamedata.image.clone()),
        stored_width,
        stored_height,
        decoded_width: current.width(),
        decoded_height: current.height(),
        stored_form: decoded_stored.stored_form.clone(),
        payload_bytes: decoded_stored.payload_bytes,
        payload_sha256: decoded_stored.payload_sha256.clone(),
        linked: selected_stored.is_link(),
    };

    let (preview_image, preview_layout) =
        render_side_by_side(current, &proposed_image, &selection.name);
    let preview_png = encode_png(&preview_image).map_err(PreviewError::Execution)?;
    let preview_sha256 = sha256(&preview_png);
    let preview_output = PreviewOutput {
        path: options.out.display().to_string(),
        width: preview_image.width(),
        height: preview_image.height(),
        bytes: preview_png.len(),
        sha256: preview_sha256,
        layout: preview_layout,
    };

    let diff_data = match &options.diff_out {
        Some(diff_out) => {
            let (diff_image, current_resized, proposed_resized) =
                render_diff(current, &proposed_image);
            let diff_png = encode_png(&diff_image).map_err(PreviewError::Execution)?;
            let diff_sha256 = sha256(&diff_png);
            let summary = DiffOutput {
                path: diff_out.display().to_string(),
                width: diff_image.width(),
                height: diff_image.height(),
                bytes: diff_png.len(),
                sha256: diff_sha256,
                current_resized,
                proposed_resized,
                max_dimension: DIFF_MAX_DIMENSION,
            };
            Some((diff_png, summary))
        }
        None => None,
    };

    let limitations = vec![
        "Preview is a scaled side-by-side composite of stored pixels, not a renderer or gameplay preview.".into(),
        "Metrics are bounded QA metrics against the current stored pixels; runtime camera, lighting, materials and scripts are not evaluated.".into(),
        "Preview plan metadata is preview-only (apply_enabled=false); no approval or apply capability is granted.".into(),
        "The table is opened read-only and never modified; outputs are fresh files and are never overwritten.".into(),
    ];

    let plan_data = match &options.plan_out {
        Some(plan_out) => {
            let policy = asset_policy_preview(
                &images,
                selection.index,
                &options.image,
                &proposed_bytes,
                &table_fingerprint.sha256,
            );
            let plan_preview = PlanPreview {
                schema_version: 1,
                preview_only: true,
                apply_enabled: false,
                operation: "playfield_replacement_preview",
                note: "Preview-only metadata. No table was modified and nothing is applied; use the existing reviewed asset replacement workflow (vpx_plan_image_replacement / vpx_validate_asset_plan) for an applyable plan.",
                table: table.display().to_string(),
                table_sha256: table_fingerprint.sha256.clone(),
                table_bytes: table_fingerprint.bytes,
                selected_image: selected_image.clone(),
                proposed_image: ProposedPlanImage {
                    path: options.image.display().to_string(),
                    sha256: proposed_sha256.clone(),
                    bytes: proposed_metadata.len(),
                    format: audit_report.image.format.clone(),
                    width: audit_report.image.width,
                    height: audit_report.image.height,
                    decoded_rgba_bytes: audit_report.image.decoded_rgba_bytes,
                },
                asset_replacement_policy: policy,
                preview_output: preview_output.clone(),
                diff_output: diff_data.as_ref().map(|(_, summary)| summary.clone()),
                metrics_comparison: metrics_comparison.clone(),
                warnings: warnings.clone(),
                limitations: limitations.clone(),
            };
            let bytes = serde_json::to_vec_pretty(&plan_preview).map_err(|error| {
                PreviewError::Execution(
                    anyhow::Error::new(error).context("Cannot encode plan metadata"),
                )
            })?;
            let summary = FileOutput {
                path: plan_out.display().to_string(),
                bytes: bytes.len(),
                sha256: sha256(&bytes),
            };
            Some((bytes, summary))
        }
        None => None,
    };

    let mut created = Vec::new();
    let write_result = (|| -> Result<()> {
        write_fresh(&options.out, &preview_png, &mut created)?;
        if let Some((diff_png, _)) = &diff_data
            && let Some(diff_out) = &options.diff_out
        {
            write_fresh(diff_out, diff_png, &mut created)?;
        }
        if let Some((plan_bytes, _)) = &plan_data
            && let Some(plan_out) = &options.plan_out
        {
            write_fresh(plan_out, plan_bytes, &mut created)?;
        }
        Ok(())
    })();
    if let Err(error) = write_result {
        cleanup(&created);
        return Err(PreviewError::Output(error));
    }

    let outputs = Outputs {
        preview: preview_output,
        diff: diff_data.map(|(_, summary)| summary),
        plan: plan_data.map(|(_, summary)| summary),
    };

    Ok(Report {
        schema_version: 1,
        preview_only: true,
        table: table.display().to_string(),
        table_sha256: table_fingerprint.sha256,
        table_bytes: table_fingerprint.bytes,
        selected_image,
        proposed_image: audit_report.image.clone(),
        proposed_sha256,
        audit: audit_report,
        metrics_comparison,
        dimensions: DimensionComparison {
            current_width: current.width(),
            current_height: current.height(),
            proposed_width: proposed_image.width(),
            proposed_height: proposed_image.height(),
            same_dimensions,
            stored_width,
            stored_height,
            stored_metadata_matches_decoded,
        },
        outputs,
        warnings,
        limitations,
    })
}

fn parse(args: Vec<OsString>) -> Result<Options> {
    let mut args = args.into_iter();
    let mut table = None;
    let mut image = None;
    let mut image_name = None;
    let mut out = None;
    let mut diff_out = None;
    let mut plan_out = None;
    let mut json = false;
    while let Some(value) = args.next() {
        let text = value
            .into_string()
            .map_err(|_| anyhow::anyhow!("arguments must be Unicode"))?;
        let mut next = |argument: &str| -> Result<String> {
            args.next()
                .and_then(|value| value.into_string().ok())
                .ok_or_else(|| anyhow::anyhow!("{argument} requires a value"))
        };
        match text.as_str() {
            "--image" => {
                if image.replace(PathBuf::from(next("--image")?)).is_some() {
                    bail!("--image may be supplied once");
                }
            }
            "--image-name" => {
                if image_name.replace(next("--image-name")?).is_some() {
                    bail!("--image-name may be supplied once");
                }
            }
            "--out" => {
                if out.replace(PathBuf::from(next("--out")?)).is_some() {
                    bail!("--out may be supplied once");
                }
            }
            "--diff-out" => {
                if diff_out
                    .replace(PathBuf::from(next("--diff-out")?))
                    .is_some()
                {
                    bail!("--diff-out may be supplied once");
                }
            }
            "--plan-out" => {
                if plan_out
                    .replace(PathBuf::from(next("--plan-out")?))
                    .is_some()
                {
                    bail!("--plan-out may be supplied once");
                }
            }
            "--json" => json = true,
            other if other.starts_with("--") => bail!("unknown option {other}"),
            other => {
                if table.replace(PathBuf::from(other)).is_some() {
                    bail!("exactly one table path is accepted");
                }
            }
        }
    }
    let table = table.ok_or_else(|| anyhow::anyhow!("a table path is required"))?;
    let image = image.ok_or_else(|| anyhow::anyhow!("--image <proposed.png|jpg> is required"))?;
    let out = out.ok_or_else(|| anyhow::anyhow!("--out <fresh.png> is required"))?;
    let paths = [Some(&out), diff_out.as_ref(), plan_out.as_ref()];
    for (index, first) in paths.iter().enumerate() {
        for second in paths.iter().skip(index + 1) {
            if let (Some(first), Some(second)) = (first, second)
                && first == second
            {
                bail!("--out, --diff-out and --plan-out must name different files");
            }
        }
    }
    Ok(Options {
        table,
        image,
        image_name,
        out,
        diff_out,
        plan_out,
        json,
    })
}

/// Entry point for `--playfield-preview <table.vpx> --image <proposed.png|jpg>
/// --out <fresh.png> [--image-name <stored image>] [--diff-out <fresh.png>]
/// [--plan-out <fresh.json>] [--json]`.
/// Returns 0 clean, 3 warnings/mismatch, 2 invalid input, 4 execution/output error.
pub fn cli(args: Vec<OsString>) -> u8 {
    let options = match parse(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_PLAYFIELD_PREVIEW_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let table = match crate::cli_path::resolve_table_file(&options.table) {
        Ok(table) => table,
        Err(error) => {
            eprintln!("VPX_PLAYFIELD_PREVIEW_INVALID_INPUT: {error:#}");
            return 2;
        }
    };
    if !options.image.is_file() {
        eprintln!(
            "VPX_PLAYFIELD_PREVIEW_INVALID_INPUT: {} is not a readable file",
            options.image.display()
        );
        return 2;
    }
    let extension = extension_of(&options.image);
    if !matches!(extension.as_str(), "png" | "jpg" | "jpeg") {
        eprintln!(
            "VPX_PLAYFIELD_PREVIEW_INVALID_INPUT: --image must be a .png or .jpg/.jpeg file, not '.{extension}'"
        );
        return 2;
    }
    let report = match run(&table, &options) {
        Ok(report) => report,
        Err(PreviewError::InvalidInput(message)) => {
            eprintln!("VPX_PLAYFIELD_PREVIEW_INVALID_INPUT: {message}");
            return 2;
        }
        Err(PreviewError::Execution(error)) => {
            eprintln!("VPX_PLAYFIELD_PREVIEW_EXECUTION_ERROR: {error:#}");
            return 4;
        }
        Err(PreviewError::Output(error)) => {
            eprintln!("VPX_PLAYFIELD_PREVIEW_OUTPUT_ERROR: {error:#}");
            return 4;
        }
    };
    if options.json {
        match serde_json::to_string_pretty(&report) {
            Ok(text) => println!("{text}"),
            Err(error) => {
                eprintln!("VPX_PLAYFIELD_PREVIEW_OUTPUT_ERROR: {error}");
                return 4;
            }
        }
    } else {
        let selected = &report.selected_image;
        println!(
            "playfield preview table={} selected={}#{} basis={} current={}x{} proposed={}x{} format={} memory_estimate={} table={:.1}x{:.1} vpu",
            report.table,
            selected.name,
            selected.index,
            selected.selection_basis,
            selected.decoded_width,
            selected.decoded_height,
            report.proposed_image.width,
            report.proposed_image.height,
            report.proposed_image.format,
            report.proposed_image.decoded_rgba_bytes,
            report.audit.table_bounds.width_vpu,
            report.audit.table_bounds.height_vpu
        );
        println!(
            "preview {} {}x{} bytes={} sha256={}",
            report.outputs.preview.path,
            report.outputs.preview.width,
            report.outputs.preview.height,
            report.outputs.preview.bytes,
            report.outputs.preview.sha256
        );
        if let Some(diff) = &report.outputs.diff {
            println!(
                "diff {} {}x{} bytes={} sha256={}",
                diff.path, diff.width, diff.height, diff.bytes, diff.sha256
            );
        }
        if let Some(plan) = &report.outputs.plan {
            println!(
                "plan {} bytes={} sha256={} preview_only=true",
                plan.path, plan.bytes, plan.sha256
            );
        }
        if let Some(reference) = &report.metrics_comparison.reference {
            println!(
                "metrics proposed_mean_luma={:.1} current_mean_luma={:.1} same_dimensions={} mae={} delta_mean_luma={:.2} delta_saturation={:.3}",
                report.metrics_comparison.image.metrics.mean_luma,
                reference.metrics.mean_luma,
                reference.same_dimensions,
                reference
                    .mean_absolute_channel_error
                    .map(|value| format!("{value:.2}"))
                    .unwrap_or_else(|| "n/a".into()),
                reference.mean_luma_delta,
                reference.saturation_delta
            );
        }
        for warning in &report.warnings {
            println!("WARNING {}: {}", warning.code, warning.message);
        }
    }
    if report.warnings.is_empty() { 0 } else { 3 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use vpin::vpx::image::ImageData;

    fn write_png(path: &Path, width: u32, height: u32, color: [u8; 3]) -> Result<()> {
        let image = image::RgbaImage::from_pixel(
            width,
            height,
            image::Rgba([color[0], color[1], color[2], 255]),
        );
        image.save_with_format(path, image::ImageFormat::Png)?;
        Ok(())
    }

    fn table_with_playfield(path: &Path, width: u32, height: u32) -> Result<()> {
        vpx::new_minimal_vpx(path)?;
        let mut table = vpx::read(path)?;
        table.gamedata.left = 0.0;
        table.gamedata.top = 0.0;
        table.gamedata.right = 100.0;
        table.gamedata.bottom = 200.0;
        table.gamedata.image = "Playfield".into();
        let image = image::RgbaImage::from_pixel(width, height, image::Rgba([10, 20, 30, 255]));
        let mut payload = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image).write_to(&mut payload, image::ImageFormat::Png)?;
        let name = "Playfield".to_string();
        table.add_or_replace_image(ImageData {
            name: name.clone(),
            path: "playfield.png".into(),
            width,
            height,
            jpeg: Some(vpin::vpx::pinbinary::PinBinary {
                name,
                path: "playfield.png".into(),
                internal_name: None,
                data: payload.into_inner(),
            }),
            ..Default::default()
        });
        vpx::write(path, &table)?;
        Ok(())
    }

    #[test]
    fn selection_prefers_gamedata_then_explicit_and_dimension_heuristic() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let table_path = dir.path().join("Table.vpx");
        table_with_playfield(&table_path, 200, 400)?;
        let mut table = vpx::read(&table_path)?;
        let mut extra = ImageData {
            name: "Alt".into(),
            path: "alt.png".into(),
            width: 200,
            height: 400,
            ..Default::default()
        };
        extra.jpeg = table.images[0].jpeg.clone();
        table.images.push(extra);
        table.gamedata.images_size = table.images.len() as u32;
        vpx::write(&table_path, &table)?;
        let table = vpx::read(&table_path)?;
        let selection =
            select_playfield_image(&table.images, "Playfield", 0.0, 0.0, 100.0, 200.0, None)
                .unwrap();
        assert_eq!(selection.basis, "gamedata-image");
        assert_eq!(selection.name, "Playfield");
        let explicit = select_playfield_image(
            &table.images,
            "Playfield",
            0.0,
            0.0,
            100.0,
            200.0,
            Some("alt"),
        )
        .unwrap();
        assert_eq!(explicit.basis, "explicit-image-name");
        assert_eq!(explicit.name, "Alt");
        let heuristic =
            select_playfield_image(&table.images, "", 0.0, 0.0, 100.0, 200.0, None).unwrap();
        assert_eq!(heuristic.basis, "heuristic-dimensions");
        Ok(())
    }

    #[test]
    fn cli_run_writes_bounded_outputs_and_preserves_table() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let table_path = dir.path().join("Table.vpx");
        table_with_playfield(&table_path, 200, 400)?;
        let proposed = dir.path().join("proposed.png");
        write_png(&proposed, 200, 400, [200, 40, 20])?;
        let before = std::fs::read(&table_path)?;
        let out = dir.path().join("preview.png");
        let diff = dir.path().join("diff.png");
        let plan = dir.path().join("plan.json");
        let options = Options {
            table: table_path.clone(),
            image: proposed.clone(),
            image_name: None,
            out: out.clone(),
            diff_out: Some(diff.clone()),
            plan_out: Some(plan.clone()),
            json: true,
        };
        let report = run(&table_path, &options).map_err(|error| match error {
            PreviewError::InvalidInput(message) => anyhow::anyhow!(message),
            PreviewError::Execution(error) | PreviewError::Output(error) => error,
        })?;
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        assert_eq!(report.selected_image.name, "Playfield");
        assert_eq!(report.outputs.preview.layout.layout, "side_by_side");
        assert!(out.is_file());
        assert!(diff.is_file());
        assert!(plan.is_file());
        let preview = image_metrics::decode(&out)?;
        assert!(preview.width() <= 1100 && preview.height() <= 820);
        let diff_image = image_metrics::decode(&diff)?;
        assert_eq!(diff_image.dimensions(), (200, 400));
        let diff_pixel = diff_image.get_pixel(0, 0);
        assert!(diff_pixel[0] > 0);
        let plan_json: serde_json::Value = serde_json::from_slice(&std::fs::read(&plan)?)?;
        assert_eq!(plan_json["preview_only"], true);
        assert_eq!(plan_json["apply_enabled"], false);
        assert_eq!(plan_json["operation"], "playfield_replacement_preview");
        assert_eq!(std::fs::read(&table_path)?, before, "table unchanged");
        assert!(run(&table_path, &options).is_err(), "outputs no clobber");
        Ok(())
    }
    #[test]
    fn lzw_stored_playfield_decodes_without_modifying_table() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let table_path = dir.path().join("Lzw.vpx");
        vpx::new_minimal_vpx(&table_path)?;
        let mut table = vpx::read(&table_path)?;
        table.gamedata.left = 0.0;
        table.gamedata.top = 0.0;
        table.gamedata.right = 100.0;
        table.gamedata.bottom = 200.0;
        table.gamedata.image = "Playfield".into();
        let mut bgra = Vec::new();
        for _ in 0..8 {
            bgra.extend_from_slice(&[30, 20, 10, 255]);
        }
        table.add_or_replace_image(ImageData {
            name: "Playfield".into(),
            path: "playfield.bmp".into(),
            width: 2,
            height: 4,
            bits: Some(vpin::vpx::image::ImageDataBits {
                lzw_compressed_data: vpin::vpx::lzw::to_lzw_blocks(&bgra),
            }),
            ..Default::default()
        });
        vpx::write(&table_path, &table)?;
        let before = std::fs::read(&table_path)?;
        let proposed = dir.path().join("proposed.png");
        write_png(&proposed, 2, 4, [10, 20, 30])?;
        let out = dir.path().join("preview.png");
        let options = Options {
            table: table_path.clone(),
            image: proposed,
            image_name: None,
            out,
            diff_out: None,
            plan_out: None,
            json: true,
        };
        let report = run(&table_path, &options).map_err(|error| match error {
            PreviewError::InvalidInput(message) => anyhow::anyhow!(message),
            PreviewError::Execution(error) | PreviewError::Output(error) => error,
        })?;
        assert_eq!(report.selected_image.stored_form, "lzw-bitmap");
        assert_eq!(report.selected_image.decoded_width, 2);
        assert_eq!(report.selected_image.decoded_height, 4);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        assert_eq!(std::fs::read(&table_path)?, before, "table unchanged");
        Ok(())
    }
}
