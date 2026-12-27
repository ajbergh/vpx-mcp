//! Player log reader (R2 of the conversion workflow).
//!
//! CLI only and never an MCP tool: the server never launches the player, and
//! this command only reads the file the player writes. It returns the lines
//! added since a byte offset with offset bookkeeping, extracts key lines whose
//! patterns are a data table (`KEY_PATTERNS`) and lets `--filter` select lines
//! the table does not know. `--follow` polls until a timeout or until the
//! player process named by `--pid` has exited.
use anyhow::{Context, Result, bail};
use serde::Serialize;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Version of the report document.
pub const SCHEMA_VERSION: u32 = 1;
/// Default and maximum lines returned by one call.
pub const DEFAULT_LINES: usize = 500;
pub const MAX_LINES: usize = 5000;
/// Largest slice read in one call.
const MAX_READ_BYTES: u64 = 8 * 1024 * 1024;
/// Largest accepted `--filter` pattern.
const MAX_FILTER_LEN: usize = 256;
/// Longest line text kept; longer lines are cut and marked with `…`.
const MAX_LINE_BYTES: usize = 2048;
/// Defaults for `--follow`.
pub const DEFAULT_TIMEOUT_MS: u64 = 30_000;
pub const DEFAULT_SETTLE_MS: u64 = 250;
const MAX_TIMEOUT_MS: u64 = 600_000;

/// One key-line pattern: a stable kind and the lower-case needles it matches.
#[derive(Debug, Clone, Copy)]
pub struct KeyPattern {
    /// Stable kind reported for a matching line, for example `script-error`.
    pub kind: &'static str,
    /// Lower-case needles; a line matches the pattern when it contains one.
    pub needles: &'static [&'static str],
    /// What the pattern is for.
    pub note: &'static str,
}

/// Key lines worth extracting from a player log. A new emulator message is one
/// row here; a line that matches none of them is still returned by `--filter`.
pub const KEY_PATTERNS: &[KeyPattern] = &[
    KeyPattern {
        kind: "script-error",
        needles: &[
            "vbscript runtime error",
            "vbscript compilation error",
            "microsoft vbscript",
            "script error",
            "game script",
        ],
        note: "script or runtime error, usually carrying a line number",
    },
    KeyPattern {
        kind: "controller-start",
        needles: &["vpinmame", "vpmu", "controller", "starting", "loadvpm"],
        note: "controller object start",
    },
    KeyPattern {
        kind: "rom",
        needles: &[
            "rom name",
            "romname",
            "gamenam",
            "romset",
            "rom loaded",
            ".rom",
        ],
        note: "ROM the emulator opened",
    },
    KeyPattern {
        kind: "nvram",
        needles: &["nvram"],
        note: "NVRAM restore or commit",
    },
    KeyPattern {
        kind: "node-frame",
        needles: &["0x40", "0x41", "node frame"],
        note: "VPMU node frame traffic (0x40/0x41 frames)",
    },
    KeyPattern {
        kind: "late-flip",
        needles: &["late flip"],
        note: "late flip report",
    },
];

/// One line of the log window.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct LogLine {
    /// Byte offset of the first character of the line.
    pub offset: u64,
    pub text: String,
    /// Key-line kinds the line matched.
    pub keys: Vec<&'static str>,
}

/// One extracted key line.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct KeyLine {
    pub kind: &'static str,
    pub offset: u64,
    /// Line number parsed from the message, when it carries one.
    pub line_number: Option<u32>,
    pub text: String,
}

/// Result of one `--player-log` call.
#[derive(Debug, Serialize)]
pub struct Report {
    pub schema_version: u32,
    pub file: String,
    pub exists: bool,
    pub size: u64,
    pub from_offset: u64,
    /// Offset to pass as `--from` next time.
    pub next_offset: u64,
    /// True when the file was shorter than `from_offset` and was read again
    /// from 0.
    pub rotated: bool,
    /// True when `--follow` was requested.
    pub followed: bool,
    /// True when `--follow` ended on its timeout rather than on process exit.
    pub timed_out: bool,
    pub settle_ms: u64,
    pub filter: Option<String>,
    /// Lines selected by `--filter`, before the line cap.
    pub total_lines: usize,
    pub returned_lines: usize,
    pub truncated: bool,
    pub lines: Vec<LogLine>,
    pub key_lines: Vec<KeyLine>,
}

