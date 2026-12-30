use crate::config::ResolvedConfig;
use crate::describe_exit;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{ImageFormat, ImageReader};
use std::fmt::{Display, Formatter};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::str::FromStr;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use std::{fs, io, thread};

/// JPEG quality (0-100) used when encoding to jpg.
const JPEG_QUALITY: u8 = 80;

/// Output image format for a captured playfield screenshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CaptureFormat {
    /// Lossy, ~15x smaller than png and fast to encode. The default.
    #[default]
    Jpg,
    /// Lossless, large (~10MB at 4K) and slow to encode.
    Png,
    /// Lossless WebP via the `image` crate; only marginally smaller than png.
    Webp,
    /// vpinball's native capture format, kept as-is (no decode/encode). Lossless
    /// and instant to save, but ~10MB and read by almost nothing.
    Qoi,
}

impl CaptureFormat {
    /// File extension (without leading dot) used for the generated image.
    pub fn extension(&self) -> &'static str {
        match self {
            CaptureFormat::Png => "png",
            CaptureFormat::Jpg => "jpg",
            CaptureFormat::Webp => "webp",
            CaptureFormat::Qoi => "qoi",
        }
    }
}

impl Display for CaptureFormat {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.extension())
    }
}

impl FromStr for CaptureFormat {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "png" => Ok(CaptureFormat::Png),
            "jpg" | "jpeg" => Ok(CaptureFormat::Jpg),
            "webp" => Ok(CaptureFormat::Webp),
            "qoi" => Ok(CaptureFormat::Qoi),
            other => Err(format!(
                "Unknown image format '{other}', expected jpg, png, webp or qoi"
            )),
        }
    }
}

/// Options controlling a screenshot capture run.
#[derive(Debug, Clone)]
pub struct CaptureOptions {
    pub format: CaptureFormat,
    /// Regenerate the image even if it already exists.
    pub force: bool,
    /// Number of frames vpinball captures. The first one is used as the
    /// screenshot. More than one is rarely useful for a still image.
    pub frames: u32,
    /// Capture framerate passed to vpinball (irrelevant for a single frame).
    pub fps: u32,
    /// When set, downscale the image so its width does not exceed this many
    /// pixels (keeping aspect ratio). `None` keeps the native window resolution.
    pub max_width: Option<u32>,
    /// Kill vpinball and fail the capture if it runs longer than this, so a
    /// hanging table does not stall a batch. `None` waits indefinitely.
    pub timeout: Option<Duration>,
}

impl Default for CaptureOptions {
    fn default() -> Self {
        CaptureOptions {
            format: CaptureFormat::default(),
            force: false,
            frames: 1,
            fps: 1,
            max_width: None,
            timeout: Some(Duration::from_secs(60)),
        }
    }
}

/// Result of a single table capture.
#[derive(Debug)]
pub enum CaptureOutcome {
    /// A new image was written to the given path.
    Captured(PathBuf),
    /// vpinball hung and was killed after the timeout, but it had already
    /// written the frame, so the image was salvaged. The table is slow/flaky.
    CapturedAfterHang(PathBuf),
    /// An image already existed and `force` was not set.
    Skipped(PathBuf),
}

/// Subfolder (next to the `.vpx`) the playfield image is written into.
const MEDIA_DIR: &str = "media";

/// Basename used for the playfield image.
const PLAYFIELD_MEDIA_BASENAME: &str = "table";

/// Path where the playfield screenshot for the given table is written:
/// `<table dir>/media/table.<ext>`.
pub fn capture_image_path(vpx_path: &Path, format: CaptureFormat) -> PathBuf {
    let dir = vpx_path.parent().unwrap_or_else(|| Path::new(""));
    dir.join(MEDIA_DIR)
        .join(format!("{PLAYFIELD_MEDIA_BASENAME}.{}", format.extension()))
}

/// Seconds of attract mode simulated before the still frame is taken.
const CAPTURE_STARTUP_WAIT_SECONDS: u32 = 4;

