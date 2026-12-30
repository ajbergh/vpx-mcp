use crate::config::ResolvedConfig;
use crate::describe_exit;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat, ImageReader};
use std::collections::BTreeMap;
use std::fmt::{Display, Formatter};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use std::{fs, io, thread};

/// JPEG quality (0-100) used when encoding to jpg.
const JPEG_QUALITY: u8 = 80;

/// Default width of the generated playfield viewport (portrait).
pub const CAPTURE_DEFAULT_WIDTH: u32 = 1080;
/// Default height of the generated playfield viewport (portrait).
pub const CAPTURE_DEFAULT_HEIGHT: u32 = 1920;
/// Default seconds of attract mode simulated before the still frame is taken.
pub const CAPTURE_DEFAULT_STARTUP_WAIT_SECONDS: u32 = 4;
/// Largest accepted startup wait, matching vpinball's `startupWaitSeconds` range.
pub const CAPTURE_MAX_STARTUP_WAIT_SECONDS: u32 = 300;
/// Smallest accepted explicit viewport dimension.
pub const MIN_CAPTURE_DIMENSION: u32 = 64;
/// Largest accepted viewport dimension, matching vpinball's capture-spec limit.
pub const MAX_CAPTURE_DIMENSION: u32 = 8192;
/// Smallest accepted `--max-width` downscale bound.
pub const MIN_CAPTURE_MAX_WIDTH: u32 = 1;
/// Largest accepted `--max-width` downscale bound (matching the player-session capture path).
pub const MAX_CAPTURE_MAX_WIDTH: u32 = 16384;

/// Clear error used whenever `--during-play` is requested from this
/// attract-mode-only capture path.
const DURING_PLAY_UNSUPPORTED: &str =
    "--during-play is not implemented by capture: vpinball -CaptureAttract only renders an attract-mode still frame, so capture refuses to report an attract frame as during-play/scripted input. Use the runtime player-session path instead: vpx-mcp --player-session --request <session.json> --runtime-request <receipt.json> (read it back with --runtime-receipt <receipt.json>).";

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

/// Playfield view mode written to the vpinball capture spec.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CaptureView {
    /// Desktop/playfield view.
    #[default]
    Desktop,
    /// Cabinet view.
    Cabinet,
    /// System (single-screen) view.
    System,
}

impl CaptureView {
    pub fn as_str(&self) -> &'static str {
        match self {
            CaptureView::Desktop => "desktop",
            CaptureView::Cabinet => "cabinet",
            CaptureView::System => "system",
        }
    }
}

impl Display for CaptureView {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

impl FromStr for CaptureView {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_ascii_lowercase().as_str() {
            "desktop" => Ok(CaptureView::Desktop),
            "cabinet" => Ok(CaptureView::Cabinet),
            "system" => Ok(CaptureView::System),
            other => Err(format!(
                "Unknown capture view '{other}', expected desktop, cabinet or system"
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
    /// Playfield view mode written to the generated capture spec.
    pub view: CaptureView,
    /// Requested playfield viewport width (portrait playfield by default).
    pub width: u32,
    /// Requested playfield viewport height (portrait playfield by default).
    pub height: u32,
    /// Crop uniform black borders from the decoded frame before conversion.
    pub crop: bool,
    /// Seconds of attract mode simulated before the still frame is taken.
    pub startup_wait_seconds: u32,
    /// Explicit output path for a single-table capture (`--out`).
    pub out: Option<PathBuf>,
    /// Keep the legacy `<table dir>/media/table.<ext>` output name.
    pub legacy_media_name: bool,
    /// Request a during-play capture. This attract-mode capture path rejects
    /// the option instead of pretending an attract frame was taken during play.
    pub during_play: bool,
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
            view: CaptureView::default(),
            width: CAPTURE_DEFAULT_WIDTH,
            height: CAPTURE_DEFAULT_HEIGHT,
            crop: true,
            startup_wait_seconds: CAPTURE_DEFAULT_STARTUP_WAIT_SECONDS,
            out: None,
            legacy_media_name: false,
            during_play: false,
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

/// Legacy basename used for the playfield image.
const PLAYFIELD_MEDIA_BASENAME: &str = "table";

/// Path where the playfield screenshot for the given table is written by
/// default: `<table dir>/media/<vpx-stem>.<ext>`.
///
/// A table-specific basename prevents two tables in the same folder (for
/// example `WhiteWood 0.1.vpx` and `WhiteWood 0.2.vpx`) from overwriting each
/// other's screenshot. Use [`capture_legacy_image_path`] for the old
/// `<table dir>/media/table.<ext>` compatibility name.
pub fn capture_image_path(vpx_path: &Path, format: CaptureFormat) -> PathBuf {
    let dir = vpx_path.parent().unwrap_or_else(|| Path::new(""));
    let stem = vpx_path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| !stem.is_empty())
        .unwrap_or(PLAYFIELD_MEDIA_BASENAME);
    dir.join(MEDIA_DIR)
        .join(format!("{stem}.{}", format.extension()))
}

/// Legacy vpinfe-compatible path `<table dir>/media/table.<ext>`.
pub fn capture_legacy_image_path(vpx_path: &Path, format: CaptureFormat) -> PathBuf {
    let dir = vpx_path.parent().unwrap_or_else(|| Path::new(""));
    dir.join(MEDIA_DIR)
        .join(format!("{PLAYFIELD_MEDIA_BASENAME}.{}", format.extension()))
}

/// Resolve the output path for a table capture honoring `--out` and
/// `--legacy-media-name`.
pub fn capture_output_path(vpx_path: &Path, options: &CaptureOptions) -> PathBuf {
    if let Some(out) = &options.out {
        return out.clone();
    }
    if options.legacy_media_name {
        capture_legacy_image_path(vpx_path, options.format)
    } else {
        capture_image_path(vpx_path, options.format)
    }
}

/// Validate one explicit viewport dimension.
fn validate_dimension(flag: &str, value: u32) -> io::Result<()> {
    if !(MIN_CAPTURE_DIMENSION..=MAX_CAPTURE_DIMENSION).contains(&value) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "{flag} must be between {MIN_CAPTURE_DIMENSION} and {MAX_CAPTURE_DIMENSION} pixels (got {value})"
            ),
        ));
    }
    Ok(())
}

/// Resolve `--width`/`--height` into a validated portrait playfield viewport.
///
/// With neither option the default 1080x1920 portrait playfield is used. If
/// only one dimension is supplied the other follows the 9:16 portrait aspect
/// ratio. Both dimensions (including the derived one) must be within 64..=8192.
pub fn resolve_capture_dimensions(
    width: Option<u32>,
    height: Option<u32>,
) -> io::Result<(u32, u32)> {
    if let Some(width) = width {
        validate_dimension("--width", width)?;
    }
    if let Some(height) = height {
        validate_dimension("--height", height)?;
    }
    let (width, height) = match (width, height) {
        (Some(width), Some(height)) => (width, height),
        (Some(width), None) => {
            let derived = ((width as u64 * 16 + 4) / 9).max(1) as u32;
            (width, derived)
        }
        (None, Some(height)) => {
            let derived = ((height as u64 * 9 + 8) / 16).max(1) as u32;
            (derived, height)
        }
        (None, None) => (CAPTURE_DEFAULT_WIDTH, CAPTURE_DEFAULT_HEIGHT),
    };
    validate_dimension("--width", width)?;
    validate_dimension("--height", height)?;
    Ok((width, height))
}

