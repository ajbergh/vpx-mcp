//! Window-scoped capture (R3 of the conversion workflow).
//!
//! CLI only and never an MCP tool: the server never launches the player and
//! never reads the screen. `--window-capture` copies one screen region — the
//! desktop, the player window resolved by pid, or the ScoreView rectangle the
//! table's `.ini`/`.nix` sidecar stores — into a fresh PNG and records the
//! metadata the screenshot comparison expects, or `null`.
use crate::visual_compare::CaptureMetadata;
use anyhow::{Context, Result, bail};
use serde::Serialize;
use std::path::PathBuf;

/// Version of the report document.
pub const SCHEMA_VERSION: u32 = 1;
/// Largest region captured, per side.
const MAX_DIMENSION: u32 = 16_384;

/// What to capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Window {
    /// The player window of `--pid`, or the desktop when it cannot be resolved.
    Playfield,
    /// The ScoreView rectangle from the table's `.ini`/`.nix` sidecar.
    Scoreview,
    /// Alias of `scoreview`, for a player that draws its display in that window.
    Lcd,
    /// Alias of `scoreview`, for a DMD-style display window.
    Dmd,
    /// The whole primary screen.
    Desktop,
}

impl Window {
    /// Parses a `--window` value.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "playfield" => Some(Self::Playfield),
            "scoreview" => Some(Self::Scoreview),
            "lcd" => Some(Self::Lcd),
            "dmd" => Some(Self::Dmd),
            "desktop" => Some(Self::Desktop),
            _ => None,
        }
    }

    /// Name reported in the capture metadata and in receipts.
    pub fn name(self) -> &'static str {
        match self {
            Self::Playfield => "playfield",
            Self::Scoreview => "scoreview",
            Self::Lcd => "lcd",
            Self::Dmd => "dmd",
            Self::Desktop => "desktop",
        }
    }

    fn is_sidecar_window(self) -> bool {
        matches!(self, Self::Scoreview | Self::Lcd | Self::Dmd)
    }
}

/// Output image format for a capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureFormat {
    Png,
    Jpeg,
}

impl CaptureFormat {
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "png" => Some(Self::Png),
            "jpg" | "jpeg" => Some(Self::Jpeg),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpeg",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
        }
    }
}

/// One capture request.
#[derive(Debug, Clone)]
pub struct Options {
    pub window: Window,
    /// Table whose `.ini`/`.nix` sidecar places the ScoreView window.
    pub table: Option<PathBuf>,
    /// Player process whose window `playfield` resolves.
    pub pid: Option<u32>,
    /// Explicit `[left, top, right, bottom]` override.
    pub rect: Option<[i64; 4]>,
    /// Fresh PNG path.
    pub out: PathBuf,
    /// Capture metadata or `None` for `null`.
    pub metadata: Option<CaptureMetadata>,
    /// Optional fresh JSON report path.
    pub json: Option<PathBuf>,
    /// Output image format (default PNG).
    pub format: CaptureFormat,
    /// Downscale so the output width does not exceed this value.
    pub max_width: Option<u32>,
}

/// Result of one capture.
#[derive(Debug, Serialize)]
pub struct Report {
    pub schema_version: u32,
    pub file: String,
    pub sha256: String,
    pub window: &'static str,
    /// How the region was chosen: `explicit`, `sidecar`, `window`, `desktop`
    /// or `desktop-fallback`.
    pub basis: &'static str,
    pub rect: [i64; 4],
    pub width: u32,
    pub height: u32,
    /// Size of the written image file in bytes.
    pub bytes: u64,
    /// `png` or `jpeg`.
    pub format: String,
    /// The metadata the screenshot comparison expects, or null.
    pub metadata: Option<CaptureMetadata>,
    pub notes: Vec<String>,
}

/// Region for one request and how it was chosen.
fn resolve_rect(options: &Options) -> ([i64; 4], &'static str, Vec<String>) {
    let mut notes = Vec::new();
    let desktop = crate::win32::desktop_rect();
    if let Some(rect) = options.rect {
        return (rect, "explicit", notes);
    }
    match options.window {
        Window::Desktop => (desktop, "desktop", notes),
        Window::Playfield => match options.pid.and_then(crate::win32::find_window_any) {
            Some(window) => (window.rect, "window", notes),
            None => {
                notes.push(
                    "no player window was found for the pid; captured the desktop region".into(),
                );
                (desktop, "desktop-fallback", notes)
            }
        },
        window if window.is_sidecar_window() => {
            let rect = options
                .table
                .as_deref()
                .and_then(|table| crate::cli_path::resolve_table(table).ok())
                .as_deref()
                .and_then(crate::conversion_environment::table_scoreview_rect);
            match rect {
                Some(rect) => (rect, "sidecar", notes),
                None => {
                    notes.push(
                        "no ScoreView rectangle in the table's .ini/.nix sidecar; captured the desktop region"
                            .into(),
                    );
                    (desktop, "desktop-fallback", notes)
                }
            }
        }
        _ => (desktop, "desktop", notes),
    }
}

