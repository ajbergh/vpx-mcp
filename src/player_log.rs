//! Player log reader (R2 of the conversion workflow).
//!
//! CLI only and never an MCP tool: the server never launches the player, and
//! this command only reads the file the player writes. It returns the lines
//! added since a byte offset with offset bookkeeping, or since the last line
//! containing a `--since-last` session marker, extracts key lines whose
//! patterns are a data table (`KEY_PATTERNS`) and lets `--filter` select lines
//! the table does not know. `--follow` polls until a timeout or until the
//! player process named by `--pid` has exited. The same lexical parsers also
//! produce bounded `RuntimeErrorSummary` items (script/compile errors with
//! line/column and missing timer/object messages such as `This table has no
//! timer named ...`) and `StateObservation` items from explicit
//! `VPX_MCP_STATE <json-or-key=value>` self-driver marker lines; neither
//! interprets table state beyond the observed log text.
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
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
/// Largest accepted `--since-last` session marker.
const MAX_MARKER_LEN: usize = 256;
/// Longest line text kept; longer lines are cut and marked with `…`.
pub const MAX_LINE_BYTES: usize = 2048;
/// Bounds on runtime observation summaries parsed from a log window.
pub const MAX_RUNTIME_ERRORS: usize = 64;
pub const MAX_STATE_OBSERVATIONS: usize = 64;
pub const STATE_MARKER: &str = "VPX_MCP_STATE";
pub const MAX_STATE_FIELDS: usize = 16;
pub const MAX_STATE_KEY_CHARS: usize = 64;
pub const MAX_STATE_STRING_CHARS: usize = 256;
/// Bound on each derived switch/coil/lamp map and bounded observation summary.
pub const MAX_STATE_SUMMARY_ENTRIES: usize = 64;
/// Default and maximum stuck-ball calibration window.
pub const DEFAULT_STUCK_BALL_MS: u64 = 5_000;
pub const MIN_STUCK_BALL_MS: u64 = 1;
pub const MAX_STUCK_BALL_MS: u64 = 300_000;
/// Default coordinate movement tolerance in table units.
pub const DEFAULT_MOVEMENT_EPSILON: f64 = 0.5;
/// Longest marker line considered; longer lines are ignored, not parsed.
const MAX_STATE_LINE_BYTES: usize = 4096;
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
            "runtime error on line",
            "compile error on line",
            "microsoft vbscript",
            "script error",
            "game script",
        ],
        note: "script or runtime error, usually carrying a line number and column",
    },
    KeyPattern {
        kind: "runtime-error",
        needles: &[
            "this table has no timer named",
            "no timer named",
            "timer not found",
            "cannot find timer",
            "object not found",
            "cannot find object",
            "object does not exist",
        ],
        note: "missing timer or object named by the script or VPM (for example 'This table has no timer named ...')",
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
        needles: &["nvram", "spike 3: nvram:"],
        note: "NVRAM restore or commit (including Spike 3 nvram lines)",
    },
    KeyPattern {
        kind: "node-frame",
        needles: &["0x40", "0x41", "node frame", "spike 3: node:"],
        note: "VPMU node frame traffic (0x40/0x41 frames, Spike 3 node lines)",
    },
    KeyPattern {
        kind: "late-flip",
        needles: &["late flip"],
        note: "late flip report",
    },
    KeyPattern {
        kind: "file-io-error",
        needles: &[
            "permission denied",
            "path not found",
            "file not found",
            "cannot find the file",
            "cannot open",
            "could not open",
            "unable to open",
            "error opening",
            "input/output error",
            "file already exists",
            "disk full",
            "not enough storage",
            "device not ready",
        ],
        note: "table-side script file I/O failure (attempted path and error when present)",
    },
];

/// A table-side script file I/O failure parsed from a log line.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct FileIoFailure {
    /// Byte offset of the line in the log, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<u64>,
    /// Attempted path parsed from the line, when one is present.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Error phrase or the complete line.
    pub error: String,
    pub text: String,
}

fn quoted_paths(text: &str) -> Vec<String> {
    let mut paths = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\'' && ch != '"' {
            continue;
        }
        let quote = ch;
        let mut value = String::new();
        for next in chars.by_ref() {
            if next == quote {
                break;
            }
            value.push(next);
        }
        let trimmed = value.trim();
        let looks_like_path = trimmed.len() >= 3
            && trimmed.len() <= 300
            && (trimmed.contains('\\')
                || trimmed.contains('/')
                || trimmed.contains(":\\")
                || trimmed.to_ascii_lowercase().ends_with(".vbs")
                || trimmed.to_ascii_lowercase().ends_with(".txt")
                || trimmed.to_ascii_lowercase().ends_with(".log")
                || trimmed.to_ascii_lowercase().ends_with(".ini")
                || trimmed.to_ascii_lowercase().ends_with(".csv")
                || trimmed.to_ascii_lowercase().ends_with(".json")
                || trimmed.to_ascii_lowercase().ends_with(".xml"));
        if looks_like_path {
            paths.push(trimmed.to_string());
        }
    }
    paths
}

/// Recognises a table-side script file I/O failure and extracts its attempted
/// path and error phrase. Lexical only; no file is opened.
pub fn file_io_failure(text: &str) -> Option<FileIoFailure> {
    let lower = text.to_ascii_lowercase();
    const ERRORS: &[&str] = &[
        "permission denied",
        "path not found",
        "file not found",
        "cannot find the file",
        "cannot open",
        "could not open",
        "unable to open",
        "error opening",
        "input/output error",
        "file already exists",
        "disk full",
        "not enough storage",
        "device not ready",
    ];
    let error = ERRORS
        .iter()
        .find(|needle| lower.contains(**needle))
        .map(|needle| (*needle).to_string())
        .or_else(|| {
            (lower.contains("filesystemobject")
                && (lower.contains("error") || lower.contains("failed") || lower.contains("fail")))
            .then(|| "file I/O error".to_string())
        })?;
    let path = quoted_paths(text).into_iter().next();
    Some(FileIoFailure {
        offset: None,
        path,
        error,
        text: text.to_string(),
    })
}

