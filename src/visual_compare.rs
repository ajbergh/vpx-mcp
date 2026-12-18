use crate::{asset_plan, change_plan};
use anyhow::{Context, Result, bail};
use image::{ImageFormat, ImageReader, Limits};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{fs, io::Cursor, path::Path};

const MAX_BYTES: u64 = 32 * 1024 * 1024;
const MAX_DIMENSION: u32 = 4096;
const MAX_DECODE_ALLOC: u64 = 128 * 1024 * 1024;

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CaptureMetadata {
    pub camera: String,
    pub render_settings: String,
    pub lighting_state: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub original_path: String,
    pub modified_path: String,
    pub original_metadata: CaptureMetadata,
    pub modified_metadata: CaptureMetadata,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct ImageFingerprint {
    pub sha256: String,
    pub bytes: u64,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Report {
    pub schema_version: u32,
    pub status: String,
    pub original: ImageFingerprint,
    pub modified: ImageFingerprint,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub exact_pixel_match: Option<bool>,
    pub differing_pixels: Option<u64>,
    pub mean_absolute_channel_error: Option<f64>,
    pub metadata_matches: bool,
    pub limits: Vec<String>,
}

fn validate_metadata(metadata: &CaptureMetadata) -> Result<()> {
    for (name, value) in [
        ("camera", &metadata.camera),
        ("render_settings", &metadata.render_settings),
        ("lighting_state", &metadata.lighting_state),
    ] {
        if value.trim().is_empty() || value.len() > 256 || value.contains(['\r', '\n']) {
            bail!("{name} metadata must be 1–256 bytes on one line");
        }
    }
    Ok(())
}

fn image_format(path: &Path) -> Result<ImageFormat> {
    match path.extension().and_then(|extension| extension.to_str()) {
        Some(extension) if extension.eq_ignore_ascii_case("png") => Ok(ImageFormat::Png),
        Some(extension)
            if extension.eq_ignore_ascii_case("jpg") || extension.eq_ignore_ascii_case("jpeg") =>
        {
            Ok(ImageFormat::Jpeg)
        }
        _ => bail!("Screenshots must use PNG or JPEG files"),
    }
}

fn decode(bytes: &[u8], format: ImageFormat) -> Result<image::RgbaImage> {
    if bytes.is_empty() || bytes.len() as u64 > MAX_BYTES {
        bail!("Screenshot is empty or exceeds the 32 MiB encoded-size limit");
    }
    if image::guess_format(bytes)? != format {
        bail!("Screenshot content does not match its PNG/JPEG extension");
    }
    let (width, height) = ImageReader::with_format(Cursor::new(bytes), format).into_dimensions()?;
    if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION {
        bail!("Screenshot dimensions must be between 1 and 4096 pixels per side");
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_DIMENSION);
    limits.max_image_height = Some(MAX_DIMENSION);
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits);
    let image = reader.decode().context("Cannot decode screenshot")?;
    Ok(image.to_rgba8())
}

fn read_image(root: &Path, relative_path: &str) -> Result<(Vec<u8>, image::RgbaImage)> {
    let path = asset_plan::resolve_file(root, relative_path)?;
    let metadata = fs::metadata(&path)?;
    if !metadata.is_file() || metadata.len() > MAX_BYTES {
        bail!("Screenshot must be a regular file no larger than 32 MiB");
    }
    let format = image_format(&path)?;
    let bytes = fs::read(&path)?;
    if bytes.len() as u64 != metadata.len() {
        bail!("Screenshot changed while it was read");
    }
    let decoded = decode(&bytes, format)?;
    Ok((bytes, decoded))
}

pub fn compare(root: &Path, request: &Request) -> Result<Report> {
    validate_metadata(&request.original_metadata)?;
    validate_metadata(&request.modified_metadata)?;
    let original_path = asset_plan::resolve_file(root, &request.original_path)?;
    let modified_path = asset_plan::resolve_file(root, &request.modified_path)?;
    let (original_bytes, original_image) = read_image(root, &request.original_path)?;
    let (modified_bytes, modified_image) = read_image(root, &request.modified_path)?;
    let original = ImageFingerprint {
        sha256: change_plan::sha(&original_bytes),
        bytes: original_bytes.len() as u64,
    };
    let modified = ImageFingerprint {
        sha256: change_plan::sha(&modified_bytes),
        bytes: modified_bytes.len() as u64,
    };

    let metadata_verified = request.original_metadata == request.modified_metadata;
    let dimensions_match = original_image.dimensions() == modified_image.dimensions();
    let (status, width, height, exact_pixel_match, differing_pixels, mean_absolute_channel_error) =
        if !metadata_verified {
            (
                "incomparable_metadata_mismatch",
                None,
                None,
                None,
                None,
                None,
            )
        } else if !dimensions_match {
            (
                "incomparable_dimensions_mismatch",
                None,
                None,
                None,
                None,
                None,
            )
        } else {
            let mut differing = 0u64;
            let mut channel_error = 0u64;
            for (left, right) in original_image.pixels().zip(modified_image.pixels()) {
                let mut pixel_differs = false;
                for channel in 0..4 {
                    let delta = u64::from(left[channel].abs_diff(right[channel]));
                    channel_error += delta;
                    pixel_differs |= delta != 0;
                }
                differing += u64::from(pixel_differs);
            }
            let (width, height) = original_image.dimensions();
            let channels = u64::from(width) * u64::from(height) * 4;
            (
                "compared",
                Some(width),
                Some(height),
                Some(differing == 0),
                Some(differing),
                Some(channel_error as f64 / channels as f64),
            )
        };

    if change_plan::fingerprint(&original_path)?.sha256 != original.sha256
        || change_plan::fingerprint(&modified_path)?.sha256 != modified.sha256
    {
        bail!("Screenshot changed during comparison");
    }

    Ok(Report {
        schema_version: 1,
        status: status.into(),
        original,
        modified,
        width,
        height,
        exact_pixel_match,
        differing_pixels,
        mean_absolute_channel_error,
        metadata_matches: metadata_verified,
        limits: vec![
            "Capture metadata is supplied by the caller and is not independently verified.".into(),
            "Pixel metrics compare decoded RGBA values; they do not establish perceptual, lighting, or gameplay equivalence.".into(),
            "Matching metadata and dimensions are required; camera, render settings, and lighting state must be described consistently.".into(),
            "PNG/JPEG only; each image is limited to 32 MiB, 4096 pixels per side, and 128 MiB decoded allocation.".into(),
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};

    fn metadata() -> CaptureMetadata {
        CaptureMetadata {
            camera: "playfield-top".into(),
            render_settings: "desktop-1080p".into(),
            lighting_state: "GI-on".into(),
        }
    }

    #[test]
    fn compares_images_only_when_metadata_matches() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        let original = ImageBuffer::from_pixel(2, 1, Rgba::<u8>([0, 0, 0, 255]));
        let modified = ImageBuffer::from_pixel(2, 1, Rgba::<u8>([0, 0, 0, 255]));
        original.save(root.join("original.png"))?;
        modified.save(root.join("modified.png"))?;
        let request = Request {
            original_path: "original.png".into(),
            modified_path: "modified.png".into(),
            original_metadata: metadata(),
            modified_metadata: metadata(),
        };
        let report = compare(root, &request)?;
        assert_eq!(report.status, "compared");
        assert_eq!(report.width, Some(2));
        assert_eq!(report.height, Some(1));
        assert_eq!(report.exact_pixel_match, Some(true));
        assert_eq!(report.differing_pixels, Some(0));
        assert_eq!(report.mean_absolute_channel_error, Some(0.0));

        let mut mismatch = request;
        mismatch.modified_metadata.camera = "different-camera".into();
        let report = compare(root, &mismatch)?;
        assert_eq!(report.status, "incomparable_metadata_mismatch");
        assert_eq!(report.exact_pixel_match, None);
        assert!(!report.metadata_matches);
        Ok(())
    }

    #[test]
    fn rejects_paths_outside_root_and_reports_pixel_changes() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        ImageBuffer::from_pixel(1, 1, Rgba::<u8>([0, 0, 0, 255])).save(root.join("a.png"))?;
        ImageBuffer::from_pixel(1, 1, Rgba::<u8>([10, 0, 0, 255])).save(root.join("b.png"))?;
        let request = Request {
            original_path: "a.png".into(),
            modified_path: "b.png".into(),
            original_metadata: metadata(),
            modified_metadata: metadata(),
        };
        let report = compare(root, &request)?;
        assert_eq!(report.exact_pixel_match, Some(false));
        assert_eq!(report.differing_pixels, Some(1));
        assert_eq!(report.mean_absolute_channel_error, Some(2.5));

        ImageBuffer::from_pixel(2, 1, Rgba::<u8>([0, 0, 0, 255])).save(root.join("wide.png"))?;
        let mut dimension_mismatch = request.clone();
        dimension_mismatch.modified_path = "wide.png".into();
        let report = compare(root, &dimension_mismatch)?;
        assert_eq!(report.status, "incomparable_dimensions_mismatch");
        assert_eq!(report.differing_pixels, None);

        let mut outside = request;
        outside.original_path = "../a.png".into();
        assert!(compare(root, &outside).is_err());
        Ok(())
    }
}