/// Options for one call.
#[derive(Debug, Clone)]
pub struct Options {
    /// Log file; the default is `%APPDATA%\VPinballX\10.9\vpinball.log`.
    pub file: Option<PathBuf>,
    pub from: u64,
    pub filter: Option<String>,
    pub lines: usize,
    pub follow: bool,
    pub settle_ms: u64,
    pub timeout_ms: u64,
    /// Player process whose exit ends `--follow`; absent means timeout only.
    pub pid: Option<u32>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            file: None,
            from: 0,
            filter: None,
            lines: DEFAULT_LINES,
            follow: false,
            settle_ms: DEFAULT_SETTLE_MS,
            timeout_ms: DEFAULT_TIMEOUT_MS,
            pid: None,
        }
    }
}

/// Key-line kinds a line matches, in table order.
pub fn keys_for(text: &str) -> Vec<&'static str> {
    let lower = text.to_ascii_lowercase();
    KEY_PATTERNS
        .iter()
        .filter(|pattern| pattern.needles.iter().any(|needle| lower.contains(needle)))
        .map(|pattern| pattern.kind)
        .collect()
}

/// First `line <n>` / `line: <n>` number in a message.
pub fn line_number(text: &str) -> Option<u32> {
    let lower = text.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut index = 0usize;
    while let Some(found) = lower[index..].find("line") {
        let mut cursor = index + found + 4;
        while cursor < bytes.len() && matches!(bytes[cursor], b' ' | b':' | b'=' | b'#') {
            cursor += 1;
        }
        let start = cursor;
        while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
            cursor += 1;
        }
        if cursor > start
            && let Ok(value) = lower[start..cursor].parse::<u32>()
        {
            return Some(value);
        }
        index += found + 4;
    }
    None
}