/// One script/runtime error parsed from a player log window.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RuntimeErrorSummary {
    /// Byte offset of the line in the log, when known.
    pub offset: u64,
    /// `script-error` (script/runtime/compile error with line/column) or
    /// `runtime-error` (missing timer/object message such as
    /// `This table has no timer named ...`).
    pub kind: String,
    /// Line number parsed from the message, when it carries one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_number: Option<u32>,
    /// Column parsed from `col <n>` / `column <n>`, when it carries one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<u32>,
    pub text: String,
}

/// One explicit state marker line emitted by a table-side self-driver.
///
/// Protocol: a log line containing the exact prefix `VPX_MCP_STATE` followed
/// by either a flat JSON object (`VPX_MCP_STATE {"ball":"in_play","trough":3}`)
/// or whitespace/comma-separated `key=value` fields
/// (`VPX_MCP_STATE ball=in_play trough=3 lamp=L1 switch=9`). Only scalar
/// values are recorded; the parser never interprets or infers table state.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct StateObservation {
    /// Byte offset of the marker line in the log window.
    pub offset: u64,
    /// The observed marker line, bounded and cut with `…` when long.
    pub text: String,
    /// Observed key/value fields, exactly as written in the marker line.
    pub fields: BTreeMap<String, serde_json::Value>,
}

fn valid_state_key(key: &str) -> bool {
    !key.is_empty()
        && key.chars().count() <= MAX_STATE_KEY_CHARS
        && key
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.'))
}

fn valid_state_scalar(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::Number(_) => true,
        serde_json::Value::String(text) => text.chars().count() <= MAX_STATE_STRING_CHARS,
        _ => false,
    }
}

/// True when a parsed marker map has 1-`MAX_STATE_FIELDS` keys and scalar values.
pub fn state_fields_valid(fields: &BTreeMap<String, serde_json::Value>) -> bool {
    !fields.is_empty()
        && fields.len() <= MAX_STATE_FIELDS
        && fields
            .iter()
            .all(|(key, value)| valid_state_key(key) && valid_state_scalar(value))
}

/// Calibration for stuck-ball detection derived from explicit state markers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ObservationCalibration {
    /// A ball count greater than zero with no position change for this many
    /// milliseconds is reported as stuck.
    pub stuck_ball_ms: u64,
    /// Movement at or below this distance is treated as no movement.
    pub movement_epsilon: f64,
}

impl Default for ObservationCalibration {
    fn default() -> Self {
        Self {
            stuck_ball_ms: DEFAULT_STUCK_BALL_MS,
            movement_epsilon: DEFAULT_MOVEMENT_EPSILON,
        }
    }
}

/// Bounded stuck-ball summary derived from explicit marker fields.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct StuckBallSummary {
    pub detected: bool,
    pub threshold_ms: u64,
    pub ball_count: Option<i64>,
    /// Longest observed stationary interval while a ball was in play.
    pub stationary_ms: Option<u64>,
    /// Number of timestamped markers carrying an in-play ball position
    /// (bounded). Timestamp-less positions do not infer a stationary duration.
    pub samples: u32,
}

/// Bounded latest-state summary derived from explicit `VPX_MCP_STATE`
/// markers. No state is inferred beyond the marker fields: keys named
/// `switch`/`switch.<id>`, `coil`/`coil.<id>`, `lamp`/`lamp.<id>`, `ball`,
/// `trough`, `ball_count`, `credits`, `start` and `ball_x`/`ball_y` are
/// summarized. A stuck ball is reported only when a marker gives a numeric
/// ball count greater than zero, a ball position, and an explicit `t_ms` (or
/// `time_ms` / `at_ms` / `ms`) timestamp showing no movement beyond the
/// tolerance for the calibrated window. Detection is current-window only:
/// movement or a drained state clears it, and markers without a timestamp
/// never infer a stationary duration.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ObservationSummary {
    pub observation_count: u32,
    pub runtime_error_count: u32,
    pub switches: BTreeMap<String, serde_json::Value>,
    pub coils: BTreeMap<String, serde_json::Value>,
    pub lamps: BTreeMap<String, serde_json::Value>,
    pub ball: Option<serde_json::Value>,
    pub trough: Option<serde_json::Value>,
    pub ball_count: Option<i64>,
    pub credits: Option<i64>,
    pub start: Option<serde_json::Value>,
    pub stuck_ball: StuckBallSummary,
    pub truncated: bool,
}

fn scalar_i64(value: &serde_json::Value) -> Option<i64> {
    match value {
        serde_json::Value::Number(number) => number.as_i64(),
        serde_json::Value::String(text) => text.trim().parse::<i64>().ok(),
        _ => None,
    }
}

fn scalar_f64(value: &serde_json::Value) -> Option<f64> {
    match value {
        serde_json::Value::Number(number) => number.as_f64().filter(|v| v.is_finite()),
        serde_json::Value::String(text) => {
            text.trim().parse::<f64>().ok().filter(|v| v.is_finite())
        }
        _ => None,
    }
}

fn marker_millis(fields: &BTreeMap<String, serde_json::Value>) -> Option<u64> {
    for key in ["t_ms", "time_ms", "at_ms", "ms"] {
        if let Some(value) = fields.get(key).and_then(scalar_i64)
            && value >= 0
        {
            return Some(value as u64);
        }
    }
    None
}

fn marker_category(key: &str, singular: &str, plural: &str) -> Option<String> {
    let lower = key.to_ascii_lowercase();
    if lower == singular || lower == plural {
        return Some(singular.to_string());
    }
    for separator in ['.', '_'] {
        let prefix = format!("{singular}{separator}");
        if let Some(rest) = lower.strip_prefix(&prefix)
            && !rest.is_empty()
        {
            return Some(rest.to_string());
        }
    }
    None
}

fn marker_position(fields: &BTreeMap<String, serde_json::Value>) -> Option<(f64, f64, f64)> {
    let x = fields
        .get("ball_x")
        .or_else(|| fields.get("ball.x"))
        .or_else(|| fields.get("x"))
        .and_then(scalar_f64)?;
    let y = fields
        .get("ball_y")
        .or_else(|| fields.get("ball.y"))
        .or_else(|| fields.get("y"))
        .and_then(scalar_f64)?;
    let z = fields
        .get("ball_z")
        .or_else(|| fields.get("ball.z"))
        .or_else(|| fields.get("z"))
        .and_then(scalar_f64)
        .unwrap_or(0.0);
    Some((x, y, z))
}

