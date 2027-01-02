//! Bounded image QA metrics for capture/look validation.
//!
//! Computes luminance percentiles, highlight fraction, saturation and neutral
//! fractions, and top/bottom luminance for PNG/JPEG captures. With `--reference`
//! it also reports channel and metric deltas against a target image. Decoding
//! is bounded (32 MiB input, 8192 px per side, 128 MiB allocation).
use anyhow::{Context, Result, bail};
use serde::Serialize;
use std::path::Path;

const MAX_BYTES: u64 = 32 * 1024 * 1024;
const MAX_DIMENSION: u32 = 8192;
const MAX_ALLOC: u64 = 128 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct Metrics {
    pub width: u32,
    pub height: u32,
    pub pixels: u64,
    pub mean_luma: f64,
    pub p95_luma: f64,
    pub p99_luma: f64,
    pub highlight_fraction: f64,
    pub saturation_mean: f64,
    pub neutral_fraction: f64,
    pub top_luma: f64,
    pub bottom_luma: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImageInfo {
    pub path: String,
    pub bytes: u64,
    pub metrics: Metrics,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReferenceDiff {
    pub path: String,
    pub same_dimensions: bool,
    pub mean_absolute_channel_error: Option<f64>,
    pub metrics: Metrics,
    pub mean_luma_delta: f64,
    pub saturation_delta: f64,
    pub highlight_fraction_delta: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub schema_version: u32,
    pub image: ImageInfo,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference: Option<ReferenceDiff>,
}

pub(crate) fn decode(path: &Path) -> Result<image::RgbaImage> {
    let metadata =
        std::fs::metadata(path).with_context(|| format!("Cannot read image {}", path.display()))?;
    if metadata.len() > MAX_BYTES {
        bail!("image exceeds the 32 MiB encoded-size limit");
    }
    let reader = image::ImageReader::open(path)
        .with_context(|| format!("Cannot open image {}", path.display()))?
        .with_guessed_format()
        .context("Cannot determine image format")?;
    let decoded = reader
        .decode()
        .with_context(|| format!("Cannot decode image {}", path.display()))?;
    let (width, height) = (decoded.width(), decoded.height());
    if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION {
        bail!(
            "image dimensions {}x{} exceed the {} px bound",
            width,
            height,
            MAX_DIMENSION
        );
    }
    if u64::from(width) * u64::from(height) * 4 > MAX_ALLOC {
        bail!("decoded image exceeds the 128 MiB allocation bound");
    }
    Ok(decoded.to_rgba8())
}

fn luma(r: u8, g: u8, b: u8) -> f64 {
    0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b)
}

fn metrics(image: &image::RgbaImage) -> Metrics {
    let (width, height) = image.dimensions();
    let total = u64::from(width) * u64::from(height);
    let mut histogram = [0u64; 256];
    let mut luma_sum = 0.0;
    let mut saturation_sum = 0.0;
    let mut neutral = 0u64;
    let mut highlight = 0u64;
    let (mut top_sum, mut top_count) = (0.0, 0u64);
    let (mut bottom_sum, mut bottom_count) = (0.0, 0u64);
    for (x, y, pixel) in image.enumerate_pixels() {
        let [r, g, b, _] = pixel.0;
        let y_val = luma(r, g, b);
        luma_sum += y_val;
        histogram[y_val.round().clamp(0.0, 255.0) as usize] += 1;
        if y_val >= 230.0 {
            highlight += 1;
        }
        let max = f64::from(r.max(g).max(b));
        let min = f64::from(r.min(g).min(b));
        let saturation = if max <= 0.0 { 0.0 } else { (max - min) / max };
        saturation_sum += saturation;
        if saturation <= 0.08 {
            neutral += 1;
        }
        if y < height / 2 {
            top_sum += y_val;
            top_count += 1;
        } else {
            bottom_sum += y_val;
            bottom_count += 1;
        }
        let _ = x;
    }
    let percentile = |fraction: f64| -> f64 {
        let target = (fraction * total as f64).ceil().max(1.0) as u64;
        let mut seen = 0u64;
        for (value, count) in histogram.iter().enumerate() {
            seen += *count;
            if seen >= target {
                return value as f64;
            }
        }
        255.0
    };
    let count = total.max(1) as f64;
    Metrics {
        width,
        height,
        pixels: total,
        mean_luma: luma_sum / count,
        p95_luma: percentile(0.95),
        p99_luma: percentile(0.99),
        highlight_fraction: highlight as f64 / count,
        saturation_mean: saturation_sum / count,
        neutral_fraction: neutral as f64 / count,
        top_luma: if top_count > 0 {
            top_sum / top_count as f64
        } else {
            0.0
        },
        bottom_luma: if bottom_count > 0 {
            bottom_sum / bottom_count as f64
        } else {
            0.0
        },
    }
}

fn mean_abs_error(a: &image::RgbaImage, b: &image::RgbaImage) -> Option<f64> {
    if a.dimensions() != b.dimensions() {
        return None;
    }
    let mut sum = 0.0f64;
    let mut count = 0u64;
    for (pa, pb) in a.pixels().zip(b.pixels()) {
        for channel in 0..3 {
            sum += f64::from(pa.0[channel].abs_diff(pb.0[channel]));
            count += 1;
        }
    }
    Some(sum / count.max(1) as f64)
}

/// Computes metrics for one image and optional reference diff.
pub fn analyze(path: &Path, reference: Option<&Path>) -> Result<Report> {
    let image = decode(path)?;
    let metrics_value = metrics(&image);
    let bytes = std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
    let image_info = ImageInfo {
        path: path.display().to_string(),
        bytes,
        metrics: metrics_value,
    };
    let reference_diff = match reference {
        Some(reference_path) => {
            let reference_image = decode(reference_path)?;
            let reference_metrics = metrics(&reference_image);
            let same_dimensions = image.dimensions() == reference_image.dimensions();
            Some(ReferenceDiff {
                path: reference_path.display().to_string(),
                same_dimensions,
                mean_absolute_channel_error: mean_abs_error(&image, &reference_image),
                mean_luma_delta: image_info.metrics.mean_luma - reference_metrics.mean_luma,
                saturation_delta: image_info.metrics.saturation_mean
                    - reference_metrics.saturation_mean,
                highlight_fraction_delta: image_info.metrics.highlight_fraction
                    - reference_metrics.highlight_fraction,
                metrics: reference_metrics,
            })
        }
        None => None,
    };
    Ok(Report {
        schema_version: 1,
        image: image_info,
        reference: reference_diff,
    })
}

fn parse(
    args: Vec<std::ffi::OsString>,
) -> Result<(std::path::PathBuf, Option<std::path::PathBuf>, bool)> {
    let mut image = None;
    let mut reference = None;
    let mut json = false;
    let mut iter = args.into_iter();
    while let Some(value) = iter.next() {
        let text = value
            .into_string()
            .map_err(|_| anyhow::anyhow!("arguments must be Unicode"))?;
        match text.as_str() {
            "--reference" => {
                let path = iter
                    .next()
                    .and_then(|value| value.into_string().ok())
                    .ok_or_else(|| anyhow::anyhow!("--reference requires a path"))?;
                if reference.replace(std::path::PathBuf::from(path)).is_some() {
                    bail!("--reference may be supplied once");
                }
            }
            "--json" => json = true,
            other if other.starts_with('-') => bail!("unknown option {other}"),
            other => {
                if image.replace(std::path::PathBuf::from(other)).is_some() {
                    bail!("exactly one image path is accepted");
                }
            }
        }
    }
    Ok((
        image.ok_or_else(|| anyhow::anyhow!("an image path is required"))?,
        reference,
        json,
    ))
}

/// Entry point for `--image-metrics <image> [--reference <image>] [--json]`.
/// Returns 0 on success, 2 invalid input, 4 execution/output error.
pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    let (image, reference, json) = match parse(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_IMAGE_METRICS_INVALID_INPUT: {error}");
            return 2;
        }
    };
    if !image.is_file() {
        eprintln!(
            "VPX_IMAGE_METRICS_INVALID_INPUT: {} is not a readable file",
            image.display()
        );
        return 2;
    }
    let report = match analyze(&image, reference.as_deref()) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("VPX_IMAGE_METRICS_EXECUTION_ERROR: {error:#}");
            return 4;
        }
    };
    if json {
        match serde_json::to_string_pretty(&report) {
            Ok(text) => println!("{text}"),
            Err(error) => {
                eprintln!("VPX_IMAGE_METRICS_OUTPUT_ERROR: {error}");
                return 4;
            }
        }
        return 0;
    }
    let m = &report.image.metrics;
    println!(
        "image {} {}x{} mean={:.1} p95={:.0} p99={:.0} highlights={:.3} saturation={:.3} neutral={:.3} top={:.1} bottom={:.1}",
        report.image.path,
        m.width,
        m.height,
        m.mean_luma,
        m.p95_luma,
        m.p99_luma,
        m.highlight_fraction,
        m.saturation_mean,
        m.neutral_fraction,
        m.top_luma,
        m.bottom_luma
    );
    if let Some(reference) = &report.reference {
        println!(
            "reference {} same_dimensions={} mae={} delta_mean_luma={:.2} delta_saturation={:.3}",
            reference.path,
            reference.same_dimensions,
            reference
                .mean_absolute_channel_error
                .map(|value| format!("{value:.2}"))
                .unwrap_or_else(|| "n/a".into()),
            reference.mean_luma_delta,
            reference.saturation_delta
        );
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_png(path: &Path, color: [u8; 3]) {
        let mut image = image::RgbaImage::new(4, 4);
        for pixel in image.pixels_mut() {
            *pixel = image::Rgba([color[0], color[1], color[2], 255]);
        }
        image.save(path).expect("write png");
    }

    #[test]
    fn metrics_are_deterministic_and_reference_diff_works() {
        let dir = tempfile::tempdir().unwrap();
        let bright = dir.path().join("bright.png");
        let dark = dir.path().join("dark.png");
        write_png(&bright, [250, 250, 250]);
        write_png(&dark, [10, 10, 10]);
        let report = analyze(&bright, Some(&dark)).unwrap();
        let m = &report.image.metrics;
        assert_eq!((m.width, m.height), (4, 4));
        assert!(m.mean_luma > 240.0);
        assert_eq!(m.highlight_fraction, 1.0);
        assert_eq!(m.neutral_fraction, 1.0);
        assert_eq!(m.saturation_mean, 0.0);
        let reference = report.reference.unwrap();
        assert!(reference.same_dimensions);
        assert!(reference.mean_absolute_channel_error.unwrap() > 200.0);
        assert!(reference.mean_luma_delta > 200.0);
    }
}