/// Clamps a region to the primary screen and checks it before capture.
fn clamp(rect: [i64; 4], screen: [i64; 4]) -> Result<[i64; 4]> {
    if screen[2] <= screen[0] || screen[3] <= screen[1] {
        bail!("the screen size is unknown; pass --rect left,top,right,bottom");
    }
    let clamped = [
        rect[0].max(screen[0]),
        rect[1].max(screen[1]),
        rect[2].min(screen[2]),
        rect[3].min(screen[3]),
    ];
    if clamped[2] <= clamped[0] || clamped[3] <= clamped[1] {
        bail!(
            "region {},{}–{},{} does not intersect the screen",
            rect[0],
            rect[1],
            rect[2],
            rect[3]
        );
    }
    Ok(clamped)
}

/// Captures one region, encodes it as PNG and writes it to a fresh path.
pub fn capture(options: &Options) -> Result<Report> {
    if std::fs::symlink_metadata(&options.out).is_ok() {
        bail!(
            "{} already exists or is a symlink/reparse point",
            options.out.display()
        );
    }
    let (rect, basis, mut notes) = resolve_rect(options);
    // An explicit rectangle is taken as given; anything else is clamped to the
    // primary screen so a sidecar rectangle cannot read outside it.
    let rect = match options.rect {
        Some(_) => rect,
        None => clamp(rect, crate::win32::desktop_rect())?,
    };
    let image = crate::win32::capture_rect(rect)?;
    if image.width > MAX_DIMENSION || image.height > MAX_DIMENSION {
        bail!("the captured region is larger than {MAX_DIMENSION} pixels");
    }
    let buffer = image::RgbaImage::from_raw(image.width, image.height, image.rgba)
        .context("the captured pixels do not match the region size")?;
    let mut dynamic = image::DynamicImage::ImageRgba8(buffer);
    if let Some(max_width) = options.max_width
        && max_width > 0
        && dynamic.width() > max_width
    {
        let height = ((u64::from(dynamic.height()) * u64::from(max_width))
            / u64::from(dynamic.width()))
        .max(1) as u32;
        dynamic = dynamic.resize_exact(max_width, height, image::imageops::FilterType::Triangle);
        notes.push(format!(
            "downscaled capture from {}x{} to {}x{}",
            image.width, image.height, max_width, height
        ));
    }
    let width = dynamic.width();
    let height = dynamic.height();
    let mut encoded = Vec::new();
    match options.format {
        CaptureFormat::Png => {
            dynamic.write_to(
                &mut std::io::Cursor::new(&mut encoded),
                image::ImageFormat::Png,
            )?;
        }
        CaptureFormat::Jpeg => {
            dynamic.to_rgb8().write_to(
                &mut std::io::Cursor::new(&mut encoded),
                image::ImageFormat::Jpeg,
            )?;
        }
    }
    if let Some(parent) = options
        .out
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Cannot create {}", parent.display()))?;
    }
    {
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&options.out)
            .with_context(|| format!("Cannot write {}", options.out.display()))?;
        file.write_all(&encoded)
            .with_context(|| format!("Cannot write {}", options.out.display()))?;
    }
    Ok(Report {
        schema_version: SCHEMA_VERSION,
        file: options.out.display().to_string(),
        sha256: crate::change_plan::sha(&encoded),
        window: options.window.name(),
        basis,
        rect,
        width,
        height,
        bytes: encoded.len() as u64,
        format: options.format.name().to_string(),
        metadata: options.metadata.clone(),
        notes,
    })
}

/// Reads `left,top,right,bottom`.
pub fn parse_rect(text: &str) -> Result<[i64; 4]> {
    let parts: Vec<&str> = text.split(',').map(str::trim).collect();
    if parts.len() != 4 {
        bail!("--rect expects `left,top,right,bottom`");
    }
    let mut rect = [0i64; 4];
    for (value, part) in rect.iter_mut().zip(&parts) {
        *value = part
            .parse()
            .with_context(|| format!("--rect value '{part}' is not an integer"))?;
    }
    Ok(rect)
}

/// Entry point for `--window-capture --window <kind> --out <fresh.png> …`.
pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    let options = match parse(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_WINDOW_CAPTURE_INVALID_INPUT: {error:#}");
            return 2;
        }
    };
    let report = match capture(&options) {
        Ok(report) => report,
        Err(error) => {
            let message = format!("{error:#}");
            if message.contains("already exists") {
                eprintln!("VPX_WINDOW_CAPTURE_OUTPUT_ERROR: {message}");
            } else {
                eprintln!("VPX_WINDOW_CAPTURE_EXECUTION_ERROR: {message}");
            }
            return 4;
        }
    };
    let text = match serde_json::to_string_pretty(&report) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("VPX_WINDOW_CAPTURE_OUTPUT_ERROR: {error}");
            return 4;
        }
    };
    if let Some(path) = &options.json {
        if path.exists() {
            eprintln!(
                "VPX_WINDOW_CAPTURE_OUTPUT_ERROR: {} already exists",
                path.display()
            );
            return 4;
        }
        if let Err(error) = std::fs::write(path, format!("{text}\n")) {
            eprintln!("VPX_WINDOW_CAPTURE_OUTPUT_ERROR: {error}");
            return 4;
        }
    }
    println!("{text}");
    0
}