fn marker_ball_count(fields: &BTreeMap<String, serde_json::Value>) -> Option<i64> {
    for key in ["ball_count", "balls", "ball.count"] {
        if let Some(value) = fields.get(key).and_then(scalar_i64) {
            return Some(value);
        }
    }
    fields.get("ball").and_then(scalar_i64)
}

fn insert_bounded(
    map: &mut BTreeMap<String, serde_json::Value>,
    key: String,
    value: serde_json::Value,
    truncated: &mut bool,
) {
    if map.contains_key(&key) || map.len() < MAX_STATE_SUMMARY_ENTRIES {
        map.insert(key, value);
    } else {
        *truncated = true;
    }
}

/// Builds a bounded latest-state and stuck-ball summary from explicit
/// observation markers. Only marker fields are used; nothing is inferred from
/// log text outside the markers.
pub fn summarize_state_observations(
    observations: &[StateObservation],
    runtime_error_count: usize,
    calibration: &ObservationCalibration,
) -> ObservationSummary {
    let mut switches = BTreeMap::new();
    let mut coils = BTreeMap::new();
    let mut lamps = BTreeMap::new();
    let mut ball: Option<serde_json::Value> = None;
    let mut trough: Option<serde_json::Value> = None;
    let mut ball_count: Option<i64> = None;
    let mut credits: Option<i64> = None;
    let mut start: Option<serde_json::Value> = None;
    let mut truncated = observations.len() > MAX_STATE_OBSERVATIONS;
    let mut now_ms = 0u64;
    let mut last_pos: Option<(f64, f64, f64)> = None;
    let mut last_move_ms: Option<u64> = None;
    let mut stationary_ms: Option<u64> = None;
    let mut detected = false;
    let mut samples = 0u32;
    let tail_start = observations.len().saturating_sub(MAX_STATE_OBSERVATIONS);
    for observation in &observations[tail_start..] {
        let fields = &observation.fields;
        let marker_time = marker_millis(fields);
        if let Some(millis) = marker_time {
            now_ms = millis;
        }
        let explicit_count = marker_ball_count(fields);
        if let Some(value) = explicit_count {
            ball_count = Some(value);
        }
        for (key, value) in fields {
            if let Some(name) = marker_category(key, "switch", "switches") {
                insert_bounded(&mut switches, name, value.clone(), &mut truncated);
            } else if let Some(name) = marker_category(key, "coil", "coils") {
                insert_bounded(&mut coils, name, value.clone(), &mut truncated);
            } else if let Some(name) = marker_category(key, "lamp", "lamps") {
                insert_bounded(&mut lamps, name, value.clone(), &mut truncated);
            } else if key.eq_ignore_ascii_case("ball") || key.eq_ignore_ascii_case("ball_state") {
                ball = Some(value.clone());
            } else if key.eq_ignore_ascii_case("trough")
                || key.eq_ignore_ascii_case("troughs")
                || key.eq_ignore_ascii_case("trough_count")
            {
                trough = Some(value.clone());
            } else if key.eq_ignore_ascii_case("credits")
                || key.eq_ignore_ascii_case("credit")
                || key.eq_ignore_ascii_case("credit_count")
            {
                if let Some(number) = scalar_i64(value) {
                    credits = Some(number);
                }
            } else if key.eq_ignore_ascii_case("start")
                || key.eq_ignore_ascii_case("started")
                || key.eq_ignore_ascii_case("start_state")
            {
                start = Some(value.clone());
            }
        }
        let marker_state = fields.iter().find_map(|(key, value)| {
            (key.eq_ignore_ascii_case("ball") || key.eq_ignore_ascii_case("ball_state"))
                .then(|| value.as_str().map(|text| text.to_ascii_lowercase()))
                .flatten()
        });
        let state_drained = marker_state
            .as_deref()
            .is_some_and(|state| matches!(state, "drained" | "trough" | "ejected" | "none"));
        let state_in_play = marker_state
            .as_deref()
            .is_some_and(|state| matches!(state, "in_play" | "playing" | "kick" | "live"));
        if state_drained || (explicit_count == Some(0) && !state_in_play) {
            ball_count = Some(0);
            last_pos = None;
            last_move_ms = None;
            detected = false;
            continue;
        }
        if state_in_play && ball_count.is_none_or(|count| count <= 0) {
            ball_count = Some(1);
        }
        if let Some(position) = marker_position(fields) {
            if ball_count.is_none_or(|count| count <= 0)
                && (state_in_play || explicit_count.is_none())
            {
                ball_count = Some(1);
            }
            let count = ball_count.unwrap_or(0);
            if count > 0 {
                if marker_time.is_some() {
                    samples = samples.saturating_add(1);
                }
                let moved = match last_pos {
                    Some(previous) => {
                        let dx = position.0 - previous.0;
                        let dy = position.1 - previous.1;
                        let dz = position.2 - previous.2;
                        (dx * dx + dy * dy + dz * dz).sqrt() > calibration.movement_epsilon
                    }
                    None => true,
                };
                if last_pos.is_none() || moved {
                    last_move_ms = marker_time.map(|_| now_ms);
                    // Detection is current-window only: movement clears a
                    // previously detected stuck ball.
                    detected = false;
                } else if last_move_ms.is_none() && marker_time.is_some() {
                    last_move_ms = Some(now_ms);
                }
                last_pos = Some(position);
                if let (Some(start_ms), Some(_)) = (last_move_ms, marker_time) {
                    let stationary = now_ms.saturating_sub(start_ms);
                    stationary_ms =
                        Some(stationary_ms.map_or(stationary, |max| max.max(stationary)));
                    detected = stationary >= calibration.stuck_ball_ms;
                }
            } else {
                last_pos = None;
                last_move_ms = None;
                detected = false;
            }
        } else if ball_count.unwrap_or(0) <= 0 {
            last_pos = None;
            last_move_ms = None;
            detected = false;
        }
    }
    ObservationSummary {
        observation_count: observations.len().min(MAX_STATE_OBSERVATIONS) as u32,
        runtime_error_count: runtime_error_count.min(MAX_RUNTIME_ERRORS) as u32,
        switches,
        coils,
        lamps,
        ball,
        trough,
        ball_count,
        credits,
        start,
        stuck_ball: StuckBallSummary {
            detected,
            threshold_ms: calibration.stuck_ball_ms,
            ball_count,
            stationary_ms,
            samples,
        },
        truncated,
    }
}