fn cut(text: String) -> String {
    if text.len() <= MAX_LINE_BYTES {
        return text;
    }
    let mut end = MAX_LINE_BYTES;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

/// Complete lines added at or after `from`, and the offset of the first byte
/// that does not belong to a complete line yet.
fn read_new(path: &Path, from: u64, max_bytes: u64) -> Result<(Vec<(u64, String)>, u64)> {
    let mut file =
        std::fs::File::open(path).with_context(|| format!("Cannot open {}", path.display()))?;
    let size = file.metadata()?.len();
    if from >= size {
        return Ok((Vec::new(), from));
    }
    file.seek(SeekFrom::Start(from))?;
    let wanted = (size - from).min(max_bytes) as usize;
    let mut buffer = vec![0u8; wanted];
    let mut read = 0usize;
    while read < wanted {
        let count = file.read(&mut buffer[read..])?;
        if count == 0 {
            break;
        }
        read += count;
    }
    buffer.truncate(read);
    let mut lines = Vec::new();
    let mut start = 0usize;
    for (index, byte) in buffer.iter().enumerate() {
        if *byte == b'\n' {
            let mut end = index;
            if end > start && buffer[end - 1] == b'\r' {
                end -= 1;
            }
            let text = String::from_utf8_lossy(&buffer[start..end]).into_owned();
            lines.push((from + start as u64, cut(text)));
            start = index + 1;
        }
    }
    Ok((lines, from + start as u64))
}

fn compile_filter(options: &Options) -> Result<Option<regex::Regex>> {
    if options.lines == 0 || options.lines > MAX_LINES {
        bail!("--lines must be between 1 and {MAX_LINES}");
    }
    if options.timeout_ms > MAX_TIMEOUT_MS {
        bail!("--timeout-ms must not exceed {MAX_TIMEOUT_MS}");
    }
    if options.settle_ms > 10_000 {
        bail!("--settle-ms must not exceed 10000");
    }
    match &options.filter {
        None => Ok(None),
        Some(pattern) => {
            if pattern.is_empty() || pattern.chars().count() > MAX_FILTER_LEN {
                bail!("--filter must contain 1–{MAX_FILTER_LEN} characters");
            }
            let regex =
                regex::Regex::new(pattern).context("--filter is not a regular expression")?;
            Ok(Some(regex))
        }
    }
}

/// Reads the log. The default file is `%APPDATA%\VPinballX\10.9\vpinball.log`.
pub fn read(options: &Options) -> Result<Report> {
    let regex = compile_filter(options)?;
    let path = match &options.file {
        Some(path) => path.clone(),
        None => crate::conversion_environment::default_log_path().context(
            "APPDATA is not set; pass --file with the path of the player's vpinball.log",
        )?,
    };
    let deadline = Instant::now() + Duration::from_millis(options.timeout_ms);
    let mut offset = options.from;
    let mut rotated = false;
    let mut timed_out = false;
    let mut collected: Vec<(u64, String)> = Vec::new();
    loop {
        let size = std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
        if offset > size {
            offset = 0;
            rotated = true;
        }
        if size > offset {
            let (lines, next) = read_new(&path, offset, MAX_READ_BYTES)?;
            collected.extend(lines);
            offset = next;
        }
        if !options.follow {
            break;
        }
        if options
            .pid
            .is_some_and(|pid| !crate::win32::process_alive(pid))
        {
            break;
        }
        if Instant::now() >= deadline {
            timed_out = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(options.settle_ms.clamp(1, 1000)));
    }
    let exists = path.is_file();
    let size = std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
    let mut key_lines: Vec<KeyLine> = Vec::new();
    let mut selected: Vec<LogLine> = Vec::new();
    for (offset, text) in &collected {
        let keys = keys_for(text);
        if !keys.is_empty() {
            let line_number = if keys.contains(&"script-error") {
                line_number(text)
            } else {
                None
            };
            key_lines.push(KeyLine {
                kind: keys[0],
                offset: *offset,
                line_number,
                text: text.clone(),
            });
        }
        let keep = match &regex {
            Some(regex) => regex.is_match(text),
            None => true,
        };
        if keep {
            selected.push(LogLine {
                offset: *offset,
                text: text.clone(),
                keys,
            });
        }
    }
    let total_lines = selected.len();
    let truncated = total_lines > options.lines;
    if truncated {
        selected.drain(..total_lines - options.lines);
    }
    if key_lines.len() > MAX_LINES {
        let excess = key_lines.len() - MAX_LINES;
        key_lines.drain(..excess);
    }
    Ok(Report {
        schema_version: SCHEMA_VERSION,
        file: path.display().to_string(),
        exists,
        size,
        from_offset: options.from,
        next_offset: offset,
        rotated,
        followed: options.follow,
        timed_out,
        settle_ms: options.settle_ms,
        filter: options.filter.clone(),
        total_lines,
        returned_lines: selected.len(),
        truncated,
        lines: selected,
        key_lines,
    })
}

/// Entry point for `--player-log [--file <path>] [--from <offset>] [--filter <regex>] …`.
pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    if args.len() == 1 && args[0] == "--patterns" {
        let table: Vec<serde_json::Value> = KEY_PATTERNS
            .iter()
            .map(|pattern| {
                serde_json::json!({
                    "kind": pattern.kind,
                    "needles": pattern.needles,
                    "note": pattern.note,
                })
            })
            .collect();
        match serde_json::to_string_pretty(&serde_json::json!({
            "schema_version": SCHEMA_VERSION,
            "key_patterns": table,
        })) {
            Ok(text) => {
                println!("{text}");
                return 0;
            }
            Err(error) => {
                eprintln!("VPX_PLAYER_LOG_OUTPUT_ERROR: {error}");
                return 4;
            }
        }
    }
    let (options, json) = match parse(args) {
        Ok(parsed) => parsed,
        Err(error) => {
            eprintln!("VPX_PLAYER_LOG_INVALID_INPUT: {error:#}");
            return 2;
        }
    };
    let report = match read(&options) {
        Ok(report) => report,
        Err(error) => {
            let message = format!("{error:#}");
            // Argument-shaped failures are invalid input, a read failure is not.
            if message.contains("APPDATA is not set")
                || message.contains("--filter")
                || message.contains("--lines")
                || message.contains("--timeout-ms")
                || message.contains("--settle-ms")
            {
                eprintln!("VPX_PLAYER_LOG_INVALID_INPUT: {message}");
                return 2;
            }
            eprintln!("VPX_PLAYER_LOG_EXECUTION_ERROR: {message}");
            return 4;
        }
    };
    match serde_json::to_string_pretty(&report) {
        Ok(text) => {
            if let Some(path) = &json {
                if path.exists() {
                    eprintln!(
                        "VPX_PLAYER_LOG_OUTPUT_ERROR: {} already exists",
                        path.display()
                    );
                    return 4;
                }
                if let Err(error) = std::fs::write(path, format!("{text}\n")) {
                    eprintln!("VPX_PLAYER_LOG_OUTPUT_ERROR: {error}");
                    return 4;
                }
            }
            println!("{text}");
            0
        }
        Err(error) => {
            eprintln!("VPX_PLAYER_LOG_OUTPUT_ERROR: {error}");
            4
        }
    }
}