/// Validate capture options before writing a spec or launching a player.
pub fn validate_capture_options(options: &CaptureOptions) -> io::Result<()> {
    validate_dimension("--width", options.width)?;
    validate_dimension("--height", options.height)?;
    if options.startup_wait_seconds > CAPTURE_MAX_STARTUP_WAIT_SECONDS {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "--startup-wait/--wait-seconds/--after-seconds must be between 0 and {CAPTURE_MAX_STARTUP_WAIT_SECONDS} seconds (got {})",
                options.startup_wait_seconds
            ),
        ));
    }
    if options.frames == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "capture frames must be at least 1",
        ));
    }
    if options.fps == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "capture fps must be at least 1",
        ));
    }
    if let Some(max_width) = options.max_width
        && !(MIN_CAPTURE_MAX_WIDTH..=MAX_CAPTURE_MAX_WIDTH).contains(&max_width)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "--max-width must be between {MIN_CAPTURE_MAX_WIDTH} and {MAX_CAPTURE_MAX_WIDTH} pixels (got {max_width})"
            ),
        ));
    }
    if options.out.is_some() && options.legacy_media_name {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "--out and --legacy-media-name cannot be combined",
        ));
    }
    if options.during_play {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            DURING_PLAY_UNSUPPORTED,
        ));
    }
    Ok(())
}

/// Make `path` absolute without collapsing `..`: collapsing before resolving
/// symlinks would change `link/../x` into `x` even when the OS resolves
/// `link` to a subdirectory first.
fn raw_absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Fold path spelling on platforms whose default filesystems are
/// case-insensitive. Windows and macOS are treated as case-insensitive;
/// Linux and other Unix filesystems are left as-is.
fn fold_path_key(path: &Path) -> PathBuf {
    #[cfg(any(windows, target_os = "macos"))]
    {
        PathBuf::from(path.to_string_lossy().to_ascii_lowercase())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        path.to_path_buf()
    }
}

/// Resolve a raw absolute path the way the OS does: canonicalize the deepest
/// existing prefix directly (without collapsing `..` first, so symlinked
/// parents and `link/../name` resolve correctly) and append only the missing
/// tail components.
fn canonicalize_raw_path(path: &Path) -> PathBuf {
    enum TailPart {
        Normal(std::ffi::OsString),
        Parent,
    }

    let raw = raw_absolute(path);
    let mut prefix = raw.clone();
    let mut tail: Vec<TailPart> = Vec::new();
    loop {
        if let Ok(canonical) = fs::canonicalize(&prefix) {
            let mut result = canonical;
            for part in tail.iter().rev() {
                match part {
                    TailPart::Normal(name) => result.push(name),
                    TailPart::Parent => {
                        let _ = result.pop();
                    }
                }
            }
            return result;
        }
        use std::path::Component;
        match prefix.components().next_back() {
            Some(Component::Normal(name)) => {
                tail.push(TailPart::Normal(name.to_os_string()));
                let _ = prefix.pop();
            }
            Some(Component::ParentDir) => {
                tail.push(TailPart::Parent);
                let _ = prefix.pop();
            }
            Some(Component::CurDir) => {
                let _ = prefix.pop();
            }
            _ => break,
        }
    }
    raw
}

/// Normalize a resolved output path for duplicate/equality detection. Relative
/// paths are made absolute, the deepest existing prefix is canonicalized
/// (resolving symlink/junction aliases and `..` in OS order), and comparison is
/// case-folded on case-insensitive platforms.
fn normalized_output_key(path: &Path) -> PathBuf {
    fold_path_key(&canonicalize_raw_path(path))
}

/// True when two paths spell the same location lexically or resolve to the
/// same existing/canonical location (including alias parents).
fn paths_refer_to_same_location(a: &Path, b: &Path) -> bool {
    if fold_path_key(&raw_absolute(a)) == fold_path_key(&raw_absolute(b)) {
        return true;
    }
    normalized_output_key(a) == normalized_output_key(b)
}

/// Walk the output's raw parent chain from the root, resolving existing
/// components through the OS. Every existing ancestor must be a directory
/// (following symlinks/junctions); dangling symlinks and file ancestors are
/// rejected before the player is launched. Missing trailing directories are
/// allowed because capture creates them after the player writes a frame.
fn validate_output_parent_chain(output_path: &Path) -> io::Result<()> {
    let raw = raw_absolute(output_path);
    let Some(parent) = raw.parent() else {
        return Ok(());
    };
    let mut prefix = PathBuf::new();
    let mut missing_depth = 0usize;
    for component in parent.components() {
        use std::path::Component;
        match component {
            Component::Prefix(prefix_component) => {
                prefix.push(prefix_component.as_os_str());
                continue;
            }
            Component::RootDir => {
                prefix.push(component.as_os_str());
                continue;
            }
            Component::CurDir => continue,
            Component::ParentDir => {
                prefix.push("..");
                if missing_depth > 0 {
                    missing_depth -= 1;
                    if missing_depth > 0 {
                        continue;
                    }
                }
            }
            Component::Normal(name) => {
                prefix.push(name);
                if missing_depth > 0 {
                    missing_depth += 1;
                    continue;
                }
            }
        }
        match fs::symlink_metadata(&prefix) {
            Ok(metadata) => {
                let file_type = metadata.file_type();
                if file_type.is_symlink() {
                    match fs::metadata(&prefix) {
                        Err(error) if error.kind() == io::ErrorKind::NotFound => {
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidInput,
                                format!(
                                    "capture output parent {} is a dangling symbolic link; refusing to write through it",
                                    prefix.display()
                                ),
                            ));
                        }
                        Err(error) => {
                            return Err(io::Error::new(
                                error.kind(),
                                format!(
                                    "cannot inspect capture output parent {}: {error}",
                                    prefix.display()
                                ),
                            ));
                        }
                        Ok(target) if !target.is_dir() => {
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidInput,
                                format!(
                                    "capture output parent {} is not a directory (symbolic link to a non-directory)",
                                    prefix.display()
                                ),
                            ));
                        }
                        Ok(_) => {}
                    }
                } else if !file_type.is_dir() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!(
                            "capture output parent {} is not a directory (ancestor is not a directory)",
                            prefix.display()
                        ),
                    ));
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                missing_depth = 1;
            }
            Err(error) => {
                return Err(io::Error::new(
                    error.kind(),
                    format!(
                        "cannot inspect capture output parent {}: {error}",
                        prefix.display()
                    ),
                ));
            }
        }
    }
    Ok(())
}

/// Validate an explicit/default output target before spawning the player.
///
/// Refuses an output that resolves to the input table (lexically or through
/// canonical aliases), an existing directory or non-regular file, any
/// symbolic link (including dangling links, which `Path::exists()` reports as
/// absent), and parent chains whose existing ancestor is a file or dangling
/// symlink.
pub fn validate_capture_output_path(vpx_path: &Path, output_path: &Path) -> io::Result<()> {
    if paths_refer_to_same_location(vpx_path, output_path) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "capture output {} resolves to the input table {}; refusing to overwrite the source table",
                output_path.display(),
                vpx_path.display()
            ),
        ));
    }
    validate_output_parent_chain(output_path)?;
    match fs::symlink_metadata(output_path) {
        Ok(metadata) => {
            let file_type = metadata.file_type();
            if file_type.is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!(
                        "capture output {} is a directory; expected a file path",
                        output_path.display()
                    ),
                ));
            }
            if file_type.is_symlink() {
                return match fs::metadata(output_path) {
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {
                        Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            format!(
                                "capture output {} is a dangling symbolic link; refusing to write through it",
                                output_path.display()
                            ),
                        ))
                    }
                    Err(error) => Err(io::Error::new(
                        error.kind(),
                        format!(
                            "cannot inspect capture output {}: {error}",
                            output_path.display()
                        ),
                    )),
                    Ok(target) if target.is_dir() => Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!(
                            "capture output {} is a symbolic link to a directory; expected a file path",
                            output_path.display()
                        ),
                    )),
                    Ok(target) if !target.is_file() => Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!(
                            "capture output {} is a symbolic link to a non-regular file",
                            output_path.display()
                        ),
                    )),
                    Ok(_) => Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!(
                            "capture output {} is a symbolic link; refusing to overwrite it",
                            output_path.display()
                        ),
                    )),
                };
            }
            if !file_type.is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!(
                        "capture output {} is not a regular file",
                        output_path.display()
                    ),
                ));
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(io::Error::new(
                error.kind(),
                format!(
                    "cannot inspect capture output {}: {error}",
                    output_path.display()
                ),
            ));
        }
    }
    Ok(())
}