/// True when the markers satisfy the calibrated stuck-ball condition.
pub fn stuck_ball_detected(
    observations: &[StateObservation],
    calibration: &ObservationCalibration,
) -> bool {
    summarize_state_observations(observations, 0, calibration)
        .stuck_ball
        .detected
}

/// True when a derived observation summary is bounded and uses scalar values.
pub fn observation_summary_valid(summary: &ObservationSummary) -> bool {
    if summary.observation_count as usize > MAX_STATE_OBSERVATIONS
        || summary.runtime_error_count as usize > MAX_RUNTIME_ERRORS
        || summary.stuck_ball.threshold_ms < MIN_STUCK_BALL_MS
        || summary.stuck_ball.threshold_ms > MAX_STUCK_BALL_MS
        || summary.stuck_ball.samples as usize > MAX_STATE_OBSERVATIONS
    {
        return false;
    }
    let scalar_fields = |fields: &BTreeMap<String, serde_json::Value>| {
        fields.len() <= MAX_STATE_SUMMARY_ENTRIES
            && fields
                .iter()
                .all(|(key, value)| valid_state_key(key) && valid_state_scalar(value))
    };
    scalar_fields(&summary.switches)
        && scalar_fields(&summary.coils)
        && scalar_fields(&summary.lamps)
        && summary.ball.as_ref().is_none_or(valid_state_scalar)
        && summary.trough.as_ref().is_none_or(valid_state_scalar)
        && summary.start.as_ref().is_none_or(valid_state_scalar)
}

/// Recognises a script/runtime error line and returns its summary kind.
pub fn runtime_error_kind(text: &str) -> Option<&'static str> {
    let keys = keys_for(text);
    if keys.contains(&"script-error") {
        Some("script-error")
    } else if keys.contains(&"runtime-error") {
        Some("runtime-error")
    } else {
        None
    }
}

/// Parses one log line as a script/runtime error summary. Lexical only.
pub fn runtime_error_summary(text: &str, offset: u64) -> Option<RuntimeErrorSummary> {
    let kind = runtime_error_kind(text)?;
    Some(RuntimeErrorSummary {
        offset,
        kind: kind.to_string(),
        line_number: line_number(text),
        column: column_number(text),
        text: cut(text.to_string()),
    })
}

fn split_state_tokens(input: &str) -> Option<Vec<String>> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    for ch in input.chars() {
        match quote {
            Some(open) => {
                current.push(ch);
                if ch == open {
                    quote = None;
                }
            }
            None => {
                if ch == '\'' || ch == '"' {
                    quote = Some(ch);
                    current.push(ch);
                } else if ch.is_whitespace() || matches!(ch, ',' | ';') {
                    if !current.is_empty() {
                        tokens.push(std::mem::take(&mut current));
                    }
                } else {
                    current.push(ch);
                }
            }
        }
    }
    if quote.is_some() {
        return None;
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    Some(tokens)
}

fn parse_state_scalar(raw: &str) -> Option<serde_json::Value> {
    let value = raw.trim();
    if value.is_empty() {
        return None;
    }
    if (value.starts_with('"') && value.ends_with('"') && value.len() >= 2)
        || (value.starts_with('\'') && value.ends_with('\'') && value.len() >= 2)
    {
        let inner = &value[1..value.len() - 1];
        if inner.chars().count() > MAX_STATE_STRING_CHARS {
            return None;
        }
        return Some(serde_json::Value::String(inner.to_string()));
    }
    let lower = value.to_ascii_lowercase();
    if lower == "true" {
        return Some(serde_json::Value::Bool(true));
    }
    if lower == "false" {
        return Some(serde_json::Value::Bool(false));
    }
    if let Ok(number) = value.parse::<i64>() {
        return Some(serde_json::Value::Number(number.into()));
    }
    if let Ok(number) = value.parse::<f64>()
        && number.is_finite()
        && let Some(number) = serde_json::Number::from_f64(number)
    {
        return Some(serde_json::Value::Number(number));
    }
    if value.chars().count() > MAX_STATE_STRING_CHARS {
        return None;
    }
    Some(serde_json::Value::String(value.to_string()))
}

fn parse_state_fields(rest: &str) -> Option<BTreeMap<String, serde_json::Value>> {
    let rest = rest.trim();
    if rest.is_empty() {
        return None;
    }
    let fields = if rest.starts_with('{') {
        let value: serde_json::Value = serde_json::from_str(rest).ok()?;
        let object = value.as_object()?;
        if object.is_empty() || object.len() > MAX_STATE_FIELDS {
            return None;
        }
        let mut fields = BTreeMap::new();
        for (key, value) in object {
            if !valid_state_key(key) || !valid_state_scalar(value) {
                return None;
            }
            fields.insert(key.clone(), value.clone());
        }
        fields
    } else {
        let tokens = split_state_tokens(rest)?;
        let mut fields = BTreeMap::new();
        for token in tokens {
            let (key, raw) = token.split_once('=')?;
            let key = key.trim();
            if !valid_state_key(key) || fields.contains_key(key) {
                return None;
            }
            let value = parse_state_scalar(raw)?;
            if !valid_state_scalar(&value) {
                return None;
            }
            fields.insert(key.to_string(), value);
        }
        fields
    };
    state_fields_valid(&fields).then_some(fields)
}

/// Parses one explicit `VPX_MCP_STATE` marker line. Lines without the exact
/// prefix, malformed markers, oversized lines and nested JSON values are
/// ignored; no state is inferred beyond the marker itself.
pub fn state_observation(line: &str, offset: u64) -> Option<StateObservation> {
    if line.len() > MAX_STATE_LINE_BYTES {
        return None;
    }
    let mut marker_end = None;
    for (index, _) in line.match_indices(STATE_MARKER) {
        let before_ok = line[..index]
            .chars()
            .next_back()
            .is_none_or(|ch| !(ch.is_ascii_alphanumeric() || ch == '_'));
        let end = index + STATE_MARKER.len();
        let after_ok = line[end..]
            .chars()
            .next()
            .is_some_and(|ch| ch.is_whitespace() || ch == ':' || ch == '=');
        if before_ok && after_ok {
            marker_end = Some(end);
            break;
        }
    }
    let end = marker_end?;
    let mut rest = line[end..].trim_start();
    if let Some(stripped) = rest.strip_prefix(':').or_else(|| rest.strip_prefix('=')) {
        rest = stripped.trim_start();
    }
    let fields = parse_state_fields(rest)?;
    Some(StateObservation {
        offset,
        text: cut(line.to_string()),
        fields,
    })
}