fn parse(args: Vec<std::ffi::OsString>) -> Result<Options> {
    let mut window = None;
    let mut table = None;
    let mut pid = None;
    let mut rect = None;
    let mut out = None;
    let mut json = None;
    let mut camera = None;
    let mut render_settings = None;
    let mut lighting_state = None;
    let mut format = CaptureFormat::Png;
    let mut max_width = None;
    let mut args = args.into_iter();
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
            "--window" => {
                let value = next("--window")?;
                window = Some(Window::parse(&value).ok_or_else(|| {
                    anyhow::anyhow!("--window must be playfield, scoreview, lcd, dmd or desktop")
                })?);
            }
            "--table" => table = Some(PathBuf::from(next("--table")?)),
            "--pid" => pid = Some(next("--pid")?.parse().context("--pid must be a number")?),
            "--rect" => rect = Some(parse_rect(&next("--rect")?)?),
            "--out" => out = Some(PathBuf::from(next("--out")?)),
            "--json" => json = Some(PathBuf::from(next("--json")?)),
            "--camera" => camera = Some(next("--camera")?),
            "--render-settings" => render_settings = Some(next("--render-settings")?),
            "--lighting-state" => lighting_state = Some(next("--lighting-state")?),
            "--format" => {
                let value = next("--format")?;
                format = CaptureFormat::parse(&value)
                    .ok_or_else(|| anyhow::anyhow!("--format must be png or jpeg"))?;
            }
            "--max-width" => {
                let value: u32 = next("--max-width")?
                    .parse()
                    .context("--max-width must be a positive number")?;
                if value == 0 || value > MAX_DIMENSION {
                    bail!("--max-width must be between 1 and {MAX_DIMENSION}");
                }
                max_width = Some(value);
            }
            other => bail!("unknown option {other}"),
        }
    }
    let metadata = match (camera, render_settings, lighting_state) {
        (None, None, None) => None,
        (Some(camera), Some(render_settings), Some(lighting_state)) => Some(CaptureMetadata {
            camera,
            render_settings,
            lighting_state,
        }),
        _ => bail!("--camera, --render-settings and --lighting-state must be given together"),
    };
    Ok(Options {
        window: window.ok_or_else(|| anyhow::anyhow!("--window is required"))?,
        table,
        pid,
        rect,
        out: out.ok_or_else(|| anyhow::anyhow!("--out is required"))?,
        metadata,
        json,
        format,
        max_width,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_names_parse_and_aliases_are_sidecar_windows() {
        assert_eq!(Window::parse("scoreview"), Some(Window::Scoreview));
        assert_eq!(Window::parse("lcd"), Some(Window::Lcd));
        assert_eq!(Window::parse("dmd"), Some(Window::Dmd));
        assert_eq!(Window::parse("playfield"), Some(Window::Playfield));
        assert_eq!(Window::parse("desktop"), Some(Window::Desktop));
        assert_eq!(Window::parse("cabinet"), None);
        assert!(Window::Scoreview.is_sidecar_window());
        assert!(!Window::Playfield.is_sidecar_window());
    }

    #[test]
    fn a_region_outside_the_screen_is_refused_and_an_explicit_one_is_kept() {
        assert!(clamp([0, 0, 100, 100], [0, 0, 1920, 1080]).is_ok());
        assert_eq!(
            clamp([-50, -50, 100, 100], [0, 0, 1920, 1080]).unwrap(),
            [0, 0, 100, 100]
        );
        assert!(clamp([3000, 0, 4000, 100], [0, 0, 1920, 1080]).is_err());
        assert_eq!(parse_rect("2260,0,3440,760").unwrap(), [2260, 0, 3440, 760]);
        assert!(parse_rect("2260,0,3440").is_err());
    }

    #[test]
    fn the_sidecar_window_falls_back_to_the_desktop_with_a_note() {
        let dir = tempfile::tempdir().unwrap();
        let table = dir.path().join("Table.vpx");
        std::fs::write(&table, b"not a table").unwrap();
        let options = Options {
            window: Window::Scoreview,
            table: Some(table.clone()),
            pid: None,
            rect: None,
            out: dir.path().join("out.png"),
            metadata: None,
            json: None,
            format: CaptureFormat::Png,
            max_width: None,
        };
        let (_, basis, notes) = resolve_rect(&options);
        assert_eq!(basis, "desktop-fallback");
        assert!(notes[0].contains("ScoreView rectangle"), "{notes:?}");
        std::fs::write(
            table.with_extension("ini"),
            "ScoreView_Left = 10\nScoreView_Top = 20\nScoreView_Right = 110\nScoreView_Bottom = 120\n",
        )
        .unwrap();
        let (rect, basis, _) = resolve_rect(&options);
        assert_eq!(basis, "sidecar");
        assert_eq!(rect, [10, 20, 110, 120]);
    }
}