/// Find tables whose resolved output paths collide, after lexical
/// normalization. Returns each colliding output path and the tables that map
/// to it, in deterministic order.
pub fn duplicate_capture_outputs<'a>(
    tables: impl IntoIterator<Item = &'a Path>,
    options: &CaptureOptions,
) -> Vec<(PathBuf, Vec<PathBuf>)> {
    let mut groups: BTreeMap<PathBuf, (PathBuf, Vec<PathBuf>)> = BTreeMap::new();
    for table in tables {
        let output = capture_output_path(table, options);
        let key = normalized_output_key(&output);
        groups
            .entry(key)
            .or_insert_with(|| (output.clone(), Vec::new()))
            .1
            .push(table.to_path_buf());
    }
    groups
        .into_values()
        .filter(|(_, tables)| tables.len() > 1)
        .collect()
}

/// Temporary directory guard so the generated spec and intermediate frame are
/// always cleaned up, even when vpinball fails.
struct TempCaptureDir(PathBuf);

static TEMP_CAPTURE_COUNTER: AtomicU64 = AtomicU64::new(0);

impl TempCaptureDir {
    fn new() -> io::Result<Self> {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let counter = TEMP_CAPTURE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "vpx-mcp-capture-{}-{nonce}-{counter}",
            std::process::id()
        ));
        fs::create_dir_all(&dir)?;
        Ok(Self(dir))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempCaptureDir {
    fn drop(&mut self) {
        for attempt in 0..5 {
            match fs::remove_dir_all(&self.0) {
                Ok(()) => break,
                Err(error) if error.kind() == io::ErrorKind::NotFound => break,
                Err(_) if attempt < 4 => thread::sleep(Duration::from_millis(50)),
                Err(_) => break,
            }
        }
    }
}

/// Write the `-CaptureAttract` still-capture specification vpinball reads using
/// default capture options.
///
/// The legacy positional form writes QOI frames into a `Capture/` folder next
/// to the table; the spec form renders the playfield into the temp directory
/// inside a hidden window, which is what headless/plain-shell capture needs.
pub fn capture_spec_json(vpx_path: &Path, frame_path: &Path) -> io::Result<String> {
    capture_spec_json_with_options(vpx_path, frame_path, &CaptureOptions::default())
}

/// Write the `-CaptureAttract` still-capture specification vpinball reads.
///
/// The generated spec includes the requested playfield viewport dimensions,
/// view mode, startup wait and border crop flag. `--during-play` is rejected
/// by validation because this path only runs vpinball's attract-mode capture.
pub fn capture_spec_json_with_options(
    vpx_path: &Path,
    frame_path: &Path,
    options: &CaptureOptions,
) -> io::Result<String> {
    validate_capture_options(options)?;
    let table = std::path::absolute(vpx_path).unwrap_or_else(|_| vpx_path.to_path_buf());
    let spec = serde_json::json!({
        "version": 1,
        "table": table.to_string_lossy(),
        "mode": "still",
        "startupWaitSeconds": options.startup_wait_seconds,
        "playfieldViewMode": options.view.as_str(),
        "width": options.width,
        "height": options.height,
        "crop": options.crop,
        "hide": true,
        "progressEvents": true,
        "displays": [
            {
                "id": "playfield",
                "file": frame_path.to_string_lossy(),
                "width": options.width,
                "height": options.height,
            }
        ],
    });
    serde_json::to_string_pretty(&spec).map_err(io::Error::other)
}

fn during_play_json(options: &CaptureOptions) -> serde_json::Value {
    if options.during_play {
        serde_json::json!({
            "requested": true,
            "supported": false,
            "planned": false,
            "executed": false,
            "mode": "unsupported",
            "requestedMode": "self-driver",
            "error": DURING_PLAY_UNSUPPORTED,
        })
    } else {
        serde_json::json!({
            "requested": false,
            "planned": false,
            "executed": false,
        })
    }
}

fn timing_json(options: &CaptureOptions, elapsed: Option<Duration>) -> serde_json::Value {
    let timeout_seconds = options.timeout.map(|timeout| timeout.as_secs_f64());
    serde_json::json!({
        "mode": if options.during_play { "during-play-unsupported" } else { "attract" },
        "startupWaitSeconds": options.startup_wait_seconds,
        "waitSeconds": options.startup_wait_seconds,
        "afterSeconds": options.startup_wait_seconds,
        "duringPlay": options.during_play,
        "planned": false,
        "selfDriver": serde_json::Value::Null,
        "timeoutSeconds": timeout_seconds,
        "timeoutDisabled": options.timeout.is_none(),
        "elapsedSeconds": elapsed.map(|elapsed| elapsed.as_secs_f64()),
    })
}

fn emit_progress(
    event: &str,
    fields: serde_json::Map<String, serde_json::Value>,
) -> io::Result<()> {
    let mut object = serde_json::Map::new();
    object.insert(
        "tool".to_string(),
        serde_json::Value::String("vpx-mcp-capture".to_string()),
    );
    object.insert(
        "event".to_string(),
        serde_json::Value::String(event.to_string()),
    );
    for (key, value) in fields {
        object.insert(key, value);
    }
    let line =
        serde_json::to_string(&serde_json::Value::Object(object)).map_err(io::Error::other)?;
    crate::println!("VPXCAPTURE {line}")
}

fn progress_fields(
    pairs: Vec<(&str, serde_json::Value)>,
) -> serde_json::Map<String, serde_json::Value> {
    let mut fields = serde_json::Map::new();
    for (key, value) in pairs {
        fields.insert(key.to_string(), value);
    }
    fields
}

fn geometry_json(options: &CaptureOptions, converted: Option<&FrameGeometry>) -> serde_json::Value {
    let (width, height, source_width, source_height, crop_rect, cropped) = match converted {
        Some(geometry) => (
            geometry.width,
            geometry.height,
            geometry.source_width,
            geometry.source_height,
            serde_json::json!({
                "x": geometry.crop_rect.0,
                "y": geometry.crop_rect.1,
                "width": geometry.crop_rect.2,
                "height": geometry.crop_rect.3,
            }),
            geometry.cropped,
        ),
        None => (
            options.width,
            options.height,
            options.width,
            options.height,
            serde_json::json!({
                "x": 0,
                "y": 0,
                "width": options.width,
                "height": options.height,
            }),
            false,
        ),
    };
    serde_json::json!({
        "view": options.view.as_str(),
        "requestedView": options.view.as_str(),
        "width": width,
        "height": height,
        "requestedWidth": options.width,
        "requestedHeight": options.height,
        "sourceWidth": source_width,
        "sourceHeight": source_height,
        "maxWidth": options.max_width,
        "crop": options.crop,
        "cropped": cropped,
        "cropRect": crop_rect,
    })
}

fn emit_capture_error(
    options: &CaptureOptions,
    vpx_path: &Path,
    output_string: &str,
    spec_string: &str,
    message: &str,
    elapsed: Duration,
) -> io::Result<()> {
    emit_progress(
        "capture_error",
        progress_fields(vec![
            ("table", serde_json::json!(vpx_path.to_string_lossy())),
            ("output", serde_json::json!(output_string)),
            ("spec", serde_json::json!(spec_string)),
            ("error", serde_json::json!(message)),
            ("elapsedSeconds", serde_json::json!(elapsed.as_secs_f64())),
            ("timing", timing_json(options, Some(elapsed))),
            ("geometry", geometry_json(options, None)),
            ("duringPlay", during_play_json(options)),
        ]),
    )
}

