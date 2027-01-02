//! Static playfield-image audit (read-only).
//!
//! Compares a candidate playfield image (PNG/JPEG) against the table's stored
//! playfield bounds and stored playfield texture, and reports the stored image
//! catalog anomalies that affect the playfield (duplicate names, unreferenced
//! stored images). Nothing is decoded beyond the image header, nothing is
//! written, and no script or table runtime is started.
use crate::references::{self, Kind, ReferenceQuery};
use anyhow::{Context, Result, bail};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use vpin::vpx;

pub(crate) const MAX_IMAGE_BYTES: u64 = 32 * 1024 * 1024;
pub(crate) const MAX_DIMENSION: u32 = 8192;
pub(crate) const MAX_RGBA_BYTES: u64 = 128 * 1024 * 1024;
const ASPECT_TOLERANCE: f64 = 0.02;
const REGISTRATION_TOLERANCE_VPU: f64 = 0.5;
const PAGE_SIZE: usize = 100;
const MAX_LISTED_IMAGES: usize = 32;

#[derive(Debug, Clone, Serialize)]
pub struct Warning {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImageSummary {
    pub path: String,
    pub format: String,
    pub extension: String,
    pub bytes: u64,
    pub width: u32,
    pub height: u32,
    pub megapixels: f64,
    pub decoded_rgba_bytes: u64,
    pub decoded_rgba_within_bound: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct BoundsSummary {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub width_vpu: f32,
    pub height_vpu: f32,
    pub aspect_ratio: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct StoredPlayfieldImage {
    pub name: String,
    pub indices: Vec<usize>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub payload_bytes: Option<usize>,
    pub stored_form: Option<String>,
    pub linked: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct DimensionCheck {
    pub image_width: u32,
    pub image_height: u32,
    pub image_aspect_ratio: f64,
    pub table_width_vpu: Option<f32>,
    pub table_height_vpu: Option<f32>,
    pub table_aspect_ratio: Option<f64>,
    pub stored_image_width: Option<u32>,
    pub stored_image_height: Option<u32>,
    pub matches_stored_dimensions: Option<bool>,
    pub scale_x_of_table: Option<f64>,
    pub scale_y_of_table: Option<f64>,
    pub uniform_scale: Option<bool>,
    pub suspected_2x_texture: Option<bool>,
    pub expected_2x_width: Option<u32>,
    pub expected_2x_height: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RegistrationCheck {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub width: f64,
    pub height: f64,
    pub aspect_ratio: Option<f64>,
    pub matches_table_bounds: Option<bool>,
    pub max_delta_vpu: Option<f64>,
    pub aspect_ratio_matches_image: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct StoredImagesSummary {
    pub total: usize,
    pub duplicate_names: Vec<Vec<String>>,
    pub playfield_image_name: Option<String>,
    pub referenced_images: usize,
    pub orphan_image_names: Vec<String>,
    pub orphan_images_truncated: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub schema_version: u32,
    pub table: String,
    pub image: ImageSummary,
    pub table_bounds: BoundsSummary,
    pub stored_playfield_image: Option<StoredPlayfieldImage>,
    pub dimension_check: DimensionCheck,
    pub registration: Option<RegistrationCheck>,
    pub stored_images: StoredImagesSummary,
    pub warnings: Vec<Warning>,
    pub limitations: Vec<String>,
}

fn image_format_name(format: image::ImageFormat) -> String {
    format!("{format:?}").to_ascii_lowercase()
}

fn extension_of(path: &Path) -> String {
    path.extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| extension.to_ascii_lowercase())
        .unwrap_or_default()
}

fn decode_header(path: &Path) -> Result<ImageSummary> {
    let metadata =
        std::fs::metadata(path).with_context(|| format!("Cannot read image {}", path.display()))?;
    if metadata.len() > MAX_IMAGE_BYTES {
        bail!("image exceeds the 32 MiB encoded-size limit");
    }
    let reader = image::ImageReader::open(path)
        .with_context(|| format!("Cannot open image {}", path.display()))?
        .with_guessed_format()
        .context("Cannot determine image format")?;
    let format = reader.format().context("Cannot determine image format")?;
    let (width, height) = reader
        .into_dimensions()
        .with_context(|| format!("Cannot read image dimensions from {}", path.display()))?;
    if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION {
        bail!(
            "image dimensions {}x{} exceed the {} px bound",
            width,
            height,
            MAX_DIMENSION
        );
    }
    let decoded_bytes = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|pixels| pixels.checked_mul(4))
        .context("decoded image size overflow")?;
    Ok(ImageSummary {
        path: path.display().to_string(),
        format: image_format_name(format),
        extension: extension_of(path),
        bytes: metadata.len(),
        width,
        height,
        megapixels: f64::from(width) * f64::from(height) / 1_000_000.0,
        decoded_rgba_bytes: decoded_bytes,
        decoded_rgba_within_bound: decoded_bytes <= MAX_RGBA_BYTES,
    })
}

fn image_aspect(width: u32, height: u32) -> Option<f64> {
    (height > 0).then(|| f64::from(width) / f64::from(height))
}

fn bounds_aspect(width: f32, height: f32) -> Option<f64> {
    if width > 0.0 && height > 0.0 && width.is_finite() && height.is_finite() {
        Some(f64::from(width) / f64::from(height))
    } else {
        None
    }
}

fn storage_of(image: &vpin::vpx::image::ImageData) -> (Option<usize>, Option<String>, bool) {
    if let Some(jpeg) = &image.jpeg {
        (
            Some(jpeg.data.len()),
            Some("encoded".to_string()),
            image.link.is_some(),
        )
    } else if let Some(bits) = &image.bits {
        (
            Some(bits.lzw_compressed_data.len()),
            Some("lzw-bitmap".to_string()),
            image.link.is_some(),
        )
    } else {
        (None, None, image.link.is_some())
    }
}

fn image_reference_counts(table: &Path) -> Result<HashMap<String, usize>> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut cursor = Some(0usize);
    loop {
        let Some(start_index) = cursor else {
            break;
        };
        let page = references::graph(
            table,
            &ReferenceQuery {
                target_kind: Some(Kind::Image),
                start_index: Some(start_index),
                limit: Some(PAGE_SIZE),
                ..Default::default()
            },
        )?;
        for edge in page.edges {
            *counts
                .entry(edge.target_name.to_ascii_lowercase())
                .or_default() += 1;
        }
        cursor = page.next_index;
        if cursor.is_some_and(|next| next <= start_index) {
            bail!("Reference graph pagination did not advance");
        }
    }
    Ok(counts)
}

fn parse_registration(raw: &str) -> Result<[f64; 4]> {
    let values: Vec<&str> = raw.split(',').map(str::trim).collect();
    if values.len() != 4 || values.iter().any(|value| value.is_empty()) {
        bail!("--registration expects four comma-separated numbers: left,top,right,bottom");
    }
    let mut parsed = [0.0f64; 4];
    for (slot, value) in parsed.iter_mut().zip(values) {
        *slot = value
            .parse::<f64>()
            .with_context(|| format!("--registration value '{value}' is not a number"))?;
        if !slot.is_finite() {
            bail!("--registration values must be finite");
        }
    }
    if !(parsed[0] < parsed[2] && parsed[1] < parsed[3]) {
        bail!("--registration requires left < right and top < bottom");
    }
    Ok(parsed)
}

/// Audits one candidate playfield image against the table.
pub fn audit(table: &Path, image: &Path, registration: Option<&str>) -> Result<Report> {
    audit_with_playfield_name(table, image, registration, None)
}

/// Audits one candidate playfield image against a selected stored playfield
/// image name. `audit` uses the stored GameData playfield image; previews can
/// pass an explicitly selected stored image name instead.
pub(crate) fn audit_with_playfield_name(
    table: &Path,
    image: &Path,
    registration: Option<&str>,
    playfield_name_override: Option<&str>,
) -> Result<Report> {
    let registration = match registration {
        Some(raw) => Some(parse_registration(raw)?),
        None => None,
    };
    let summary = decode_header(image)?;
    let mut warnings: Vec<Warning> = Vec::new();

    if !matches!(summary.format.as_str(), "png" | "jpeg") {
        bail!(
            "only PNG and JPEG images are supported, not {}",
            summary.format
        );
    }
    let extension_matches = match summary.format.as_str() {
        "png" => summary.extension == "png",
        "jpeg" => matches!(summary.extension.as_str(), "jpg" | "jpeg"),
        _ => true,
    };
    if !extension_matches {
        warnings.push(Warning {
            code: "extension-format-mismatch".into(),
            message: format!(
                "file extension '.{}' does not match the detected {} format",
                summary.extension, summary.format
            ),
        });
    }
    if !summary.decoded_rgba_within_bound {
        warnings.push(Warning {
            code: "image-decode-bound-exceeded".into(),
            message: format!(
                "decoded RGBA estimate {} bytes exceeds the {} byte bound",
                summary.decoded_rgba_bytes, MAX_RGBA_BYTES
            ),
        });
    }

    let mut file = vpx::open(table).context("Cannot open VPX")?;
    let gamedata = file.read_gamedata().context("Cannot read GameData")?;
    let images = file.read_images().context("Cannot read images")?;
    drop(file);

    let width_vpu = gamedata.right - gamedata.left;
    let height_vpu = gamedata.bottom - gamedata.top;
    let bounds = BoundsSummary {
        left: gamedata.left,
        top: gamedata.top,
        right: gamedata.right,
        bottom: gamedata.bottom,
        width_vpu,
        height_vpu,
        aspect_ratio: bounds_aspect(width_vpu, height_vpu),
    };

    let configured_playfield_name =
        (!gamedata.image.trim().is_empty()).then(|| gamedata.image.clone());
    let playfield_name = playfield_name_override
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .or(configured_playfield_name);
    let mut matching_playfield: Vec<(usize, &vpin::vpx::image::ImageData)> = Vec::new();
    let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, image) in images.iter().enumerate() {
        let lowered = image.name.to_ascii_lowercase();
        by_name.entry(lowered).or_default().push(index);
        if playfield_name
            .as_deref()
            .is_some_and(|wanted| image.name.eq_ignore_ascii_case(wanted))
        {
            matching_playfield.push((index, image));
        }
    }
    let stored_playfield_image = if let Some(name) = &playfield_name {
        let entries = by_name
            .get(&name.to_ascii_lowercase())
            .cloned()
            .unwrap_or_default();
        if entries.is_empty() {
            warnings.push(Warning {
                code: "stored-playfield-image-missing".into(),
                message: format!(
                    "gamedata playfield image '{name}' is not present in the stored image catalog"
                ),
            });
            None
        } else {
            if entries.len() > 1 {
                warnings.push(Warning {
                    code: "stored-playfield-image-ambiguous".into(),
                    message: format!(
                        "gamedata playfield image '{name}' matches {} stored images",
                        entries.len()
                    ),
                });
            }
            let image = &images[entries[0]];
            let (payload_bytes, stored_form, linked) = storage_of(image);
            Some(StoredPlayfieldImage {
                name: image.name.clone(),
                indices: entries,
                width: (image.width > 0).then_some(image.width),
                height: (image.height > 0).then_some(image.height),
                payload_bytes,
                stored_form,
                linked,
            })
        }
    } else {
        None
    };

    let stored_width = stored_playfield_image
        .as_ref()
        .and_then(|image| image.width);
    let stored_height = stored_playfield_image
        .as_ref()
        .and_then(|image| image.height);
    let matches_stored_dimensions = match (stored_width, stored_height) {
        (Some(width), Some(height)) => Some(width == summary.width && height == summary.height),
        _ => None,
    };
    if matches_stored_dimensions == Some(false) {
        warnings.push(Warning {
            code: "stored-image-dimensions-mismatch".into(),
            message: format!(
                "candidate image is {}x{} but the stored playfield texture '{}' is {}x{}",
                summary.width,
                summary.height,
                playfield_name.as_deref().unwrap_or(""),
                stored_width.unwrap_or_default(),
                stored_height.unwrap_or_default()
            ),
        });
    }

    let candidate_aspect = image_aspect(summary.width, summary.height);
    if let (Some(table_aspect), Some(candidate_aspect)) = (bounds.aspect_ratio, candidate_aspect) {
        let relative = (candidate_aspect - table_aspect).abs() / table_aspect;
        if relative > ASPECT_TOLERANCE {
            warnings.push(Warning {
                code: "playfield-aspect-ratio-mismatch".into(),
                message: format!(
                    "candidate image aspect ratio {:.4} differs from the table playfield bounds aspect ratio {:.4} by {:.1}%",
                    candidate_aspect,
                    table_aspect,
                    relative * 100.0
                ),
            });
        }
    }

    let scale_x = (width_vpu > 0.0 && width_vpu.is_finite())
        .then(|| f64::from(summary.width) / f64::from(width_vpu));
    let scale_y = (height_vpu > 0.0 && height_vpu.is_finite())
        .then(|| f64::from(summary.height) / f64::from(height_vpu));
    let uniform_scale = match (scale_x, scale_y) {
        (Some(x), Some(y)) if y > 0.0 => {
            Some((x - y).abs() / y.max(f64::EPSILON) <= ASPECT_TOLERANCE)
        }
        _ => None,
    };
    if uniform_scale == Some(false) {
        warnings.push(Warning {
            code: "non-uniform-texture-scale".into(),
            message: format!(
                "candidate dimensions give different X ({:.3}) and Y ({:.3}) scales against the table bounds",
                scale_x.unwrap_or_default(),
                scale_y.unwrap_or_default()
            ),
        });
    }
    let suspected_2x_texture = match (scale_x, scale_y) {
        (Some(x), Some(y)) => {
            (x - 2.0).abs() <= 2.0 * ASPECT_TOLERANCE && (y - 2.0).abs() <= 2.0 * ASPECT_TOLERANCE
        }
        _ => false,
    };
    let (expected_2x_width, expected_2x_height) = if width_vpu > 0.0 && height_vpu > 0.0 {
        (
            Some((width_vpu * 2.0).round() as u32),
            Some((height_vpu * 2.0).round() as u32),
        )
    } else {
        (None, None)
    };

    let dimension_check = DimensionCheck {
        image_width: summary.width,
        image_height: summary.height,
        image_aspect_ratio: candidate_aspect.unwrap_or(0.0),
        table_width_vpu: (width_vpu > 0.0 && width_vpu.is_finite()).then_some(width_vpu),
        table_height_vpu: (height_vpu > 0.0 && height_vpu.is_finite()).then_some(height_vpu),
        table_aspect_ratio: bounds.aspect_ratio,
        stored_image_width: stored_width,
        stored_image_height: stored_height,
        matches_stored_dimensions,
        scale_x_of_table: scale_x,
        scale_y_of_table: scale_y,
        uniform_scale,
        suspected_2x_texture: (scale_x.is_some() && scale_y.is_some())
            .then_some(suspected_2x_texture),
        expected_2x_width,
        expected_2x_height,
    };

    let registration = registration.map(|values| {
        let [left, top, right, bottom] = values;
        let width = right - left;
        let height = bottom - top;
        let aspect = (height > 0.0).then(|| width / height);
        let (matches_table_bounds, max_delta_vpu) = if width_vpu.is_finite()
            && height_vpu.is_finite()
            && width_vpu > 0.0
            && height_vpu > 0.0
        {
            let deltas = [
                (left - f64::from(gamedata.left)).abs(),
                (top - f64::from(gamedata.top)).abs(),
                (right - f64::from(gamedata.right)).abs(),
                (bottom - f64::from(gamedata.bottom)).abs(),
            ];
            let max_delta = deltas.into_iter().fold(0.0f64, f64::max);
            (
                Some(max_delta <= REGISTRATION_TOLERANCE_VPU),
                Some(max_delta),
            )
        } else {
            (None, None)
        };
        let aspect_ratio_matches_image = match (aspect, candidate_aspect) {
            (Some(a), Some(b)) if b > 0.0 => Some((a - b).abs() / b <= ASPECT_TOLERANCE),
            _ => None,
        };
        if matches_table_bounds == Some(false) {
            warnings.push(Warning {
                code: "registration-bounds-mismatch".into(),
                message: format!(
                    "--registration bounds [{:.1},{:.1},{:.1},{:.1}] differ from the stored table bounds [{:.1},{:.1},{:.1},{:.1}] by up to {:.1} VPU",
                    left,
                    top,
                    right,
                    bottom,
                    gamedata.left,
                    gamedata.top,
                    gamedata.right,
                    gamedata.bottom,
                    max_delta_vpu.unwrap_or_default()
                ),
            });
        }
        if aspect_ratio_matches_image == Some(false) {
            warnings.push(Warning {
                code: "registration-aspect-ratio-mismatch".into(),
                message: format!(
                    "--registration aspect ratio {:.4} differs from the candidate image aspect ratio {:.4}",
                    aspect.unwrap_or_default(),
                    candidate_aspect.unwrap_or_default()
                ),
            });
        }
        RegistrationCheck {
            left,
            top,
            right,
            bottom,
            width,
            height,
            aspect_ratio: aspect,
            matches_table_bounds,
            max_delta_vpu,
            aspect_ratio_matches_image,
        }
    });

    let mut duplicate_names: Vec<Vec<String>> = Vec::new();
    for indices in by_name.values() {
        if indices.len() > 1 {
            duplicate_names.push(
                indices
                    .iter()
                    .map(|index| images[*index].name.clone())
                    .collect(),
            );
        }
    }
    duplicate_names.sort();
    if !duplicate_names.is_empty() {
        let names: Vec<String> = duplicate_names
            .iter()
            .filter_map(|group| group.first().cloned())
            .take(MAX_LISTED_IMAGES)
            .collect();
        warnings.push(Warning {
            code: "duplicate-stored-image-name".into(),
            message: format!(
                "{} stored image name(s) occur more than once (case-insensitive): {}",
                duplicate_names.len(),
                names.join(", ")
            ),
        });
    }

    let counts = image_reference_counts(table)?;
    let referenced_images = images
        .iter()
        .filter(|image| {
            counts
                .get(&image.name.to_ascii_lowercase())
                .copied()
                .unwrap_or(0)
                > 0
        })
        .count();
    let mut orphan_image_names: Vec<String> = images
        .iter()
        .filter(|image| {
            counts
                .get(&image.name.to_ascii_lowercase())
                .copied()
                .unwrap_or(0)
                == 0
        })
        .map(|image| image.name.clone())
        .collect();
    orphan_image_names.sort();
    orphan_image_names.dedup();
    let orphan_images_truncated = orphan_image_names.len() > MAX_LISTED_IMAGES;
    if !orphan_image_names.is_empty() {
        let listed: Vec<String> = orphan_image_names
            .iter()
            .take(MAX_LISTED_IMAGES)
            .cloned()
            .collect();
        warnings.push(Warning {
            code: "orphan-stored-image-name".into(),
            message: format!(
                "{} stored image name(s) have no stored table or game-item reference (scripts and runtime are not evaluated): {}",
                orphan_image_names.len(),
                listed.join(", ")
            ),
        });
    }
    orphan_image_names.truncate(MAX_LISTED_IMAGES);

    Ok(Report {
        schema_version: 1,
        table: table.display().to_string(),
        image: summary,
        table_bounds: bounds,
        stored_playfield_image,
        dimension_check,
        registration,
        stored_images: StoredImagesSummary {
            total: images.len(),
            duplicate_names,
            playfield_image_name: playfield_name,
            referenced_images,
            orphan_image_names,
            orphan_images_truncated,
        },
        warnings,
        limitations: vec![
            "Image dimensions are read from the image header; pixel content is not compared.".into(),
            "Decoded memory is an RGBA8 estimate, not a measured allocation.".into(),
            "Table dimensions are stored VPU bounds; runtime camera and render overrides are not considered.".into(),
            "Orphan stored images are based on stored table and game-item references only; scripts, dynamic names and external use are not evaluated.".into(),
            "Registration validation compares the supplied rectangle with stored table bounds and the candidate aspect ratio only.".into(),
        ],
    })
}

struct Options {
    table: PathBuf,
    image: PathBuf,
    registration: Option<String>,
    json: bool,
}

fn parse(args: Vec<std::ffi::OsString>) -> Result<Options> {
    let mut args = args.into_iter();
    let mut table = None;
    let mut image = None;
    let mut registration = None;
    let mut json = false;
    while let Some(value) = args.next() {
        let text = value
            .into_string()
            .map_err(|_| anyhow::anyhow!("arguments must be Unicode"))?;
        match text.as_str() {
            "--image" => {
                let value = args
                    .next()
                    .and_then(|value| value.into_string().ok())
                    .ok_or_else(|| anyhow::anyhow!("--image requires a path"))?;
                if image.replace(PathBuf::from(value)).is_some() {
                    bail!("--image may be supplied once");
                }
            }
            "--registration" => {
                let value = args
                    .next()
                    .and_then(|value| value.into_string().ok())
                    .ok_or_else(|| {
                        anyhow::anyhow!("--registration requires left,top,right,bottom")
                    })?;
                if registration.replace(value).is_some() {
                    bail!("--registration may be supplied once");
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
    Ok(Options {
        table: table.ok_or_else(|| anyhow::anyhow!("a table path is required"))?,
        image: image.ok_or_else(|| anyhow::anyhow!("--image <playfield.png|jpg> is required"))?,
        registration,
        json,
    })
}

/// Entry point for `--validate-playfield-image <table.vpx> --image <png|jpg>
/// [--registration left,top,right,bottom] [--json]`.
/// Returns 0 clean, 3 warnings, 2 invalid input, 4 execution/output error.
pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    let options = match parse(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_PLAYFIELD_AUDIT_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let table = match crate::cli_path::resolve_table_file(&options.table) {
        Ok(table) => table,
        Err(error) => {
            eprintln!("VPX_PLAYFIELD_AUDIT_INVALID_INPUT: {error:#}");
            return 2;
        }
    };
    if !options.image.is_file() {
        eprintln!(
            "VPX_PLAYFIELD_AUDIT_INVALID_INPUT: {} is not a readable file",
            options.image.display()
        );
        return 2;
    }
    let extension = extension_of(&options.image);
    if !matches!(extension.as_str(), "png" | "jpg" | "jpeg") {
        eprintln!(
            "VPX_PLAYFIELD_AUDIT_INVALID_INPUT: --image must be a .png or .jpg/.jpeg file, not '.{extension}'"
        );
        return 2;
    }
    // Registration syntax is an input check, so reject bad syntax before opening
    // the table or image.
    if let Some(raw) = &options.registration
        && let Err(error) = parse_registration(raw)
    {
        eprintln!("VPX_PLAYFIELD_AUDIT_INVALID_INPUT: {error:#}");
        return 2;
    }
    let report = match audit(&table, &options.image, options.registration.as_deref()) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("VPX_PLAYFIELD_AUDIT_EXECUTION_ERROR: {error:#}");
            return 4;
        }
    };
    if options.json {
        match serde_json::to_string_pretty(&report) {
            Ok(text) => println!("{text}"),
            Err(error) => {
                eprintln!("VPX_PLAYFIELD_AUDIT_OUTPUT_ERROR: {error}");
                return 4;
            }
        }
    } else {
        println!(
            "playfield {} {}x{} {} bytes format={} memory_estimate={} table={:.1}x{:.1} vpu{}",
            report.image.path,
            report.image.width,
            report.image.height,
            report.image.bytes,
            report.image.format,
            report.image.decoded_rgba_bytes,
            report.table_bounds.width_vpu,
            report.table_bounds.height_vpu,
            if report.dimension_check.suspected_2x_texture == Some(true) {
                " 2x_texture=yes"
            } else {
                ""
            }
        );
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

    fn write_png(path: &Path, width: u32, height: u32) -> Result<()> {
        let image = image::RgbaImage::from_pixel(width, height, image::Rgba([20, 40, 60, 255]));
        image.save_with_format(path, image::ImageFormat::Png)?;
        Ok(())
    }

    fn table_with_bounds_and_playfield(path: &Path, width: u32, height: u32) -> Result<()> {
        vpx::new_minimal_vpx(path)?;
        let mut table = vpx::read(path)?;
        table.gamedata.left = 0.0;
        table.gamedata.top = 0.0;
        table.gamedata.right = 1000.0;
        table.gamedata.bottom = 2000.0;
        let image = image::RgbaImage::from_pixel(width, height, image::Rgba([1, 2, 3, 255]));
        let mut payload = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image).write_to(&mut payload, image::ImageFormat::Png)?;
        let name = "Playfield".to_string();
        table.gamedata.image = name.clone();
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
    fn matching_image_has_no_warnings_and_reports_2x_scale() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let table = dir.path().join("Table.vpx");
        table_with_bounds_and_playfield(&table, 2000, 4000)?;
        let image = dir.path().join("playfield.png");
        write_png(&image, 2000, 4000)?;
        let report = audit(&table, &image, Some("0,0,1000,2000"))?;
        assert_eq!(report.dimension_check.matches_stored_dimensions, Some(true));
        assert_eq!(report.dimension_check.suspected_2x_texture, Some(true));
        assert_eq!(report.dimension_check.uniform_scale, Some(true));
        assert_eq!(
            report
                .registration
                .as_ref()
                .and_then(|r| r.matches_table_bounds),
            Some(true)
        );
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        assert_eq!(report.stored_images.total, 1);
        assert_eq!(report.stored_images.referenced_images, 1);
        Ok(())
    }

    #[test]
    fn mismatch_or_bad_registration_produces_warnings() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let table = dir.path().join("Table.vpx");
        table_with_bounds_and_playfield(&table, 2000, 4000)?;
        let image = dir.path().join("playfield.jpg");
        // Encode a PNG payload but name it .jpg to exercise extension warning.
        write_png(&image, 1000, 1000)?;
        let report = audit(&table, &image, Some("0,0,500,2000"))?;
        let codes: Vec<&str> = report
            .warnings
            .iter()
            .map(|warning| warning.code.as_str())
            .collect();
        assert!(
            codes.contains(&"stored-image-dimensions-mismatch"),
            "{codes:?}"
        );
        assert!(
            codes.contains(&"playfield-aspect-ratio-mismatch"),
            "{codes:?}"
        );
        assert!(codes.contains(&"extension-format-mismatch"), "{codes:?}");
        assert!(codes.contains(&"registration-bounds-mismatch"), "{codes:?}");
        assert!(
            codes.contains(&"registration-aspect-ratio-mismatch"),
            "{codes:?}"
        );
        Ok(())
    }

    #[test]
    fn duplicate_and_orphan_stored_images_are_reported() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let table = dir.path().join("Table.vpx");
        table_with_bounds_and_playfield(&table, 2000, 4000)?;
        let mut stored = vpx::read(&table)?;
        let name = "Orphan".to_string();
        stored.add_or_replace_image(ImageData {
            name: name.clone(),
            path: "orphan.png".into(),
            width: 2,
            height: 2,
            jpeg: Some(vpin::vpx::pinbinary::PinBinary {
                name: name.clone(),
                path: "orphan.png".into(),
                internal_name: None,
                data: Vec::new(),
            }),
            ..Default::default()
        });
        stored.images.push(ImageData {
            name: "Playfield".into(),
            path: "playfield-dup.png".into(),
            width: 1,
            height: 1,
            ..Default::default()
        });
        stored.gamedata.images_size = stored.images.len() as u32;
        vpx::write(&table, &stored)?;
        let image = dir.path().join("playfield.png");
        write_png(&image, 2000, 4000)?;
        let report = audit(&table, &image, None)?;
        assert_eq!(report.stored_images.duplicate_names.len(), 1);
        assert!(report.stored_images.duplicate_names[0].len() == 2);
        assert!(
            report
                .stored_images
                .orphan_image_names
                .contains(&"Orphan".to_string())
        );
        let codes: Vec<&str> = report
            .warnings
            .iter()
            .map(|warning| warning.code.as_str())
            .collect();
        assert!(codes.contains(&"duplicate-stored-image-name"), "{codes:?}");
        assert!(codes.contains(&"orphan-stored-image-name"), "{codes:?}");
        assert!(
            codes.contains(&"stored-playfield-image-ambiguous"),
            "{codes:?}"
        );
        Ok(())
    }

    #[test]
    fn invalid_registration_is_input_error() {
        assert!(parse_registration("1,2,3").is_err());
        assert!(parse_registration("1,2,3,4,5").is_err());
        assert!(parse_registration("10,0,5,5").is_err());
        assert!(parse_registration("a,b,c,d").is_err());
        assert!(parse_registration("0,0,100,200").is_ok());
    }
}