/// Parses bounded runtime errors from complete log-window text starting at
/// `base_offset`.
pub fn runtime_errors_in_window(text: &str, base_offset: u64) -> Vec<RuntimeErrorSummary> {
    let mut errors = Vec::new();
    let mut offset = base_offset;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if let Some(error) = runtime_error_summary(trimmed, offset) {
            errors.push(error);
            if errors.len() >= MAX_RUNTIME_ERRORS {
                break;
            }
        }
        offset = offset.saturating_add(line.len() as u64);
    }
    errors
}

/// Parses bounded `VPX_MCP_STATE` observation markers from log-window text
/// starting at `base_offset`, retaining the most recent markers in a rolling
/// tail so later state is never hidden by an earlier burst.
pub fn state_observations_in_window(text: &str, base_offset: u64) -> Vec<StateObservation> {
    state_observations_in_window_bounded(text, base_offset).0
}

/// Parses the rolling tail of `VPX_MCP_STATE` markers and reports whether any
/// older markers in the window were dropped.
pub fn state_observations_in_window_bounded(
    text: &str,
    base_offset: u64,
) -> (Vec<StateObservation>, bool) {
    let mut observations: Vec<StateObservation> = Vec::new();
    let mut truncated = false;
    let mut offset = base_offset;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if let Some(observation) = state_observation(trimmed, offset) {
            if observations.len() >= MAX_STATE_OBSERVATIONS {
                observations.remove(0);
                truncated = true;
            }
            observations.push(observation);
        }
        offset = offset.saturating_add(line.len() as u64);
    }
    (observations, truncated)
}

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
    /// Column parsed from `col <n>` / `column <n>`, when it carries one.
    pub column: Option<u32>,
    /// Attempted path parsed from a table-side file I/O failure line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub text: String,
}