/// Emit a terminal `capture_error` progress event for failures detected before
/// `capture_table` launches the player (CLI validation, batch duplicate output
/// refusal, missing executable or config).
pub fn emit_preflight_error(
    options: &CaptureOptions,
    table: Option<&Path>,
    output: Option<&Path>,
    message: &str,
) -> io::Result<()> {
    emit_progress(
        "capture_error",
        progress_fields(vec![
            (
                "table",
                table
                    .map(|path| serde_json::json!(path.to_string_lossy()))
                    .unwrap_or(serde_json::Value::Null),
            ),
            (
                "output",
                output
                    .map(|path| serde_json::json!(path.to_string_lossy()))
                    .unwrap_or(serde_json::Value::Null),
            ),
            ("spec", serde_json::Value::Null),
            ("error", serde_json::json!(message)),
            ("elapsedSeconds", serde_json::json!(0.0)),
            ("timing", timing_json(options, Some(Duration::ZERO))),
            ("geometry", geometry_json(options, None)),
            ("duringPlay", during_play_json(options)),
        ]),
    )
}

/// Capture a single playfield screenshot for `vpx_path` using vpinball's
/// `-CaptureAttract <spec.json>` mode and write it to the resolved output path
/// (`<table dir>/media/<vpx-stem>.<ext>` by default, `--out` for an explicit
/// path, or `<table dir>/media/table.<ext>` with `--legacy-media-name`).
///
/// The capture specification is generated into a temporary directory (with a
/// hidden window and an explicit output path), so no prompt or terminal is
/// needed and no `Capture/` folder is left beside the table. Structured
/// `VPXCAPTURE {json}` progress events report the spec path, timing and
/// geometry.
pub fn capture_table(
    config: &ResolvedConfig,
    vpx_path: &Path,
    options: &CaptureOptions,
) -> io::Result<CaptureOutcome> {
    let output_path = capture_output_path(vpx_path, options);
    if let Err(error) = validate_capture_options(options) {
        let _ = emit_preflight_error(
            options,
            Some(vpx_path),
            Some(&output_path),
            &error.to_string(),
        );
        return Err(error);
    }
    if let Err(error) = validate_capture_output_path(vpx_path, &output_path) {
        let _ = emit_preflight_error(
            options,
            Some(vpx_path),
            Some(&output_path),
            &error.to_string(),
        );
        return Err(error);
    }
    if output_path.exists() && !options.force {
        emit_progress(
            "capture_skipped",
            progress_fields(vec![
                ("table", serde_json::json!(vpx_path.to_string_lossy())),
                ("output", serde_json::json!(output_path.to_string_lossy())),
                (
                    "reason",
                    serde_json::json!("output exists; pass --force to regenerate"),
                ),
                ("geometry", geometry_json(options, None)),
                ("timing", timing_json(options, None)),
                ("duringPlay", during_play_json(options)),
            ]),
        )?;
        return Ok(CaptureOutcome::Skipped(output_path));
    }

    let temp_dir = TempCaptureDir::new()?;
    let spec_path = temp_dir.path().join("capture-spec.json");
    let frame_path = temp_dir.path().join("playfield.webp");
    let spec = capture_spec_json_with_options(vpx_path, &frame_path, options)?;
    fs::write(&spec_path, spec)?;

    let spec_string = spec_path.to_string_lossy().to_string();
    let output_string = output_path.to_string_lossy().to_string();
    emit_progress(
        "capture_start",
        progress_fields(vec![
            ("table", serde_json::json!(vpx_path.to_string_lossy())),
            ("output", serde_json::json!(output_string)),
            ("format", serde_json::json!(options.format.to_string())),
            ("spec", serde_json::json!(spec_string)),
            ("specPath", serde_json::json!(spec_path.to_string_lossy())),
            ("specFormat", serde_json::json!("vpinball-capture-spec-v1")),
            ("geometry", geometry_json(options, None)),
            ("timing", timing_json(options, None)),
            ("duringPlay", during_play_json(options)),
        ]),
    )?;
    crate::println!(
        "Using capture spec {} (vpinball capture spec version 1, mode=still, temporary; removed after capture)",
        spec_path.display()
    )?;

    crate::println!("Launching capture for {}", vpx_path.display())?;
    let started = Instant::now();
    let run = match run_capture(config, &spec_path, options) {
        Ok(run) => run,
        Err(error) => {
            let elapsed = started.elapsed();
            let message = format!("failed to launch or observe vpinball capture: {error}");
            emit_capture_error(
                options,
                vpx_path,
                &output_string,
                &spec_string,
                &message,
                elapsed,
            )?;
            return Err(io::Error::new(error.kind(), message));
        }
    };
    let elapsed = started.elapsed();
    let timed_out = run.status.is_none();

    // A clean non-zero exit (e.g. a crash) means no usable frame; fail loudly,
    // reporting the signal when vpinball was killed rather than exiting normally.
    if let Some(status) = run.status
        && !status.success()
    {
        let message = format!(
            "vpinball {} while capturing {}{}",
            describe_exit(status),
            vpx_path.display(),
            log_tail(&run.log)
        );
        emit_capture_error(
            options,
            vpx_path,
            &output_string,
            &spec_string,
            &message,
            elapsed,
        )?;
        return Err(io::Error::other(message));
    }

    if timed_out && !frame_path.is_file() {
        let secs = options.timeout.map(|t| t.as_secs()).unwrap_or(0);
        emit_progress(
            "capture_timeout",
            progress_fields(vec![
                ("table", serde_json::json!(vpx_path.to_string_lossy())),
                ("output", serde_json::json!(output_string)),
                ("spec", serde_json::json!(spec_string)),
                ("timeoutSeconds", serde_json::json!(secs)),
                ("elapsedSeconds", serde_json::json!(elapsed.as_secs_f64())),
                ("timing", timing_json(options, Some(elapsed))),
                ("duringPlay", during_play_json(options)),
            ]),
        )?;
        return Err(io::Error::other(format!(
            "vpinball did not finish within {secs}s and was terminated before capturing a frame for {}{}",
            vpx_path.display(),
            log_tail(&run.log)
        )));
    }

    if !frame_path.is_file() {
        let message = format!(
            "vpinball exited without writing the capture output {} for {}{}",
            frame_path.display(),
            vpx_path.display(),
            log_tail(&run.log)
        );
        emit_capture_error(
            options,
            vpx_path,
            &output_string,
            &spec_string,
            &message,
            elapsed,
        )?;
        return Err(io::Error::other(message));
    }

    // Ensure the media/ folder (or the explicit --out parent) exists before
    // writing the image into it.
    if let Some(parent) = output_path.parent()
        && !parent.as_os_str().is_empty()
        && let Err(error) = fs::create_dir_all(parent)
    {
        let message = format!(
            "cannot create capture output directory {}: {error}",
            parent.display()
        );
        emit_capture_error(
            options,
            vpx_path,
            &output_string,
            &spec_string,
            &message,
            elapsed,
        )?;
        return Err(io::Error::new(error.kind(), message));
    }

    crate::println!(
        "Capture finished in {:.1}s, converting image",
        elapsed.as_secs_f32()
    )?;
    let geometry = match convert_frame(
        &frame_path,
        &output_path,
        options.format,
        options.max_width,
        options.crop,
    ) {
        Ok(geometry) => geometry,
        Err(error) => {
            let message = format!(
                "cannot convert captured frame {} to {}: {error}",
                frame_path.display(),
                output_path.display()
            );
            emit_capture_error(
                options,
                vpx_path,
                &output_string,
                &spec_string,
                &message,
                elapsed,
            )?;
            return Err(io::Error::new(error.kind(), message));
        }
    };

    let table_file = vpx_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("table");
    crate::println!(
        "Capture complete for {} at {} ({}x{}, view={}, crop={}, startup-wait={}s, spec={})",
        table_file,
        output_path.display(),
        geometry.width,
        geometry.height,
        options.view.as_str(),
        options.crop,
        options.startup_wait_seconds,
        spec_path.display()
    )?;

    emit_progress(
        "capture_geometry",
        progress_fields(vec![
            ("table", serde_json::json!(vpx_path.to_string_lossy())),
            ("output", serde_json::json!(output_string)),
            ("spec", serde_json::json!(spec_string)),
            ("width", serde_json::json!(geometry.width)),
            ("height", serde_json::json!(geometry.height)),
            ("geometry", geometry_json(options, Some(&geometry))),
            ("timing", timing_json(options, Some(elapsed))),
            ("duringPlay", during_play_json(options)),
        ]),
    )?;
    emit_progress(
        "capture_complete",
        progress_fields(vec![
            (
                "status",
                serde_json::json!(if timed_out {
                    "captured-after-hang"
                } else {
                    "captured"
                }),
            ),
            ("table", serde_json::json!(vpx_path.to_string_lossy())),
            ("output", serde_json::json!(output_string)),
            ("format", serde_json::json!(options.format.to_string())),
            ("width", serde_json::json!(geometry.width)),
            ("height", serde_json::json!(geometry.height)),
            ("spec", serde_json::json!(spec_string)),
            ("specPath", serde_json::json!(spec_path.to_string_lossy())),
            ("specFormat", serde_json::json!("vpinball-capture-spec-v1")),
            ("geometry", geometry_json(options, Some(&geometry))),
            ("timing", timing_json(options, Some(elapsed))),
            ("duringPlay", during_play_json(options)),
            ("elapsedSeconds", serde_json::json!(elapsed.as_secs_f64())),
        ]),
    )?;

    if timed_out {
        Ok(CaptureOutcome::CapturedAfterHang(output_path))
    } else {
        Ok(CaptureOutcome::Captured(output_path))
    }
}