/// Temporary directory guard so the generated spec and intermediate frame are
/// always cleaned up, even when vpinball fails.
struct TempCaptureDir(PathBuf);

impl TempCaptureDir {
    fn new() -> io::Result<Self> {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir =
            std::env::temp_dir().join(format!("vpx-mcp-capture-{}-{nonce}", std::process::id()));
        fs::create_dir_all(&dir)?;
        Ok(Self(dir))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempCaptureDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Write the `-CaptureAttract` still-capture specification vpinball reads.
///
/// The legacy positional form writes QOI frames into a `Capture/` folder next
/// to the table; the spec form renders the playfield into the temp directory
/// inside a hidden window, which is what headless/plain-shell capture needs.
pub fn capture_spec_json(vpx_path: &Path, frame_path: &Path) -> io::Result<String> {
    let table = std::path::absolute(vpx_path).unwrap_or_else(|_| vpx_path.to_path_buf());
    let spec = serde_json::json!({
        "version": 1,
        "table": table.to_string_lossy(),
        "mode": "still",
        "startupWaitSeconds": CAPTURE_STARTUP_WAIT_SECONDS,
        "playfieldViewMode": "desktop",
        "hide": true,
        "progressEvents": true,
        "displays": [
            {
                "id": "playfield",
                "file": frame_path.to_string_lossy(),
            }
        ],
    });
    serde_json::to_string_pretty(&spec).map_err(io::Error::other)
}

/// Capture a single playfield screenshot for `vpx_path` using vpinball's
/// `-CaptureAttract <spec.json>` mode and write it to
/// `<table dir>/media/table.<ext>`.
///
/// The capture specification is generated into a temporary directory (with a
/// hidden window and an explicit output path), so no prompt or terminal is
/// needed and no `Capture/` folder is left beside the table.
pub fn capture_table(
    config: &ResolvedConfig,
    vpx_path: &Path,
    options: &CaptureOptions,
) -> io::Result<CaptureOutcome> {
    let output_path = capture_image_path(vpx_path, options.format);
    if output_path.exists() && !options.force {
        return Ok(CaptureOutcome::Skipped(output_path));
    }

    let temp_dir = TempCaptureDir::new()?;
    let spec_path = temp_dir.path().join("capture-spec.json");
    let frame_path = temp_dir.path().join("playfield.webp");
    let spec = capture_spec_json(vpx_path, &frame_path)?;
    fs::write(&spec_path, spec)?;

    crate::println!("Launching capture for {}", vpx_path.display())?;
    let started = Instant::now();
    let run = run_capture(config, &spec_path, options)?;
    let elapsed = started.elapsed();
    let timed_out = run.status.is_none();

    // A clean non-zero exit (e.g. a crash) means no usable frame; fail loudly,
    // reporting the signal when vpinball was killed rather than exiting normally.
    if let Some(status) = run.status
        && !status.success()
    {
        return Err(io::Error::other(format!(
            "vpinball {} while capturing {}{}",
            describe_exit(status),
            vpx_path.display(),
            log_tail(&run.log)
        )));
    }

    if !frame_path.is_file() {
        if timed_out {
            let secs = options.timeout.map(|t| t.as_secs()).unwrap_or(0);
            return Err(io::Error::other(format!(
                "vpinball did not finish within {secs}s and was terminated before                  capturing a frame for {}{}",
                vpx_path.display(),
                log_tail(&run.log)
            )));
        }
        return Err(io::Error::other(format!(
            "vpinball exited without writing the capture output {} for {}{}",
            frame_path.display(),
            vpx_path.display(),
            log_tail(&run.log)
        )));
    }

    // Ensure the media/ folder exists before writing the image into it.
    if let Some(parent) = output_path.parent() {
        fs::create_dir_all(parent)?;
    }

    crate::println!(
        "Capture finished in {:.1}s, converting image",
        elapsed.as_secs_f32()
    )?;
    convert_frame(&frame_path, &output_path, options.format, options.max_width)?;

    let table_file = vpx_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("table");
    crate::println!(
        "Capture complete for {} at {}",
        table_file,
        output_path.display()
    )?;

    if timed_out {
        Ok(CaptureOutcome::CapturedAfterHang(output_path))
    } else {
        Ok(CaptureOutcome::Captured(output_path))
    }
}

/// Result of a vpinball capture run.
struct CaptureRun {
    /// `Some(status)` if vpinball exited on its own; `None` if it hit the
    /// timeout and we killed it.
    status: Option<ExitStatus>,
    /// vpinball's (verbose) stdout/stderr, surfaced only on failure.
    log: String,
}

/// Spawn vpinball in capture mode and wait for it to exit (or be killed after
/// the timeout). vpinball's verbose stdout/stderr is redirected to a temp file
/// (avoiding pipe-buffer deadlocks if it stalls mid-output) and read back so the
/// caller can surface a tail on failure.
fn run_capture(
    config: &ResolvedConfig,
    spec_path: &Path,
    options: &CaptureOptions,
) -> io::Result<CaptureRun> {
    let log_path = std::env::temp_dir().join(format!("vpxtool-capture-{}.log", std::process::id()));
    let log_file = File::create(&log_path)?;
    let log_file_err = log_file.try_clone()?;

    let mut cmd = Command::new(&config.vpx_executable);
    // Reuse the environment from the first launch template (e.g. SDL_VIDEO_DRIVER
    // on Wayland) so capture behaves like a normal launch. The default template
    // stores empty values for variables it wants unset; remove any inherited
    // value instead of leaving the parent's SDL_* variable in the child.
    if let Some(env) = config.launch_templates.first().and_then(|t| t.env.as_ref()) {
        for (key, value) in env.iter() {
            if value.is_empty() {
                cmd.env_remove(key);
            } else {
                cmd.env(key, value);
            }
        }
    }
    // Only pass -Ini when the file exists; a missing default ini should let
    // vpinball use its own settings rather than failing or warning.
    if config.vpx_config.is_file() {
        cmd.arg("-Ini");
        cmd.arg(&config.vpx_config);
    }
    cmd.arg("-CaptureAttract");
    cmd.arg(spec_path);
    cmd.stdout(Stdio::from(log_file));
    cmd.stderr(Stdio::from(log_file_err));

    let mut child = cmd.spawn()?;
    let status = wait_with_timeout(&mut child, options.timeout)?;

    let log = fs::read_to_string(&log_path).unwrap_or_default();
    let _ = fs::remove_file(&log_path);
    Ok(CaptureRun { status, log })
}

/// Wait for the child to exit, polling so we can kill it once `timeout` elapses.
/// Returns `Ok(None)` if it was killed for exceeding the timeout.
fn wait_with_timeout(
    child: &mut Child,
    timeout: Option<Duration>,
) -> io::Result<Option<ExitStatus>> {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        if let Some(timeout) = timeout
            && start.elapsed() >= timeout
        {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(None);
        }
        thread::sleep(Duration::from_millis(200));
    }
}

/// Keep only the last few lines of vpinball output for an error message,
/// prefixed with a blank line, or an empty string when there is nothing.
fn log_tail(output: &str) -> String {
    let lines: Vec<&str> = output.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.is_empty() {
        return String::new();
    }
    let start = lines.len().saturating_sub(10);
    format!("\n{}", lines[start..].join("\n"))
}

/// Decode the frame written by vpinball and write it to `output_path` in the
/// requested format, optionally downscaling first.
fn convert_frame(
    frame: &Path,
    output_path: &Path,
    format: CaptureFormat,
    max_width: Option<u32>,
) -> io::Result<()> {
    let mut image = ImageReader::open(frame)?
        .with_guessed_format()?
        .decode()
        .map_err(|e| io::Error::other(format!("Unable to decode {}: {e}", frame.display())))?;

    // Downscale (never upscale) so the width fits max_width, keeping aspect ratio.
    if let Some(max_width) = max_width
        && image.width() > max_width
    {
        let height =
            ((image.height() as u64 * max_width as u64) / image.width() as u64).max(1) as u32;
        image = image.resize(max_width, height, FilterType::Lanczos3);
    }

    let write_err = |e| io::Error::other(format!("Unable to write {}: {e}", output_path.display()));
    match format {
        // png and webp keep the alpha channel as captured.
        CaptureFormat::Png => image
            .save_with_format(output_path, ImageFormat::Png)
            .map_err(write_err),
        CaptureFormat::Webp => image
            .save_with_format(output_path, ImageFormat::WebP)
            .map_err(write_err),
        // jpeg has no alpha channel, so drop it first; encode at JPEG_QUALITY.
        CaptureFormat::Jpg => {
            let rgb = image.to_rgb8();
            let mut writer = BufWriter::new(File::create(output_path)?);
            JpegEncoder::new_with_quality(&mut writer, JPEG_QUALITY)
                .encode_image(&rgb)
                .map_err(write_err)
        }
        CaptureFormat::Qoi => image
            .save_with_format(output_path, ImageFormat::Qoi)
            .map_err(write_err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_capture_format_from_str() {
        assert_eq!(CaptureFormat::from_str("png"), Ok(CaptureFormat::Png));
        assert_eq!(CaptureFormat::from_str("PNG"), Ok(CaptureFormat::Png));
        assert_eq!(CaptureFormat::from_str("jpg"), Ok(CaptureFormat::Jpg));
        assert_eq!(CaptureFormat::from_str("jpeg"), Ok(CaptureFormat::Jpg));
        assert_eq!(CaptureFormat::from_str("webp"), Ok(CaptureFormat::Webp));
        assert_eq!(CaptureFormat::from_str("WebP"), Ok(CaptureFormat::Webp));
        assert_eq!(CaptureFormat::from_str("qoi"), Ok(CaptureFormat::Qoi));
        assert!(CaptureFormat::from_str("gif").is_err());
    }

    #[test]
    fn test_capture_image_path() {
        // table.<ext> next to the vpx, named "table" regardless of the vpx
        // filename (vpinfe-compatible via its table-dir fallback).
        let vpx = Path::new("/tables/Foo (Bar 1999)/Foo (Bar 1999).vpx");
        assert_eq!(
            capture_image_path(vpx, CaptureFormat::Png),
            PathBuf::from("/tables/Foo (Bar 1999)/media/table.png")
        );
        assert_eq!(
            capture_image_path(vpx, CaptureFormat::Jpg),
            PathBuf::from("/tables/Foo (Bar 1999)/media/table.jpg")
        );
    }

    #[test]
    fn test_capture_image_path_no_parent() {
        let vpx = Path::new("Foo.vpx");
        assert_eq!(
            capture_image_path(vpx, CaptureFormat::Png),
            PathBuf::from("media/table.png")
        );
    }

    #[test]
    fn test_capture_spec_json_is_headless_still_spec() {
        let spec = capture_spec_json(
            Path::new("/tables/Foo (Bar 1999)/Foo (Bar 1999).vpx"),
            Path::new("/tmp/capture/playfield.webp"),
        )
        .unwrap();
        let value: serde_json::Value = serde_json::from_str(&spec).unwrap();
        assert_eq!(value["version"], 1);
        assert_eq!(value["mode"], "still");
        assert_eq!(value["hide"], true);
        assert_eq!(value["playfieldViewMode"], "desktop");
        assert_eq!(value["progressEvents"], true);
        assert!(
            value["table"]
                .as_str()
                .unwrap()
                .ends_with("Foo (Bar 1999).vpx")
        );
        assert_eq!(value["displays"][0]["id"], "playfield");
        assert_eq!(value["displays"][0]["file"], "/tmp/capture/playfield.webp");
    }
}