fn parse(args: Vec<std::ffi::OsString>) -> Result<(Options, Option<PathBuf>)> {
    let mut options = Options::default();
    let mut json = None;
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
            "--file" => options.file = Some(PathBuf::from(next("--file")?)),
            "--from" => {
                options.from = next("--from")?
                    .parse()
                    .context("--from must be a byte offset")?
            }
            "--filter" => options.filter = Some(next("--filter")?),
            "--lines" => {
                options.lines = next("--lines")?
                    .parse()
                    .context("--lines must be a number")?
            }
            "--json" => json = Some(PathBuf::from(next("--json")?)),
            "--follow" => options.follow = true,
            "--settle-ms" => {
                options.settle_ms = next("--settle-ms")?
                    .parse()
                    .context("--settle-ms must be a number")?
            }
            "--timeout-ms" => {
                options.timeout_ms = next("--timeout-ms")?
                    .parse()
                    .context("--timeout-ms must be a number")?
            }
            "--pid" => {
                options.pid = Some(next("--pid")?.parse().context("--pid must be a number")?)
            }
            other => bail!("unknown option {other}"),
        }
    }
    Ok((options, json))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_patterns_are_a_data_table_and_line_numbers_are_parsed() {
        assert!(
            KEY_PATTERNS
                .iter()
                .any(|pattern| pattern.kind == "script-error")
        );
        assert!(keys_for("VPMU: controller started").contains(&"controller-start"));
        assert!(keys_for("NVRAM restore 0x40").contains(&"nvram"));
        assert!(keys_for("0x41 node frame").contains(&"node-frame"));
        assert!(keys_for("Late flip detected").contains(&"late-flip"));
        assert!(keys_for("unrelated line").is_empty());
        assert_eq!(
            line_number("Microsoft VBScript runtime error '800a01a8' Line: 1934"),
            Some(1934)
        );
        assert_eq!(line_number("no digits here"), None);
    }

    #[test]
    fn a_read_returns_only_complete_lines_and_the_next_offset() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("vpinball.log");
        std::fs::write(&path, "first\r\nsecond\r\npart")?;
        let report = read(&Options {
            file: Some(path.clone()),
            ..Default::default()
        })?;
        assert_eq!(report.total_lines, 2);
        assert_eq!(report.lines[0].text, "first");
        assert_eq!(report.lines[0].offset, 0);
        assert_eq!(report.lines[1].offset, 7);
        assert_eq!(report.next_offset, 15);
        // Continuing from next_offset sees the partial line once it is complete.
        std::fs::write(&path, "first\r\nsecond\r\npart\nthird\n")?;
        let report = read(&Options {
            file: Some(path),
            from: 15,
            ..Default::default()
        })?;
        assert_eq!(
            report
                .lines
                .iter()
                .map(|line| line.text.as_str())
                .collect::<Vec<_>>(),
            ["part", "third"]
        );
        Ok(())
    }

    #[test]
    fn the_filter_selects_lines_the_table_does_not_know() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("vpinball.log");
        std::fs::write(
            &path,
            "VPMU controller start\r\nunknown 0x41 node frame\r\nplain noise\r\n",
        )?;
        let report = read(&Options {
            file: Some(path),
            filter: Some("noise".into()),
            ..Default::default()
        })?;
        assert_eq!(report.total_lines, 1);
        assert_eq!(report.lines[0].text, "plain noise");
        // Key lines are extracted from the whole window, not only the selection.
        assert!(
            report
                .key_lines
                .iter()
                .any(|line| line.kind == "node-frame")
        );
        Ok(())
    }

    #[test]
    fn a_rotation_restarts_from_zero_and_a_missing_file_is_not_an_error() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("vpinball.log");
        let report = read(&Options {
            file: Some(path.clone()),
            ..Default::default()
        })?;
        assert!(!report.exists && report.lines.is_empty());
        std::fs::write(&path, "short\n")?;
        let report = read(&Options {
            file: Some(path),
            from: 4096,
            ..Default::default()
        })?;
        assert!(report.rotated);
        assert_eq!(report.next_offset, 6);
        Ok(())
    }

    #[test]
    fn the_filter_length_is_bounded() {
        let options = Options {
            filter: Some("x".repeat(MAX_FILTER_LEN + 1)),
            ..Default::default()
        };
        assert!(compile_filter(&options).is_err());
        let options = Options {
            filter: Some("(".into()),
            ..Default::default()
        };
        assert!(compile_filter(&options).is_err());
    }
}