/// Re-emit one `VPXCAPTURE {json}` progress line produced by vpinball in our
/// structured progress stream.
fn forward_player_progress_line(line: &str) -> io::Result<()> {
    let trimmed = line.trim();
    if let Some(rest) = trimmed.strip_prefix("VPXCAPTURE ") {
        let data: serde_json::Value =
            serde_json::from_str(rest).unwrap_or_else(|_| serde_json::json!(rest));
        emit_progress(
            "player_progress",
            progress_fields(vec![
                ("progress", data),
                ("raw", serde_json::json!(trimmed)),
            ]),
        )?;
    }
    Ok(())
}

/// Result of a vpinball capture run.
struct CaptureRun {
    /// `Some(status)` if vpinball exited on its own; `None` if it hit the
    /// timeout and we killed it.
    status: Option<ExitStatus>,
    /// vpinball's (verbose) stdout/stderr, surfaced only on failure.
    log: String,
}

/// Terminate the player and every process it spawned. On Windows the player may
/// be a `.cmd` wrapper that launches PowerShell/Visual Pinball as a grandchild,
/// so killing only the direct child leaks the tree; `taskkill /T /F` kills the
/// whole tree. On Unix the child is placed in its own process group at spawn
/// time and the group is killed so grandchildren do not survive a timeout.
fn terminate_process_tree(child: &mut Child) {
    let pid = child.id();
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/T", "/F", "/PID", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let _ = child.kill();
    }
    #[cfg(unix)]
    {
        unsafe extern "C" {
            fn killpg(pgrp: i32, sig: i32) -> i32;
        }
        // SIGKILL == 9 on every supported Unix target.
        if let Ok(pgid) = i32::try_from(pid) {
            let _ = unsafe { killpg(pgid, 9) };
        }
        let _ = child.kill();
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = child.kill();
    }
    let _ = child.wait();
}

