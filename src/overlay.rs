//! Object-alignment QA overlay rendering.
//!
//! Renders labeled markers for stored table objects over a playfield image so
//! coordinate registration can be checked visually. Marker positions use the
//! stored GameData playfield bounds and the image dimensions (`x` right, `y`
//! down, matching VPX table units). Output is always a fresh PNG; the input
//! image and table are never modified.
//!
//! Bounds: at most 2000 markers and playfield images up to 8192 px per side
//! and 32 MiB encoded / 128 MiB decoded (shared with `--image-metrics`).
use crate::image_metrics;
use crate::object_index::{self, Query};
use anyhow::{Context, Result, bail};
use serde::Serialize;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Maximum markers rendered on one overlay.
pub const MAX_MARKERS: usize = 2000;
const MAX_LABEL_CHARS: usize = 48;
const MARKER_RADIUS: i32 = 6;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TableSummary {
    pub path: String,
    pub sha256: String,
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ImageSummary {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct OutputSummary {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub bytes: usize,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Counts {
    pub table_items: usize,
    pub selected_objects: usize,
    pub markers_rendered: usize,
    pub skipped_no_position: usize,
    pub skipped_out_of_bounds: usize,
    pub truncated: bool,
    pub marker_limit: usize,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct MarkerRow {
    pub index: usize,
    pub name: String,
    #[serde(rename = "type")]
    pub item_type: String,
    pub x: f32,
    pub y: f32,
    pub pixel_x: i32,
    pub pixel_y: i32,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Summary {
    pub schema_version: u32,
    pub table: TableSummary,
    pub image: ImageSummary,
    pub output: OutputSummary,
    pub types: Vec<String>,
    pub counts: Counts,
    pub markers: Vec<MarkerRow>,
}

fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn blend_pixel(image: &mut image::RgbaImage, x: i32, y: i32, color: [u8; 4]) {
    let (width, height) = image.dimensions();
    if x < 0 || y < 0 || x >= width as i32 || y >= height as i32 {
        return;
    }
    let pixel = image.get_pixel_mut(x as u32, y as u32);
    let alpha = u32::from(color[3]);
    let inverse = 255 - alpha;
    for channel in 0..3 {
        let source = u32::from(color[channel]) * alpha;
        let destination = u32::from(pixel.0[channel]) * inverse;
        pixel.0[channel] = ((source + destination + 127) / 255) as u8;
    }
    pixel.0[3] = 255;
}

fn draw_circle(
    image: &mut image::RgbaImage,
    cx: i32,
    cy: i32,
    radius: i32,
    filled: bool,
    color: [u8; 4],
) {
    for dy in -radius..=radius {
        for dx in -radius..=radius {
            let distance_sq = dx * dx + dy * dy;
            let outer = radius * radius;
            let inner = (radius - 1).max(0) * (radius - 1).max(0);
            let inside = if filled {
                distance_sq <= outer
            } else {
                distance_sq <= outer && distance_sq >= inner
            };
            if inside {
                blend_pixel(image, cx + dx, cy + dy, color);
            }
        }
    }
}

fn draw_crosshair(image: &mut image::RgbaImage, cx: i32, cy: i32, color: [u8; 4]) {
    for delta in -8..=8 {
        blend_pixel(image, cx + delta, cy, color);
        blend_pixel(image, cx, cy + delta, color);
    }
}

fn draw_rect(
    image: &mut image::RgbaImage,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    color: [u8; 4],
) {
    for py in y..y + height {
        for px in x..x + width {
            blend_pixel(image, px, py, color);
        }
    }
}

/// Compact 5x7 bitmap glyph rows (bit 4 is the leftmost column). Lowercase is
/// rendered as uppercase; unsupported characters render as `?`.
pub(crate) fn glyph(character: char) -> [u8; 7] {
    let upper = character.to_ascii_uppercase();
    match upper {
        ' ' => [0, 0, 0, 0, 0, 0, 0],
        '0' => [
            0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
        ],
        '1' => [
            0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        '2' => [
            0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111,
        ],
        '3' => [
            0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
        '4' => [
            0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
        ],
        '5' => [
            0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
        ],
        '6' => [
            0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
        ],
        '7' => [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
        ],
        '8' => [
            0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
        ],
        '9' => [
            0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100,
        ],
        'A' => [
            0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
        'B' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110,
        ],
        'C' => [
            0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110,
        ],
        'D' => [
            0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100,
        ],
        'E' => [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111,
        ],
        'F' => [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000,
        ],
        'G' => [
            0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01111,
        ],
        'H' => [
            0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
        'I' => [
            0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        'J' => [
            0b00111, 0b00010, 0b00010, 0b00010, 0b00010, 0b10010, 0b01100,
        ],
        'K' => [
            0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001,
        ],
        'L' => [
            0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111,
        ],
        'M' => [
            0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001,
        ],
        'N' => [
            0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001,
        ],
        'O' => [
            0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        'P' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000,
        ],
        'Q' => [
            0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101,
        ],
        'R' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001,
        ],
        'S' => [
            0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
        'T' => [
            0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100,
        ],
        'U' => [
            0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        'V' => [
            0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100,
        ],
        'W' => [
            0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b10101, 0b01010,
        ],
        'X' => [
            0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001,
        ],
        'Y' => [
            0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100,
        ],
        'Z' => [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111,
        ],
        '-' => [0, 0, 0, 0b11111, 0, 0, 0],
        '_' => [0, 0, 0, 0, 0, 0, 0b11111],
        '.' => [0, 0, 0, 0, 0, 0b01100, 0b01100],
        ':' => [0, 0b00100, 0b00100, 0, 0b00100, 0b00100, 0],
        '/' => [
            0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000,
        ],
        '#' => [
            0b01010, 0b01010, 0b11111, 0b01010, 0b11111, 0b01010, 0b01010,
        ],
        '(' => [
            0b00010, 0b00100, 0b01000, 0b01000, 0b01000, 0b00100, 0b00010,
        ],
        ')' => [
            0b01000, 0b00100, 0b00010, 0b00010, 0b00010, 0b00100, 0b01000,
        ],
        '+' => [0, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0],
        '=' => [0, 0, 0b11111, 0, 0b11111, 0, 0],
        '?' => [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0, 0b00100],
        _ => [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0, 0b00100],
    }
}

fn draw_label(
    image: &mut image::RgbaImage,
    anchor_x: i32,
    anchor_y: i32,
    text: &str,
    foreground: [u8; 4],
    background: [u8; 4],
) {
    let (width, height) = image.dimensions();
    let max_chars = (width as usize / 6).clamp(1, MAX_LABEL_CHARS);
    let chars: Vec<char> = text.chars().take(max_chars).collect();
    if chars.is_empty() {
        return;
    }
    let text_width = (chars.len() * 6) as i32 - 1;
    let text_height = 7;
    let pad = 2;
    let mut x = anchor_x + MARKER_RADIUS + 3;
    if x + text_width + pad * 2 > width as i32 {
        x = anchor_x - MARKER_RADIUS - 3 - text_width;
    }
    let mut y = anchor_y - text_height / 2;
    let max_x = (width as i32 - text_width - pad * 2).max(0);
    let max_y = (height as i32 - text_height - pad * 2).max(0);
    x = x.clamp(0, max_x) + pad;
    y = y.clamp(0, max_y) + pad;
    draw_rect(
        image,
        x - pad,
        y - pad,
        text_width + pad * 2,
        text_height + pad * 2,
        background,
    );
    for (position, character) in chars.iter().enumerate() {
        let rows = glyph(*character);
        let base_x = x + position as i32 * 6;
        for (row_index, row) in rows.iter().enumerate() {
            for column in 0..5 {
                if row & (1 << (4 - column)) != 0 {
                    blend_pixel(
                        image,
                        base_x + column as i32,
                        y + row_index as i32,
                        foreground,
                    );
                }
            }
        }
    }
}

/// Validates paths and renders the overlay PNG. All failures are execution
/// errors; the CLI maps missing/invalid arguments to exit code 2.
pub fn render(table: &Path, image_path: &Path, out: &Path, types: &[String]) -> Result<Summary> {
    if out.exists() {
        bail!("{} already exists", out.display());
    }
    let image_bytes = std::fs::metadata(image_path)
        .with_context(|| format!("Cannot read image {}", image_path.display()))?
        .len();
    let mut base = image_metrics::decode(image_path)
        .with_context(|| format!("Cannot decode image {}", image_path.display()))?;
    let (image_width, image_height) = base.dimensions();
    let query = Query {
        types: types.to_vec(),
        include_points: false,
        offset: 0,
        limit: MAX_MARKERS,
    };
    let (index, bounds) = object_index::index_and_bounds(table, &query)
        .context("Cannot read table objects and playfield bounds")?;
    let table_width = bounds.width();
    let table_height = bounds.height();
    if !table_width.is_finite()
        || !table_height.is_finite()
        || table_width <= 0.0
        || table_height <= 0.0
        || !bounds.left.is_finite()
        || !bounds.top.is_finite()
        || !bounds.right.is_finite()
        || !bounds.bottom.is_finite()
    {
        bail!("table stores no valid playfield coordinate bounds");
    }

    let mut markers = Vec::new();
    let mut skipped_no_position = 0usize;
    let mut skipped_out_of_bounds = 0usize;
    let marker_color = [255, 228, 0, 255];
    let outline = [0, 0, 0, 235];
    for item in &index.items {
        let (Some(x), Some(y)) = (item.x, item.y) else {
            skipped_no_position += 1;
            continue;
        };
        if !x.is_finite()
            || !y.is_finite()
            || x < bounds.left
            || x > bounds.right
            || y < bounds.top
            || y > bounds.bottom
        {
            skipped_out_of_bounds += 1;
            continue;
        }
        let normalized_x = f64::from(x - bounds.left) / f64::from(table_width);
        let normalized_y = f64::from(y - bounds.top) / f64::from(table_height);
        let pixel_x = ((normalized_x * f64::from(image_width)).floor() as i32)
            .clamp(0, image_width.saturating_sub(1) as i32);
        let pixel_y = ((normalized_y * f64::from(image_height)).floor() as i32)
            .clamp(0, image_height.saturating_sub(1) as i32);
        draw_crosshair(&mut base, pixel_x, pixel_y, outline);
        draw_circle(&mut base, pixel_x, pixel_y, MARKER_RADIUS, false, outline);
        draw_circle(
            &mut base,
            pixel_x,
            pixel_y,
            MARKER_RADIUS - 1,
            true,
            marker_color,
        );
        draw_circle(&mut base, pixel_x, pixel_y, 2, true, outline);
        let label = format!("{}#{}", item.name, item.index);
        draw_label(
            &mut base,
            pixel_x,
            pixel_y,
            &label,
            [255, 255, 255, 255],
            [0, 0, 0, 220],
        );
        markers.push(MarkerRow {
            index: item.index,
            name: item.name.clone(),
            item_type: item.item_type.clone(),
            x,
            y,
            pixel_x,
            pixel_y,
        });
    }

    let mut png = Vec::new();
    {
        use image::ImageEncoder;
        let encoder = image::codecs::png::PngEncoder::new(&mut png);
        encoder
            .write_image(
                base.as_raw(),
                image_width,
                image_height,
                image::ExtendedColorType::Rgba8,
            )
            .context("Cannot encode overlay PNG")?;
    }
    if let Some(parent) = out.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Cannot create {}", parent.display()))?;
    }
    let mut file = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(out)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            bail!("{} already exists", out.display());
        }
        Err(error) => {
            return Err(error).with_context(|| format!("Cannot create {}", out.display()));
        }
    };
    if let Err(error) = file
        .write_all(&png)
        .with_context(|| format!("Cannot write {}", out.display()))
    {
        let _ = std::fs::remove_file(out);
        return Err(error);
    }
    let output_sha = sha256(&png);
    let output_bytes = png.len();
    let truncated = index.next_offset.is_some();
    let selected_objects = index.counts.returned;
    let table_items = index.counts.total;
    Ok(Summary {
        schema_version: 1,
        table: TableSummary {
            path: index.table.path,
            sha256: index.table.sha256,
            left: bounds.left,
            top: bounds.top,
            right: bounds.right,
            bottom: bounds.bottom,
            width: table_width,
            height: table_height,
        },
        image: ImageSummary {
            path: image_path.display().to_string(),
            width: image_width,
            height: image_height,
            bytes: image_bytes,
        },
        output: OutputSummary {
            path: out.display().to_string(),
            width: image_width,
            height: image_height,
            bytes: output_bytes,
            sha256: output_sha,
        },
        types: types.to_vec(),
        counts: Counts {
            table_items,
            selected_objects,
            markers_rendered: markers.len(),
            skipped_no_position,
            skipped_out_of_bounds,
            truncated,
            marker_limit: MAX_MARKERS,
        },
        markers,
    })
}

struct Options {
    table: PathBuf,
    image: PathBuf,
    out: PathBuf,
    types: Vec<String>,
    _json: bool,
}

fn parse(args: Vec<std::ffi::OsString>) -> Result<Options> {
    let mut args = args.into_iter();
    let mut table = None;
    let mut image = None;
    let mut out = None;
    let mut types = Vec::new();
    let mut json = false;
    while let Some(value) = args.next() {
        let text = value
            .into_string()
            .map_err(|_| anyhow::anyhow!("arguments must be Unicode"))?;
        let mut next = |name: &str| -> Result<String> {
            args.next()
                .and_then(|value| value.into_string().ok())
                .ok_or_else(|| anyhow::anyhow!("{name} requires a value"))
        };
        match text.as_str() {
            "--image" => {
                if image.replace(PathBuf::from(next("--image")?)).is_some() {
                    bail!("--image may be supplied once");
                }
            }
            "--out" => {
                if out.replace(PathBuf::from(next("--out")?)).is_some() {
                    bail!("--out may be supplied once");
                }
            }
            "--types" => {
                types = next("--types")?
                    .split(',')
                    .map(|name| name.trim().to_string())
                    .filter(|name| !name.is_empty())
                    .collect();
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
        image: image.ok_or_else(|| anyhow::anyhow!("--image is required"))?,
        out: out.ok_or_else(|| anyhow::anyhow!("--out is required"))?,
        types,
        _json: json,
    })
}

/// Entry point for `--overlay-objects <table.vpx> --image <playfield.png>
/// --out <fresh.png> [--types a,b] [--json]`.
/// Returns `0` written, `2` invalid input, `4` execution/output error.
pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    let options = match parse(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_OVERLAY_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let table = match crate::cli_path::resolve_table_file(&options.table) {
        Ok(table) => table,
        Err(error) => {
            eprintln!("VPX_OVERLAY_INVALID_INPUT: {error:#}");
            return 2;
        }
    };
    if !options.image.is_file() {
        eprintln!(
            "VPX_OVERLAY_INVALID_INPUT: image {} is not a readable file",
            options.image.display()
        );
        return 2;
    }
    if options.out.exists() {
        eprintln!(
            "VPX_OVERLAY_OUTPUT_ERROR: {} already exists",
            options.out.display()
        );
        return 4;
    }
    let summary = match render(&table, &options.image, &options.out, &options.types) {
        Ok(summary) => summary,
        Err(error) => {
            eprintln!("VPX_OVERLAY_EXECUTION_ERROR: {error:#}");
            return 4;
        }
    };
    match serde_json::to_string_pretty(&summary) {
        Ok(text) => {
            println!("{text}");
            0
        }
        Err(error) => {
            eprintln!("VPX_OVERLAY_OUTPUT_ERROR: {error}");
            4
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vpin::vpx::gameitem::GameItemEnum;

    fn table_with_objects(path: &Path) -> Result<()> {
        vpin::vpx::new_minimal_vpx(path)?;
        let mut table = vpin::vpx::read(path)?;
        table.gamedata.left = 0.0;
        table.gamedata.top = 0.0;
        table.gamedata.right = 100.0;
        table.gamedata.bottom = 200.0;
        let mut trigger = vpin::vpx::gameitem::trigger::Trigger::default();
        trigger.name = "Sw13".to_string();
        trigger.center.x = 50.0;
        trigger.center.y = 100.0;
        trigger.radius = 10.0;
        table.add_game_item(GameItemEnum::Trigger(trigger));
        let mut light = vpin::vpx::gameitem::light::Light::default();
        light.name = "L41".to_string();
        light.center.x = 20.0;
        light.center.y = 180.0;
        table.add_game_item(GameItemEnum::Light(light));
        vpin::vpx::write(path, &table)?;
        Ok(())
    }

    fn png(path: &Path, width: u32, height: u32) -> Result<()> {
        let image = image::RgbaImage::from_pixel(width, height, image::Rgba([20, 40, 60, 255]));
        image.save(path)?;
        Ok(())
    }

    #[test]
    fn renders_markers_at_scaled_coordinates_and_refuses_clobber() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let table = dir.path().join("Overlay.vpx");
        table_with_objects(&table)?;
        let image = dir.path().join("playfield.png");
        png(&image, 100, 200)?;
        let out = dir.path().join("overlay.png");
        let summary = render(&table, &image, &out, &[])?;
        assert_eq!(summary.output.width, 100);
        assert_eq!(summary.output.height, 200);
        assert_eq!(summary.counts.table_items, 2);
        assert_eq!(summary.counts.markers_rendered, 2);
        assert_eq!(summary.counts.skipped_no_position, 0);
        let trigger = summary
            .markers
            .iter()
            .find(|marker| marker.name == "Sw13")
            .unwrap();
        assert_eq!((trigger.pixel_x, trigger.pixel_y), (50, 100));
        let light = summary
            .markers
            .iter()
            .find(|marker| marker.name == "L41")
            .unwrap();
        assert_eq!((light.pixel_x, light.pixel_y), (20, 180));
        let decoded = image_metrics::decode(&out)?;
        assert_eq!(decoded.dimensions(), (100, 200));
        assert_ne!(decoded.get_pixel(50, 100), &image::Rgba([20, 40, 60, 255]));
        assert!(render(&table, &image, &out, &[]).is_err(), "no clobber");

        let filtered = dir.path().join("filtered.png");
        let summary = render(&table, &image, &filtered, &["trigger".into()])?;
        assert_eq!(summary.counts.markers_rendered, 1);
        assert_eq!(summary.markers[0].name, "Sw13");
        Ok(())
    }

    #[test]
    fn skips_objects_without_positions_or_outside_bounds() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let table = dir.path().join("Outside.vpx");
        vpin::vpx::new_minimal_vpx(&table)?;
        let mut data = vpin::vpx::read(&table)?;
        data.gamedata.left = 0.0;
        data.gamedata.top = 0.0;
        data.gamedata.right = 100.0;
        data.gamedata.bottom = 100.0;
        let mut trigger = vpin::vpx::gameitem::trigger::Trigger::default();
        trigger.name = "Outside".to_string();
        trigger.center.x = 500.0;
        trigger.center.y = 500.0;
        data.add_game_item(GameItemEnum::Trigger(trigger));
        let mut reel = vpin::vpx::gameitem::reel::Reel::default();
        reel.name = "NoPosition".to_string();
        data.add_game_item(GameItemEnum::Reel(reel));
        vpin::vpx::write(&table, &data)?;
        let image = dir.path().join("pf.png");
        png(&image, 50, 50)?;
        let out = dir.path().join("out.png");
        let summary = render(&table, &image, &out, &[])?;
        assert_eq!(summary.counts.markers_rendered, 0);
        assert_eq!(summary.counts.skipped_out_of_bounds, 1);
        assert_eq!(summary.counts.skipped_no_position, 1);
        assert!(out.is_file());
        Ok(())
    }
}