/// Result of one `--player-log` call.
#[derive(Debug, Serialize)]
pub struct Report {
    pub schema_version: u32,
    pub file: String,
    pub exists: bool,
    pub size: u64,
    /// Requested `--from` offset (`0` when `--since-last` resolved the window).
    pub from_offset: u64,
    /// Effective byte offset where the returned window starts.
    pub window_start: u64,
    /// `--since-last` marker text, when requested.
    pub since_last: Option<String>,
    /// True when the `--since-last` marker was found; `None` without one.
    pub marker_found: Option<bool>,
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
    /// Literal marker; the window starts after its last complete line.
    pub since_last: Option<String>,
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
            since_last: None,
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

fn number_after_marker(text: &str, markers: &[&str]) -> Option<u32> {
    let lower = text.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let boundary = |position: usize| {
        position == 0
            || !(bytes[position - 1].is_ascii_alphanumeric() || bytes[position - 1] == b'_')
    };
    let mut candidates: Vec<(usize, &str)> = Vec::new();
    for marker in markers {
        let mut index = 0usize;
        while let Some(found) = lower[index..].find(marker) {
            let position = index + found;
            if boundary(position) {
                candidates.push((position, *marker));
            }
            index = position + marker.len();
        }
    }
    candidates.sort_by_key(|(position, marker)| (*position, std::cmp::Reverse(marker.len())));
    for (position, marker) in candidates {
        let mut cursor = position + marker.len();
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
    }
    None
}

/// First `line <n>` / `line: <n>` number in a message.
pub fn line_number(text: &str) -> Option<u32> {
    number_after_marker(text, &["line"])
}

/// First `col <n>` / `column <n>` number in a message.
pub fn column_number(text: &str) -> Option<u32> {
    number_after_marker(text, &["column", "col"])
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
    if let Some(marker) = &options.since_last {
        let chars = marker.chars().count();
        if chars == 0 || chars > MAX_MARKER_LEN || marker.chars().any(|c| c == '\r' || c == '\n') {
            bail!(
                "--since-last marker must contain 1–{MAX_MARKER_LEN} characters and no line breaks"
            );
        }
    }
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

struct Window {
    start: u64,
    marker_found: Option<bool>,
}

/// Resolve the effective window start. `--since-last` searches the last
/// `MAX_READ_BYTES` of the file, extended back to the previous line boundary
/// so a marker line crossing that boundary is not skipped, for the last line
/// containing the marker and starts after that line; a missing marker falls
/// back to offset 0. A marker on the final line without a trailing newline is
/// found and starts the window at the end of the file.
fn resolve_window(path: &Path, options: &Options) -> Result<Window> {
    const BOUNDARY_BACK_BYTES: u64 = 64 * 1024;
    let Some(marker) = &options.since_last else {
        return Ok(Window {
            start: options.from,
            marker_found: None,
        });
    };
    let size = std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
    if size == 0 || !path.is_file() {
        return Ok(Window {
            start: 0,
            marker_found: Some(false),
        });
    }
    let scan_start = size.saturating_sub(MAX_READ_BYTES);
    let mut origin = scan_start;
    if scan_start > 0 {
        let back_len = scan_start.min(BOUNDARY_BACK_BYTES) as usize;
        let back_start = scan_start - back_len as u64;
        let mut file =
            std::fs::File::open(path).with_context(|| format!("Cannot open {}", path.display()))?;
        file.seek(SeekFrom::Start(back_start))?;
        let mut back = vec![0u8; back_len];
        let mut read = 0usize;
        while read < back_len {
            let count = file.read(&mut back[read..])?;
            if count == 0 {
                break;
            }
            read += count;
        }
        back.truncate(read);
        origin = match back.iter().rposition(|byte| *byte == b'\n') {
            Some(index) => back_start + index as u64 + 1,
            None => back_start,
        };
    }
    let mut file =
        std::fs::File::open(path).with_context(|| format!("Cannot open {}", path.display()))?;
    file.seek(SeekFrom::Start(origin))?;
    let wanted = (size - origin).min(MAX_READ_BYTES + BOUNDARY_BACK_BYTES) as usize;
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
    let needle = marker.to_ascii_lowercase();
    let line_matches = |bytes: &[u8]| {
        String::from_utf8_lossy(bytes)
            .to_ascii_lowercase()
            .contains(&needle)
    };
    let mut line_start = 0usize;
    let mut found: Option<u64> = None;
    for index in 0..buffer.len() {
        if buffer[index] == b'\n' {
            let mut end = index;
            if end > line_start && buffer[end - 1] == b'\r' {
                end -= 1;
            }
            if line_matches(&buffer[line_start..end]) {
                found = Some(origin + index as u64 + 1);
            }
            line_start = index + 1;
        }
    }
    // A marker on the final line without a trailing newline still counts; the
    // window then starts at the end of the file.
    if line_start < buffer.len() {
        let mut end = buffer.len();
        if end > line_start && buffer[end - 1] == b'\r' {
            end -= 1;
        }
        if line_matches(&buffer[line_start..end]) {
            found = Some(origin + buffer.len() as u64);
        }
    }
    match found {
        Some(start) => Ok(Window {
            start,
            marker_found: Some(true),
        }),
        None => Ok(Window {
            start: 0,
            marker_found: Some(false),
        }),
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
    let window = resolve_window(&path, options)?;
    let deadline = Instant::now() + Duration::from_millis(options.timeout_ms);
    let mut offset = window.start;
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
            let (line_number, column) = if keys.contains(&"script-error") {
                (line_number(text), column_number(text))
            } else {
                (None, None)
            };
            key_lines.push(KeyLine {
                kind: keys[0],
                offset: *offset,
                line_number,
                column,
                path: file_io_failure(text).and_then(|failure| failure.path),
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
        window_start: window.start,
        since_last: options.since_last.clone(),
        marker_found: window.marker_found,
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
                || message.contains("--since-last")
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
    let mut from_set = false;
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
                from_set = true;
                options.from = next("--from")?
                    .parse()
                    .context("--from must be a byte offset")?
            }
            "--since-last" | "--session" => options.since_last = Some(next("--since-last")?),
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
    if from_set && options.since_last.is_some() {
        bail!("--from and --since-last cannot be combined");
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
        assert_eq!(
            column_number("Runtime error on line 1, col 5 and column 12: x"),
            Some(5),
            "the first column marker wins"
        );
        assert_eq!(column_number("Runtime error on line 3: protocol: 9"), None);
        assert_eq!(line_number("Runtime error on line 3: outline 4"), Some(3));
        let decisive = "Runtime error on line 1, col 0: Wrong number of arguments or invalid property assignment: 'SolAutoPlunger'";
        assert!(keys_for(decisive).contains(&"script-error"));
        assert_eq!(line_number(decisive), Some(1));
        assert_eq!(column_number(decisive), Some(0));
        assert!(
            keys_for("Compile error on line 7, column 12: expected end of statement")
                .contains(&"script-error")
        );
        assert_eq!(
            column_number("Compile error on line 7, column 12: bad"),
            Some(12)
        );
        assert_eq!(column_number("no column here"), None);
        assert!(keys_for("Spike 3: node: 12 34").contains(&"node-frame"));
        assert!(keys_for("Spike 3: nvram: power down").contains(&"nvram"));
    }

    #[test]
    fn runtime_errors_and_state_markers_are_parsed_and_bounded() {
        assert!(
            KEY_PATTERNS
                .iter()
                .any(|pattern| pattern.kind == "runtime-error")
        );
        let timer = runtime_error_summary("VPMU: This table has no timer named PulseTimer", 10)
            .expect("timer error");
        assert_eq!(timer.kind, "runtime-error");
        assert_eq!(timer.line_number, None);
        assert!(
            timer
                .text
                .contains("This table has no timer named PulseTimer")
        );
        let script = runtime_error_summary("Runtime error on line 9, col 3: boom", 20)
            .expect("script error");
        assert_eq!(script.kind, "script-error");
        assert_eq!(script.line_number, Some(9));
        assert_eq!(script.column, Some(3));
        assert!(runtime_error_summary("ordinary line", 0).is_none());

        let json = state_observation(
            "VPMU: VPX_MCP_STATE {\"ball\":\"in_play\",\"trough\":3,\"lamp\":\"L1\",\"switch\":9}",
            5,
        )
        .expect("json marker");
        assert_eq!(json.offset, 5);
        assert_eq!(json.fields["ball"], serde_json::json!("in_play"));
        assert_eq!(json.fields["trough"], serde_json::json!(3));
        assert_eq!(json.fields["lamp"], serde_json::json!("L1"));
        assert_eq!(json.fields["switch"], serde_json::json!(9));

        let keyed = state_observation(
            "VPX_MCP_STATE ball=in_play trough=3 lamp=L1 switch=9 flag=true label=\"left flipper\"",
            7,
        )
        .expect("key=value marker");
        assert_eq!(keyed.fields["ball"], serde_json::json!("in_play"));
        assert_eq!(keyed.fields["trough"], serde_json::json!(3));
        assert_eq!(keyed.fields["flag"], serde_json::json!(true));
        assert_eq!(keyed.fields["label"], serde_json::json!("left flipper"));

        assert!(state_observation("no marker here", 0).is_none());
        assert!(state_observation("VPX_MCP_STATEball=in_play", 0).is_none());
        assert!(state_observation("prefixVPX_MCP_STATE ball=in_play", 0).is_none());
        assert!(state_observation("x_VPX_MCP_STATE ball=in_play", 0).is_none());
        assert!(state_observation("[VPX_MCP_STATE: ball=in_play]", 0).is_some());
        assert!(state_observation("VPX_MCP_STATE {not json", 0).is_none());
        assert!(state_observation("VPX_MCP_STATE {\"nested\":{\"a\":1}}", 0).is_none());
        assert!(state_observation("VPX_MCP_STATE =value", 0).is_none());
        assert!(state_observation("VPX_MCP_STATE dup=1 dup=2", 0).is_none());
        let too_many = (0..=MAX_STATE_FIELDS)
            .map(|index| format!("k{index}={index}"))
            .collect::<Vec<_>>()
            .join(" ");
        assert!(state_observation(&format!("VPX_MCP_STATE {too_many}"), 0).is_none());

        let window = "line\nRuntime error on line 2, col 1: bad\nVPX_MCP_STATE ball=in_play\n";
        let errors = runtime_errors_in_window(window, 100);
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].offset, 105);
        assert_eq!(errors[0].line_number, Some(2));
        assert_eq!(errors[0].column, Some(1));
        let observations = state_observations_in_window(window, 100);
        assert_eq!(observations.len(), 1);
        assert!(observations[0].offset > errors[0].offset);
        assert_eq!(observations[0].fields["ball"], serde_json::json!("in_play"));
    }

    #[test]
    fn state_observation_summary_covers_each_state_and_stuck_ball_thresholds() {
        let lines = [
            "VPX_MCP_STATE switch.1=true coil.2=on lamp.3=off ball=in_play trough=4 ball_count=1 t_ms=0 ball_x=10 ball_y=20 credits=2 start=ready",
            "VPX_MCP_STATE ball_count=1 t_ms=500 ball_x=10 ball_y=20",
            "VPX_MCP_STATE ball_count=1 t_ms=1000 ball_x=10 ball_y=20",
        ];
        let observations: Vec<StateObservation> = lines
            .iter()
            .enumerate()
            .filter_map(|(index, line)| state_observation(line, index as u64))
            .collect();
        assert_eq!(observations.len(), 3);
        let calibration = ObservationCalibration {
            stuck_ball_ms: 900,
            movement_epsilon: 0.5,
        };
        let summary = summarize_state_observations(&observations, 2, &calibration);
        assert!(observation_summary_valid(&summary));
        assert_eq!(summary.switches["1"], serde_json::json!(true));
        assert_eq!(summary.coils["2"], serde_json::json!("on"));
        assert_eq!(summary.lamps["3"], serde_json::json!("off"));
        assert_eq!(summary.ball, Some(serde_json::json!("in_play")));
        assert_eq!(summary.trough, Some(serde_json::json!(4)));
        assert_eq!(summary.ball_count, Some(1));
        assert_eq!(summary.credits, Some(2));
        assert_eq!(summary.start, Some(serde_json::json!("ready")));
        assert_eq!(summary.runtime_error_count, 2);
        assert!(summary.stuck_ball.detected);
        assert_eq!(summary.stuck_ball.stationary_ms, Some(1000));
        assert!(stuck_ball_detected(&observations, &calibration));

        let moving = vec![
            state_observation("VPX_MCP_STATE ball_count=1 t_ms=0 ball_x=10 ball_y=20", 0).unwrap(),
            state_observation(
                "VPX_MCP_STATE ball_count=1 t_ms=1000 ball_x=20 ball_y=20",
                1,
            )
            .unwrap(),
        ];
        assert!(!stuck_ball_detected(&moving, &calibration));
        let too_short = ObservationCalibration {
            stuck_ball_ms: 2000,
            ..calibration
        };
        assert!(!stuck_ball_detected(&observations, &too_short));

        // Stuck detection is not sticky: moving or draining clears it.
        let moving_after_stuck = vec![
            state_observation("VPX_MCP_STATE ball_count=1 t_ms=0 ball_x=10 ball_y=20", 0).unwrap(),
            state_observation(
                "VPX_MCP_STATE ball_count=1 t_ms=1000 ball_x=10 ball_y=20",
                1,
            )
            .unwrap(),
            state_observation(
                "VPX_MCP_STATE ball_count=1 t_ms=1100 ball_x=40 ball_y=20",
                2,
            )
            .unwrap(),
        ];
        assert!(!stuck_ball_detected(&moving_after_stuck, &calibration));
        let drained_after_stuck = vec![
            state_observation("VPX_MCP_STATE ball_count=1 t_ms=0 ball_x=10 ball_y=20", 0).unwrap(),
            state_observation(
                "VPX_MCP_STATE ball_count=1 t_ms=1000 ball_x=10 ball_y=20",
                1,
            )
            .unwrap(),
            state_observation("VPX_MCP_STATE ball_count=0 ball=drained t_ms=1100", 2).unwrap(),
        ];
        assert!(!stuck_ball_detected(&drained_after_stuck, &calibration));

        // Without explicit timestamps no stationary duration is inferred.
        let timestamp_less = vec![
            state_observation("VPX_MCP_STATE ball_count=1 ball_x=10 ball_y=20", 0).unwrap(),
            state_observation("VPX_MCP_STATE ball_count=1 ball_x=10 ball_y=20", 1).unwrap(),
        ];
        let summary = summarize_state_observations(&timestamp_less, 0, &calibration);
        assert!(!summary.stuck_ball.detected);
        assert_eq!(summary.stuck_ball.stationary_ms, None);
    }

    #[test]
    fn state_observation_summary_normalizes_drained_without_count_and_reinplay() {
        let calibration = ObservationCalibration {
            stuck_ball_ms: 500,
            movement_epsilon: 0.5,
        };
        let drained_without_count = vec![
            state_observation("VPX_MCP_STATE ball_count=1 t_ms=0 ball_x=10 ball_y=10", 0).unwrap(),
            state_observation("VPX_MCP_STATE ball_count=1 t_ms=600 ball_x=10 ball_y=10", 1)
                .unwrap(),
            state_observation("VPX_MCP_STATE ball=drained t_ms=700", 2).unwrap(),
        ];
        let summary = summarize_state_observations(&drained_without_count, 0, &calibration);
        assert_eq!(summary.ball_count, Some(0));
        assert_eq!(summary.ball, Some(serde_json::json!("drained")));
        assert!(!summary.stuck_ball.detected, "{summary:?}");

        let reinplay = vec![
            state_observation("VPX_MCP_STATE ball_count=0 t_ms=0", 0).unwrap(),
            state_observation("VPX_MCP_STATE ball=in_play t_ms=100 ball_x=20 ball_y=30", 1)
                .unwrap(),
            state_observation("VPX_MCP_STATE ball=in_play t_ms=700 ball_x=20 ball_y=30", 2)
                .unwrap(),
        ];
        let summary = summarize_state_observations(&reinplay, 0, &calibration);
        assert_eq!(summary.ball_count, Some(1));
        assert_eq!(summary.stuck_ball.samples, 2);
        assert!(summary.stuck_ball.detected, "{summary:?}");
    }

    #[test]
    fn state_observations_keep_a_rolling_tail_past_the_limit() {
        let mut window = String::new();
        for index in 0..(MAX_STATE_OBSERVATIONS * 3) {
            window.push_str(&format!(
                "VPX_MCP_STATE ball_count=1 t_ms={} ball_x={} ball_y=20 marker={}\n",
                index * 50,
                index,
                index
            ));
        }
        let (observations, truncated) = state_observations_in_window_bounded(&window, 100);
        assert!(truncated);
        assert_eq!(observations.len(), MAX_STATE_OBSERVATIONS);
        let first = observations.first().unwrap();
        assert_eq!(
            first.fields["marker"],
            serde_json::json!(MAX_STATE_OBSERVATIONS * 2)
        );
        let last = observations.last().unwrap();
        assert_eq!(
            last.fields["marker"],
            serde_json::json!(MAX_STATE_OBSERVATIONS * 3 - 1)
        );
        let calibration = ObservationCalibration::default();
        // Summarizing a full list uses its tail and reports truncation.
        let all: Vec<StateObservation> = window
            .lines()
            .enumerate()
            .filter_map(|(index, line)| state_observation(line, index as u64))
            .collect();
        assert!(all.len() > MAX_STATE_OBSERVATIONS);
        let summary = summarize_state_observations(&all, 0, &calibration);
        assert_eq!(summary.ball_count, Some(1));
        assert_eq!(summary.observation_count, MAX_STATE_OBSERVATIONS as u32);
        assert!(summary.truncated);
        let analysis_window = state_observations_in_window(&window, 100);
        assert_eq!(analysis_window.len(), MAX_STATE_OBSERVATIONS);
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
    fn since_last_starts_after_the_last_marker_and_reports_it() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("vpinball.log");
        let prefix = "Runtime error on line 9, col 9: old session\nStarting script\nold noise\nStarting script\n";
        let body = "Runtime error on line 1, col 0: Wrong number of arguments or invalid property assignment: 'SolAutoPlunger'\nSpike 3: node: 12 34\nSpike 3: nvram: power down\nplain noise\n";
        std::fs::write(&path, format!("{prefix}{body}"))?;
        let report = read(&Options {
            file: Some(path.clone()),
            since_last: Some("Starting script".into()),
            ..Default::default()
        })?;
        assert_eq!(report.marker_found, Some(true));
        assert_eq!(report.since_last.as_deref(), Some("Starting script"));
        assert_eq!(report.from_offset, 0);
        assert_eq!(report.window_start, prefix.len() as u64);
        assert_eq!(report.total_lines, 4);
        assert_eq!(
            report.lines[0].text,
            "Runtime error on line 1, col 0: Wrong number of arguments or invalid property assignment: 'SolAutoPlunger'"
        );
        let script_errors: Vec<&KeyLine> = report
            .key_lines
            .iter()
            .filter(|line| line.kind == "script-error")
            .collect();
        assert_eq!(script_errors.len(), 1);
        assert_eq!(script_errors[0].line_number, Some(1));
        assert_eq!(script_errors[0].column, Some(0));
        assert!(
            report
                .key_lines
                .iter()
                .any(|line| line.kind == "node-frame")
        );
        assert!(report.key_lines.iter().any(|line| line.kind == "nvram"));

        // A missing marker falls back to the file start and says so.
        let missing = read(&Options {
            file: Some(path),
            since_last: Some("never appears".into()),
            ..Default::default()
        })?;
        assert_eq!(missing.marker_found, Some(false));
        assert_eq!(missing.window_start, 0);
        assert_eq!(missing.total_lines, 8);
        Ok(())
    }

    #[test]
    fn since_last_handles_eof_markers_and_the_search_boundary() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("vpinball.log");

        // Last marker on an unterminated final line: the window starts at EOF.
        let text = "old line\nStarting script\nbody line\nStarting script";
        std::fs::write(&path, text)?;
        let report = read(&Options {
            file: Some(path.clone()),
            since_last: Some("Starting script".into()),
            ..Default::default()
        })?;
        assert_eq!(report.marker_found, Some(true));
        assert_eq!(report.window_start, text.len() as u64);
        assert_eq!(report.total_lines, 0);

        let only = "old\nStarting script";
        std::fs::write(&path, only)?;
        let report = read(&Options {
            file: Some(path.clone()),
            since_last: Some("Starting script".into()),
            ..Default::default()
        })?;
        assert_eq!(report.marker_found, Some(true));
        assert_eq!(report.window_start, only.len() as u64);
        assert_eq!(report.total_lines, 0);

        // CRLF and multi-byte content after a terminated marker.
        let crlf = "old\r\nStarting script\r\nbody caf\u{e9}\r\n";
        std::fs::write(&path, crlf)?;
        let report = read(&Options {
            file: Some(path.clone()),
            since_last: Some("Starting script".into()),
            ..Default::default()
        })?;
        assert_eq!(report.marker_found, Some(true));
        assert_eq!(report.total_lines, 1);
        assert_eq!(report.lines[0].text, "body caf\u{e9}");

        // A marker line crossing the last-8-MiB search boundary is still found.
        let total = MAX_READ_BYTES as usize + 100;
        let marker = "Starting script\n";
        let prefix_len = 95usize;
        let mut bytes = vec![b'a'; prefix_len];
        bytes.extend_from_slice(marker.as_bytes());
        bytes.extend_from_slice(b"body\n");
        while bytes.len() < total {
            bytes.push(b'b');
        }
        let expected_start = (prefix_len + marker.len()) as u64;
        std::fs::write(&path, &bytes)?;
        let report = read(&Options {
            file: Some(path),
            since_last: Some("Starting script".into()),
            ..Default::default()
        })?;
        assert_eq!(report.marker_found, Some(true));
        assert_eq!(report.window_start, expected_start);
        assert_eq!(report.total_lines, 1);
        Ok(())
    }

    #[test]
    fn the_filter_length_and_marker_are_bounded() {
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
        for marker in [
            String::new(),
            "x".repeat(MAX_MARKER_LEN + 1),
            "line one\nline two".into(),
        ] {
            let options = Options {
                since_last: Some(marker),
                ..Default::default()
            };
            assert!(compile_filter(&options).is_err());
        }
        let options = Options {
            since_last: Some("Starting script".into()),
            ..Default::default()
        };
        assert!(compile_filter(&options).is_ok());
    }
}