/// Spawn vpinball in capture mode and wait for it to exit (or be killed after
/// the timeout). stdout/stderr are read incrementally by reader threads so
/// `VPXCAPTURE` progress lines are forwarded live, while the complete output is
/// retained for failure diagnostics.
fn run_capture(
    config: &ResolvedConfig,
    spec_path: &Path,
    options: &CaptureOptions,
) -> io::Result<CaptureRun> {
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
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }

    let mut child = cmd.spawn()?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    fn spawn_reader<R: std::io::Read + Send + 'static>(
        stream: R,
        tx: std::sync::mpsc::Sender<String>,
    ) {
        let _ = thread::spawn(move || {
            use std::io::BufRead;
            let reader = std::io::BufReader::new(stream);
            for line in reader.lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
    }
    if let Some(stdout) = stdout {
        spawn_reader(stdout, tx.clone());
    }
    if let Some(stderr) = stderr {
        spawn_reader(stderr, tx.clone());
    }
    drop(tx);

    let start = Instant::now();
    let mut log = String::new();
    let status = loop {
        while let Ok(line) = rx.try_recv() {
            if let Err(error) = forward_player_progress_line(&line) {
                terminate_process_tree(&mut child);
                return Err(error);
            }
            log.push_str(&line);
            log.push('\n');
        }
        match child.try_wait() {
            Ok(Some(exit)) => break Some(exit),
            Ok(None) => {}
            Err(error) => {
                terminate_process_tree(&mut child);
                return Err(error);
            }
        }
        if let Some(timeout) = options.timeout
            && start.elapsed() >= timeout
        {
            terminate_process_tree(&mut child);
            break None;
        }
        thread::sleep(Duration::from_millis(50));
    };
    // Reader threads are detached: on a normal exit, drain their lines for a
    // short grace period (a grandchild may keep pipes open, so never join
    // without a deadline); on timeout the player was killed and only lines
    // already received are retained.
    if status.is_some() {
        let grace_end = Instant::now() + Duration::from_millis(250);
        let mut disconnected = false;
        loop {
            loop {
                match rx.try_recv() {
                    Ok(line) => {
                        forward_player_progress_line(&line)?;
                        log.push_str(&line);
                        log.push('\n');
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
            if disconnected || Instant::now() >= grace_end {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
    } else {
        while let Ok(line) = rx.try_recv() {
            forward_player_progress_line(&line)?;
            log.push_str(&line);
            log.push('\n');
        }
    }
    Ok(CaptureRun { status, log })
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

/// Geometry of a decoded/converted capture frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FrameGeometry {
    source_width: u32,
    source_height: u32,
    crop_rect: (u32, u32, u32, u32),
    cropped: bool,
    width: u32,
    height: u32,
}

/// Detect a uniform black (or transparent) border around the image content.
/// Returns `(x, y, width, height)`; if the whole image is black (or no border
/// exists) the original full rectangle is returned.
pub fn detect_black_border_crop(image: &DynamicImage) -> (u32, u32, u32, u32) {
    let rgba = image.to_rgba8();
    let (width, height) = rgba.dimensions();
    if width == 0 || height == 0 {
        return (0, 0, width, height);
    }
    let is_border = |pixel: &image::Rgba<u8>| {
        let [r, g, b, a] = pixel.0;
        a == 0 || (r <= 8 && g <= 8 && b <= 8)
    };
    let row_is_border = |y: u32| (0..width).all(|x| is_border(rgba.get_pixel(x, y)));

    let mut top = 0;
    while top < height && row_is_border(top) {
        top += 1;
    }
    if top >= height {
        return (0, 0, width, height);
    }
    let mut bottom = height;
    while bottom > top && row_is_border(bottom - 1) {
        bottom -= 1;
    }
    let col_is_border = |x: u32| (top..bottom).all(|y| is_border(rgba.get_pixel(x, y)));
    let mut left = 0;
    while left < width && col_is_border(left) {
        left += 1;
    }
    if left >= width {
        return (0, 0, width, height);
    }
    let mut right = width;
    while right > left && col_is_border(right - 1) {
        right -= 1;
    }
    if right <= left || bottom <= top {
        return (0, 0, width, height);
    }
    (left, top, right - left, bottom - top)
}

/// Build a unique temporary sibling path in the destination directory so
/// conversion writes and renames within the same filesystem.
fn temp_conversion_path(output_path: &Path) -> PathBuf {
    let parent = output_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let name = output_path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "capture".to_string());
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let counter = TEMP_CAPTURE_COUNTER.fetch_add(1, Ordering::Relaxed);
    parent.join(format!(
        ".{name}.tmp-{}-{nonce}-{counter}",
        std::process::id()
    ))
}

/// Encode `image` into `path` in the requested format (no atomicity here).
fn write_image_file(
    image: &DynamicImage,
    path: &Path,
    format: CaptureFormat,
    display_target: &Path,
) -> io::Result<()> {
    fn write_err(target: &Path, error: impl Display) -> io::Error {
        io::Error::other(format!("Unable to write {}: {error}", target.display()))
    }
    match format {
        // png and webp keep the alpha channel as captured.
        CaptureFormat::Png => image
            .save_with_format(path, ImageFormat::Png)
            .map_err(|error| write_err(display_target, error)),
        CaptureFormat::Webp => image
            .save_with_format(path, ImageFormat::WebP)
            .map_err(|error| write_err(display_target, error)),
        // jpeg has no alpha channel, so drop it first; encode at JPEG_QUALITY.
        CaptureFormat::Jpg => {
            let rgb = image.to_rgb8();
            let mut writer = BufWriter::new(File::create(path)?);
            JpegEncoder::new_with_quality(&mut writer, JPEG_QUALITY)
                .encode_image(&rgb)
                .map_err(|error| write_err(display_target, error))?;
            writer
                .flush()
                .map_err(|error| write_err(display_target, error))
        }
        CaptureFormat::Qoi => image
            .save_with_format(path, ImageFormat::Qoi)
            .map_err(|error| write_err(display_target, error)),
    }
}

/// Decode the frame written by vpinball and atomically write it to
/// `output_path` in the requested format, optionally cropping uniform black
/// borders and downscaling first. Encoding goes to a temp sibling in the
/// destination directory and is renamed only after a successful flush/sync,
/// so a conversion failure leaves an existing output intact and no partial
/// file behind.
fn convert_frame(
    frame: &Path,
    output_path: &Path,
    format: CaptureFormat,
    max_width: Option<u32>,
    crop: bool,
) -> io::Result<FrameGeometry> {
    convert_frame_with_finalizer(
        frame,
        output_path,
        format,
        max_width,
        crop,
        |temp_path, final_path| crate::atomicwrite::finalize_temp(temp_path, final_path),
    )
}

/// Like [`convert_frame`], with an injectable finalization step used by tests
/// to force failures after the temp file has already been encoded.
fn convert_frame_with_finalizer<F>(
    frame: &Path,
    output_path: &Path,
    format: CaptureFormat,
    max_width: Option<u32>,
    crop: bool,
    finalize: F,
) -> io::Result<FrameGeometry>
where
    F: FnOnce(&Path, &Path) -> io::Result<()>,
{
    if let Some(max_width) = max_width
        && !(MIN_CAPTURE_MAX_WIDTH..=MAX_CAPTURE_MAX_WIDTH).contains(&max_width)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "--max-width must be between {MIN_CAPTURE_MAX_WIDTH} and {MAX_CAPTURE_MAX_WIDTH} pixels (got {max_width})"
            ),
        ));
    }
    let mut image = ImageReader::open(frame)?
        .with_guessed_format()?
        .decode()
        .map_err(|e| io::Error::other(format!("Unable to decode {}: {e}", frame.display())))?;

    let source_width = image.width();
    let source_height = image.height();
    let mut crop_rect = (0, 0, source_width, source_height);
    let mut cropped = false;
    if crop {
        let detected = detect_black_border_crop(&image);
        if detected != crop_rect {
            image = image.crop_imm(detected.0, detected.1, detected.2, detected.3);
            crop_rect = detected;
            cropped = true;
        }
    }

    // Downscale (never upscale) so the width fits max_width, keeping aspect ratio.
    if let Some(max_width) = max_width
        && image.width() > max_width
    {
        let height =
            ((image.height() as u64 * max_width as u64) / image.width() as u64).max(1) as u32;
        image = image.resize(max_width, height, FilterType::Lanczos3);
    }
    let width = image.width();
    let height = image.height();

    let temp_path = temp_conversion_path(output_path);
    let result = (|| -> io::Result<()> {
        write_image_file(&image, &temp_path, format, output_path)?;
        finalize(&temp_path, output_path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    result?;

    Ok(FrameGeometry {
        source_width,
        source_height,
        crop_rect,
        cropped,
        width,
        height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::GenericImage;

    #[cfg(unix)]
    fn make_dir_link(link: &Path, target: &Path) -> bool {
        std::os::unix::fs::symlink(target, link).is_ok()
    }

    #[cfg(windows)]
    fn make_dir_link(link: &Path, target: &Path) -> bool {
        Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(link)
            .arg(target)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }

    #[cfg(not(any(unix, windows)))]
    fn make_dir_link(_link: &Path, _target: &Path) -> bool {
        false
    }

    #[cfg(unix)]
    fn make_dangling_dir_link(link: &Path, missing_target: &Path) -> bool {
        std::os::unix::fs::symlink(missing_target, link).is_ok()
    }

    #[cfg(windows)]
    fn make_dangling_dir_link(link: &Path, missing_target: &Path) -> bool {
        if fs::create_dir_all(missing_target).is_err() || !make_dir_link(link, missing_target) {
            return false;
        }
        fs::remove_dir(missing_target).is_ok()
    }

    #[cfg(not(any(unix, windows)))]
    fn make_dangling_dir_link(_link: &Path, _missing_target: &Path) -> bool {
        false
    }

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
    fn test_capture_view_from_str() {
        assert_eq!(CaptureView::from_str("desktop"), Ok(CaptureView::Desktop));
        assert_eq!(CaptureView::from_str("CABINET"), Ok(CaptureView::Cabinet));
        assert_eq!(CaptureView::from_str("system"), Ok(CaptureView::System));
        assert!(CaptureView::from_str("fullSingleScreen").is_err());
    }

    #[test]
    fn test_capture_image_path_is_table_specific() {
        // Default path uses the table's stem so same-folder tables do not
        // overwrite each other.
        let vpx = Path::new("/tables/Foo (Bar 1999)/Foo (Bar 1999).vpx");
        assert_eq!(
            capture_image_path(vpx, CaptureFormat::Png),
            PathBuf::from("/tables/Foo (Bar 1999)/media/Foo (Bar 1999).png")
        );
        assert_eq!(
            capture_image_path(vpx, CaptureFormat::Jpg),
            PathBuf::from("/tables/Foo (Bar 1999)/media/Foo (Bar 1999).jpg")
        );
        assert_eq!(
            capture_legacy_image_path(vpx, CaptureFormat::Png),
            PathBuf::from("/tables/Foo (Bar 1999)/media/table.png")
        );
    }

    #[test]
    fn test_capture_image_path_no_parent() {
        let vpx = Path::new("Foo.vpx");
        assert_eq!(
            capture_image_path(vpx, CaptureFormat::Png),
            PathBuf::from("media/Foo.png")
        );
        assert_eq!(
            capture_legacy_image_path(vpx, CaptureFormat::Png),
            PathBuf::from("media/table.png")
        );
    }

    #[test]
    fn test_capture_output_path_explicit_and_legacy() {
        let vpx = Path::new("/tables/Foo.vpx");
        let mut options = CaptureOptions {
            format: CaptureFormat::Png,
            ..CaptureOptions::default()
        };
        assert_eq!(
            capture_output_path(vpx, &options),
            PathBuf::from("/tables/media/Foo.png")
        );
        options.out = Some(PathBuf::from("/tmp/custom.png"));
        assert_eq!(
            capture_output_path(vpx, &options),
            PathBuf::from("/tmp/custom.png")
        );
        options.out = None;
        options.legacy_media_name = true;
        assert_eq!(
            capture_output_path(vpx, &options),
            PathBuf::from("/tables/media/table.png")
        );
    }

    #[test]
    fn test_duplicate_capture_outputs() {
        let options = CaptureOptions {
            format: CaptureFormat::Png,
            ..CaptureOptions::default()
        };
        // Table-specific default paths in the same folder do not collide.
        let tables = [Path::new("/tables/A.vpx"), Path::new("/tables/B.vpx")];
        assert!(duplicate_capture_outputs(tables, &options).is_empty());

        // Same stem with different extensions collides by default.
        let same_stem = [Path::new("/tables/A.vpx"), Path::new("/tables/A.vpz")];
        let duplicates = duplicate_capture_outputs(same_stem, &options);
        assert_eq!(duplicates.len(), 1);
        assert_eq!(duplicates[0].0, PathBuf::from("/tables/media/A.png"));
        assert_eq!(duplicates[0].1.len(), 2);

        // Legacy media/table.ext collides for same-folder tables.
        let legacy = CaptureOptions {
            legacy_media_name: true,
            ..options.clone()
        };
        let duplicates = duplicate_capture_outputs(tables, &legacy);
        assert_eq!(duplicates.len(), 1);
        assert_eq!(duplicates[0].0, PathBuf::from("/tables/media/table.png"));
    }

    #[test]
    fn test_resolve_capture_dimensions() {
        assert_eq!(
            resolve_capture_dimensions(None, None).unwrap(),
            (CAPTURE_DEFAULT_WIDTH, CAPTURE_DEFAULT_HEIGHT)
        );
        let (width, height) = resolve_capture_dimensions(Some(720), None).unwrap();
        assert_eq!(width, 720);
        assert_eq!(height, 1280);
        let (width, height) = resolve_capture_dimensions(None, Some(1280)).unwrap();
        assert_eq!(width, 720);
        assert_eq!(height, 1280);
        assert!(resolve_capture_dimensions(Some(0), None).is_err());
        assert!(resolve_capture_dimensions(None, Some(0)).is_err());
        assert!(resolve_capture_dimensions(Some(MAX_CAPTURE_DIMENSION + 1), None).is_err());
    }

    #[test]
    fn test_capture_options_validation() {
        let mut options = CaptureOptions::default();
        assert!(validate_capture_options(&options).is_ok());

        options.width = 0;
        assert!(validate_capture_options(&options).is_err());
        options.width = CAPTURE_DEFAULT_WIDTH;
        options.height = MAX_CAPTURE_DIMENSION + 1;
        assert!(validate_capture_options(&options).is_err());
        options.height = CAPTURE_DEFAULT_HEIGHT;
        options.startup_wait_seconds = CAPTURE_MAX_STARTUP_WAIT_SECONDS + 1;
        assert!(validate_capture_options(&options).is_err());
        options.startup_wait_seconds = CAPTURE_MAX_STARTUP_WAIT_SECONDS;
        assert!(validate_capture_options(&options).is_ok());

        options.max_width = Some(0);
        assert!(validate_capture_options(&options).is_err());
        options.max_width = Some(MAX_CAPTURE_MAX_WIDTH + 1);
        assert!(validate_capture_options(&options).is_err());
        options.max_width = Some(MIN_CAPTURE_MAX_WIDTH);
        assert!(validate_capture_options(&options).is_ok());
        options.max_width = Some(MAX_CAPTURE_MAX_WIDTH);
        assert!(validate_capture_options(&options).is_ok());
        options.max_width = None;

        options.during_play = true;
        let err = validate_capture_options(&options).unwrap_err();
        assert!(err.to_string().contains("--during-play"), "{err}");
        options.during_play = false;

        options.out = Some(PathBuf::from("out.png"));
        options.legacy_media_name = true;
        assert!(validate_capture_options(&options).is_err());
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
        assert_eq!(
            value["startupWaitSeconds"],
            CAPTURE_DEFAULT_STARTUP_WAIT_SECONDS
        );
        assert_eq!(value["width"], CAPTURE_DEFAULT_WIDTH);
        assert_eq!(value["height"], CAPTURE_DEFAULT_HEIGHT);
        assert_eq!(value["crop"], true);
        assert!(value.get("duringPlay").is_none());
        assert!(
            value["table"]
                .as_str()
                .unwrap()
                .ends_with("Foo (Bar 1999).vpx")
        );
        assert_eq!(value["displays"][0]["id"], "playfield");
        assert_eq!(value["displays"][0]["file"], "/tmp/capture/playfield.webp");
        assert_eq!(value["displays"][0]["width"], CAPTURE_DEFAULT_WIDTH);
        assert_eq!(value["displays"][0]["height"], CAPTURE_DEFAULT_HEIGHT);
    }

    #[test]
    fn test_capture_spec_json_forwards_options() {
        let options = CaptureOptions {
            view: CaptureView::Cabinet,
            width: 720,
            height: 1280,
            crop: false,
            startup_wait_seconds: 12,
            ..CaptureOptions::default()
        };
        let spec = capture_spec_json_with_options(
            Path::new("/tables/Foo.vpx"),
            Path::new("/tmp/capture/playfield.webp"),
            &options,
        )
        .unwrap();
        let value: serde_json::Value = serde_json::from_str(&spec).unwrap();
        assert_eq!(value["playfieldViewMode"], "cabinet");
        assert_eq!(value["startupWaitSeconds"], 12);
        assert_eq!(value["width"], 720);
        assert_eq!(value["height"], 1280);
        assert_eq!(value["crop"], false);
        assert_eq!(value["displays"][0]["width"], 720);
        assert_eq!(value["displays"][0]["height"], 1280);
        assert!(value.get("duringPlay").is_none());
    }

    #[test]
    fn test_capture_spec_rejects_during_play_placeholder() {
        let options = CaptureOptions {
            during_play: true,
            ..CaptureOptions::default()
        };
        let err = capture_spec_json_with_options(
            Path::new("/tables/Foo.vpx"),
            Path::new("/tmp/capture/playfield.webp"),
            &options,
        )
        .unwrap_err();
        assert!(err.to_string().contains("--during-play"), "{err}");
        let metadata = during_play_json(&options);
        assert_eq!(metadata["requested"], true);
        assert_eq!(metadata["supported"], false);
        assert_eq!(metadata["executed"], false);
        assert_eq!(metadata["planned"], false);
    }

    #[test]
    fn test_capture_output_path_rejects_source_and_invalid_targets() {
        let dir = testdir::testdir!();
        let table = dir.join("Source.vpx");
        fs::write(&table, b"table bytes").unwrap();

        // Same file lexically and via a relative `.` component.
        for candidate in [
            table.clone(),
            dir.join(".").join("Source.vpx"),
            dir.join("sub").join("..").join("Source.vpx"),
        ] {
            assert!(
                validate_capture_output_path(&table, &candidate).is_err(),
                "{candidate:?}"
            );
        }
        assert_eq!(fs::read(&table).unwrap(), b"table bytes");

        // Existing directory output is rejected even without --force.
        let output_dir = dir.join("outdir");
        fs::create_dir(&output_dir).unwrap();
        let err = validate_capture_output_path(&table, &output_dir).unwrap_err();
        assert!(err.to_string().contains("directory"), "{err}");

        // A normal new file target is accepted.
        assert!(validate_capture_output_path(&table, &dir.join("shot.png")).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn test_capture_output_path_rejects_symlink_aliases_and_dangling_links() {
        use std::os::unix::fs::symlink;
        let dir = testdir::testdir!();
        let table = dir.join("Source.vpx");
        fs::write(&table, b"table bytes").unwrap();

        let alias = dir.join("alias.vpx");
        symlink(&table, &alias).unwrap();
        assert!(validate_capture_output_path(&table, &alias).is_err());

        let parent_alias = dir.join("parent-alias");
        symlink(&dir, &parent_alias).unwrap();
        assert!(validate_capture_output_path(&table, &parent_alias.join("Source.vpx")).is_err());

        let dangling = dir.join("dangling.png");
        symlink(dir.join("missing-target.png"), &dangling).unwrap();
        let err = validate_capture_output_path(&table, &dangling).unwrap_err();
        assert!(err.to_string().contains("dangling"), "{err}");
        assert_eq!(fs::read(&table).unwrap(), b"table bytes");
    }

    #[test]
    fn test_duplicate_capture_outputs_canonicalizes_parent_aliases() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let dir = testdir::testdir!();
            let real_dir = dir.join("tables");
            fs::create_dir(&real_dir).unwrap();
            let alias_dir = dir.join("tables-alias");
            symlink(&real_dir, &alias_dir).unwrap();
            let table_a = real_dir.join("A.vpx");
            let table_b = alias_dir.join("A.vpz");
            let options = CaptureOptions {
                format: CaptureFormat::Png,
                ..CaptureOptions::default()
            };
            let duplicates = duplicate_capture_outputs(
                [table_a.as_path(), table_b.as_path()],
                &options,
            );
            assert_eq!(duplicates.len(), 1, "{duplicates:?}");
        }
        #[cfg(not(unix))]
        {
            let _ = testdir::testdir!();
        }
    }

    #[test]
    fn test_convert_frame_downscales_without_upscaling_and_is_atomic() {
        let dir = testdir::testdir!();
        let frame = dir.join("frame.png");
        let mut image = DynamicImage::new_rgba8(200, 100);
        for y in 0..100 {
            for x in 0..200 {
                image.put_pixel(x, y, image::Rgba([120, 40, 200, 255]));
            }
        }
        image.save_with_format(&frame, ImageFormat::Png).unwrap();

        let output = dir.join("out.png");
        let geometry = convert_frame(&frame, &output, CaptureFormat::Png, Some(50), false).unwrap();
        assert_eq!((geometry.width, geometry.height), (50, 25));
        assert_eq!(image::image_dimensions(&output).unwrap(), (50, 25));

        // max_width larger than the frame must not upscale.
        let geometry = convert_frame(&frame, &output, CaptureFormat::Png, Some(500), false).unwrap();
        assert_eq!((geometry.width, geometry.height), (200, 100));

        // Invalid max_width is rejected before touching the output.
        let err = convert_frame(&frame, &output, CaptureFormat::Png, Some(0), false).unwrap_err();
        assert!(err.to_string().contains("--max-width"), "{err}");
        assert_eq!(image::image_dimensions(&output).unwrap(), (200, 100));

        // A failing conversion preserves the previous output and leaves no temp file.
        let old_bytes = fs::read(&output).unwrap();
        let bad_frame = dir.join("bad.png");
        fs::write(&bad_frame, b"not a png").unwrap();
        assert!(convert_frame(&bad_frame, &output, CaptureFormat::Png, None, false).is_err());
        assert_eq!(fs::read(&output).unwrap(), old_bytes);
        let leftovers: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp-"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[test]
    fn test_capture_output_path_rejects_symlink_parent_dotdot_and_parent_chain() {
        let dir = testdir::testdir!();
        let real_sub = dir.join("real").join("sub");
        fs::create_dir_all(&real_sub).unwrap();
        let link = dir.join("link");
        if !make_dir_link(&link, &real_sub) {
            return;
        }
        #[cfg(unix)]
        let table = dir.join("real").join("Source.vpx");
        #[cfg(not(unix))]
        let table = dir.join("Source.vpx");
        fs::write(&table, b"table bytes").unwrap();

        // `link/../Source.vpx` resolves through the link to the same file as
        // `table` (Unix) or via DOS `..` normalization to it (Windows).
        let alias = link.join("..").join("Source.vpx");
        let err = validate_capture_output_path(&table, &alias).unwrap_err();
        assert!(
            err.to_string().to_lowercase().contains("source table"),
            "{err}"
        );
        assert_eq!(fs::read(&table).unwrap(), b"table bytes");

        // Duplicate detection resolves the same alias parent and `..`.
        let options = CaptureOptions {
            format: CaptureFormat::Png,
            ..CaptureOptions::default()
        };
        #[cfg(unix)]
        let table_a = dir.join("real").join("Dup.vpx");
        #[cfg(not(unix))]
        let table_a = dir.join("Dup.vpx");
        let table_b = link.join("..").join("Dup.vpz");
        let duplicates = duplicate_capture_outputs(
            [table_a.as_path(), table_b.as_path()],
            &options,
        );
        assert_eq!(duplicates.len(), 1, "{duplicates:?}");

        // Existing file ancestor is rejected before launch.
        let existing_file = dir.join("existing-file");
        fs::write(&existing_file, b"not a dir").unwrap();
        let err = validate_capture_output_path(
            &table,
            &existing_file.join("newdir").join("out.png"),
        )
        .unwrap_err();
        assert!(err.to_string().to_lowercase().contains("not a directory"), "{err}");

        // Dangling directory link ancestor is rejected too.
        let dangling = dir.join("dangling-parent");
        assert!(make_dangling_dir_link(&dangling, &dir.join("missing-parent")));
        let err = validate_capture_output_path(&table, &dangling.join("out.png")).unwrap_err();
        assert!(
            err.to_string().to_lowercase().contains("dangling")
                || err.to_string().to_lowercase().contains("not a directory"),
            "{err}"
        );
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn test_duplicate_capture_outputs_case_folds_on_case_insensitive_platforms() {
        let dir = testdir::testdir!();
        let options = CaptureOptions {
            format: CaptureFormat::Png,
            ..CaptureOptions::default()
        };
        let table_a = dir.join("Tables").join("A.vpx");
        let table_b = dir.join("tables").join("A.vpz");
        let duplicates = duplicate_capture_outputs(
            [table_a.as_path(), table_b.as_path()],
            &options,
        );
        assert_eq!(duplicates.len(), 1, "{duplicates:?}");
    }

    #[test]
    fn test_convert_frame_cleans_temp_after_post_write_failure() {
        let dir = testdir::testdir!();
        let frame = dir.join("frame.png");
        let mut image = DynamicImage::new_rgba8(24, 12);
        for y in 0..12 {
            for x in 0..24 {
                image.put_pixel(x, y, image::Rgba([30, 90, 170, 255]));
            }
        }
        image.save_with_format(&frame, ImageFormat::Png).unwrap();

        let output = dir.join("out.png");
        let old_image = DynamicImage::new_rgba8(4, 4);
        old_image
            .save_with_format(&output, ImageFormat::Png)
            .unwrap();
        let old_bytes = fs::read(&output).unwrap();

        let err = convert_frame_with_finalizer(
            &frame,
            &output,
            CaptureFormat::Png,
            None,
            false,
            |temp, _final_path| {
                assert!(temp.is_file(), "temp file should exist before finalize");
                assert!(
                    temp.file_name()
                        .unwrap()
                        .to_string_lossy()
                        .contains(".tmp-")
                );
                Err(io::Error::other("injected post-write failure"))
            },
        )
        .unwrap_err();
        assert!(err.to_string().contains("injected post-write failure"), "{err}");
        assert_eq!(fs::read(&output).unwrap(), old_bytes);
        let leftovers: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp-"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[test]
    fn test_detect_black_border_crop() {
        let mut image = DynamicImage::new_rgba8(100, 200);
        // Fill with black, then a 40x120 white playfield at (30, 40).
        for y in 40..160 {
            for x in 30..70 {
                image.put_pixel(x, y, image::Rgba([255, 255, 255, 255]));
            }
        }
        assert_eq!(detect_black_border_crop(&image), (30, 40, 40, 120));

        // A fully black image is left untouched rather than cropped to zero.
        let black = DynamicImage::new_rgba8(10, 20);
        assert_eq!(detect_black_border_crop(&black), (0, 0, 10, 20));
    }
}
