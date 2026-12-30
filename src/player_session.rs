//! Opt-in player session worker (R1 of the conversion workflow).
//!
//! CLI only and never an MCP tool. The session launches `<player> -Play <table>`,
//! resolves the player window by pid, runs `wait_log` / `wait_window` / `wait` /
//! `key` / `switch` / `capture` steps and writes a receipt in the shape
//! `--runtime-receipt` validates. It is opt-in through
//! `VPX_ENABLE_PLAYER_SESSION=1`, keys may only be named actions from the
//! request's own key map (no free-form scancodes) and its output is data: a
//! receipt is not a certification.
//!
//! WW-14 observation hooks: an optional `self_driver` (inline VBScript snippet)
//! or `self_driver_file` (relative to the session output root) is attached to a
//! fresh working table copy under the output root as a `<copy>.vbs` sidecar
//! containing the original embedded script followed by the driver snippet. The
//! source table is never modified. The sidecar driver may emit explicit
//! `VPX_MCP_STATE <json-or-key=value>` log markers and perform
//! `Controller.Switch` injection; the session only parses marker lines and a
//! bounded `runtime_errors` summary from the log window. A `switch` step records
//! a clearly marked planned input event (`planned: true`), never an observation.
use crate::player_log::{
    FileIoFailure, RuntimeErrorSummary, STATE_MARKER, StateObservation, file_io_failure,
    runtime_errors_in_window, state_observations_in_window,
};
use crate::runtime_receipt::{
    Capture, Event, NvramEvidence, NvramSnapshot, Receipt, SelfDriverEvidence, StopEvidence,
};
use crate::visual_compare::CaptureMetadata;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Version of the request and report documents.
pub const SCHEMA_VERSION: u32 = 1;
/// Bounds on one session request.
const MAX_STEPS: usize = 256;
const MAX_CAPTURE_FRAMES: u32 = 120;
const MAX_SECONDS: u64 = 3600;
const DEFAULT_HOLD_MS: u64 = 80;
const DEFAULT_EVERY_MS: u64 = 500;
const DEFAULT_TIMEOUT_MS: u64 = 30_000;
const DEFAULT_CLOSE_WAIT_MS: u64 = 5_000;
const MAX_CLOSE_WAIT_MS: u64 = 60_000;
const MAX_NVRAM_PATH_CHARS: usize = 1024;
const MAX_ROM_CHARS: usize = 128;
/// Largest inline or file-loaded self-driver snippet.
const MAX_DRIVER_BYTES: usize = 64 * 1024;
/// Largest embedded script copied into a self-driver sidecar.
const MAX_EMBEDDED_SCRIPT_BYTES: usize = 4 * 1024 * 1024;
/// Largest `self_driver_file` relative path.
const MAX_SELF_DRIVER_PATH_CHARS: usize = 256;
/// Largest VPM/VPX switch number accepted by a `switch` step.
const MAX_SWITCH_NUMBER: i64 = 1023;
/// Largest tail of a session log window parsed for summaries and markers.
const MAX_LOG_WINDOW_BYTES: u64 = 8 * 1024 * 1024;
/// Largest absolute wait/delay step in milliseconds.
const MAX_WAIT_MS: u64 = 3_600_000;
/// Last bytes of player stdout/stderr kept for early-exit diagnostics.
const MAX_PROCESS_OUTPUT_BYTES: usize = 16 * 1024;
/// Largest NVRAM file digested; larger or special files are reported unreadable.
const MAX_NVRAM_BYTES: u64 = 64 * 1024 * 1024;
/// Lines kept for the log tail of the report.
const LOG_TAIL_LINES: usize = 40;
/// Poll interval of the wait loops.
const POLL_MS: u64 = 200;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub schema_version: u32,
    /// Scenario id reported in the runtime receipt request; derived from the
    /// table name when absent.
    #[serde(default)]
    pub id: Option<String>,
    /// Table the player opens with `-Play`.
    pub table: String,
    pub candidate_sha256: String,
    pub effective_script_sha256: String,
    pub player: Player,
    /// Named key actions to scancodes (set 1). Steps may only name these.
    #[serde(default)]
    pub keys: BTreeMap<String, u16>,
    /// Default key delivery mode: `sendinput` (default) or `postmessage`.
    #[serde(default, alias = "delivery")]
    pub key_delivery: Option<String>,
    /// NVRAM file to measure (read-only) before and after the session. When
    /// absent, `rom` (or the table script's ROM constant) resolves `<rom>.nv`
    /// under the `--doctor`-resolved NVRAM folder.
    #[serde(default, alias = "nvram_path", alias = "nvram_file")]
    pub nvram: Option<String>,
    /// ROM name used to resolve the NVRAM file when `nvram` is absent.
    #[serde(default)]
    pub rom: Option<String>,
    /// Player log file; `%APPDATA%\VPinballX\10.9\vpinball.log` when absent.
    #[serde(default)]
    pub log: Option<String>,
    /// Optional inline VBScript self-driver snippet (bounded to 64 KiB). When
    /// present, the player is launched on a fresh working copy under the
    /// output root with a `<copy>.vbs` sidecar holding the original embedded
    /// script followed by this snippet. Mutually exclusive with
    /// `self_driver_file`; the source table is never written.
    #[serde(default)]
    pub self_driver: Option<String>,
    /// Optional self-driver snippet file, relative to the session output root
    /// (for example `assets/switch-driver.vbs`). Traversal is refused and the
    /// source table directory is never used. Mutually exclusive with
    /// `self_driver`.
    #[serde(default)]
    pub self_driver_file: Option<String>,
    pub steps: Vec<Step>,
    #[serde(default)]
    pub stop: Stop,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Player {
    pub exe: String,
    pub build: u32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum KillOnExit {
    Bool(bool),
    Mode(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StopMode {
    Kill,
    Close,
    Leave,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyDelivery {
    SendInput,
    PostMessage,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stop {
    /// Hard cap on the whole session.
    #[serde(default = "default_max_seconds")]
    pub max_seconds: u64,
    /// Legacy boolean flag (default true): terminate the player when the last
    /// step has run. Kept for existing requests; `mode` takes precedence.
    #[serde(default)]
    pub kill_on_exit: Option<KillOnExit>,
    /// `kill`, `close` or `leave`. `close` posts `WM_CLOSE` to the resolved
    /// player window and waits, so the player can commit NVRAM; kill remains
    /// the fallback.
    #[serde(default)]
    pub mode: Option<String>,
    /// Milliseconds `close` waits for the player before the kill fallback.
    #[serde(default = "default_close_wait_ms", alias = "close_timeout_ms")]
    pub close_wait_ms: u64,
}

fn default_max_seconds() -> u64 {
    120
}

fn default_close_wait_ms() -> u64 {
    DEFAULT_CLOSE_WAIT_MS
}

impl Default for Stop {
    fn default() -> Self {
        Self {
            max_seconds: default_max_seconds(),
            kill_on_exit: None,
            mode: None,
            close_wait_ms: default_close_wait_ms(),
        }
    }
}

fn parse_stop_mode(text: &str) -> Option<StopMode> {
    match text.trim().to_ascii_lowercase().as_str() {
        "kill" => Some(StopMode::Kill),
        "close" => Some(StopMode::Close),
        "leave" | "none" => Some(StopMode::Leave),
        _ => None,
    }
}

fn requested_stop_mode(stop: &Stop) -> StopMode {
    if let Some(mode) = &stop.mode
        && let Some(parsed) = parse_stop_mode(mode)
    {
        return parsed;
    }
    match &stop.kill_on_exit {
        None | Some(KillOnExit::Bool(true)) => StopMode::Kill,
        Some(KillOnExit::Bool(false)) => StopMode::Leave,
        Some(KillOnExit::Mode(mode)) => parse_stop_mode(mode).unwrap_or(StopMode::Kill),
    }
}

fn parse_key_delivery(text: &str) -> Option<KeyDelivery> {
    match text.trim().to_ascii_lowercase().as_str() {
        "sendinput" => Some(KeyDelivery::SendInput),
        "postmessage" => Some(KeyDelivery::PostMessage),
        _ => None,
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub id: String,
    /// `wait_log`, `wait_window`, `key` or `capture`.
    pub kind: String,
    /// Literal text `wait_log` waits for (case-insensitive).
    #[serde(default)]
    pub pattern: Option<String>,
    /// Named action `key` sends; must exist in the request's `keys` map.
    #[serde(default)]
    pub name: Option<String>,
    /// Window `capture` copies: playfield, scoreview, lcd, dmd or desktop.
    #[serde(default)]
    pub window: Option<String>,
    /// How long a `key` press is held.
    #[serde(default)]
    pub hold_ms: Option<u64>,
    /// Key delivery for this step: `sendinput` or `postmessage`. Overrides the
    /// request-level `key_delivery`; only valid on key steps.
    #[serde(default, alias = "key_delivery")]
    pub delivery: Option<String>,
    /// Frames a `capture` step takes.
    #[serde(default)]
    pub frames: Option<u32>,
    /// Delay between two capture frames.
    #[serde(default)]
    pub every_ms: Option<u64>,
    /// Output folder of a `capture` step, relative to the output root.
    #[serde(default)]
    pub out: Option<String>,
    /// Output image format of a `capture` step: `png` (default) or `jpeg`.
    #[serde(default)]
    pub format: Option<String>,
    /// Downscale a `capture` step so its width does not exceed this value.
    #[serde(default)]
    pub max_width: Option<u32>,
    /// Milliseconds a `wait` step delays without producing captures.
    #[serde(default)]
    pub ms: Option<u64>,
    /// Deadline of a `wait_log` or `wait_window` step.
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    /// Capture metadata the screenshot comparison expects; null when absent.
    #[serde(default)]
    pub metadata: Option<CaptureMetadata>,
    /// Switch number a `switch` step plans (0-1023). The planned event is
    /// recorded as an input; actual `Controller.Switch` injection is performed
    /// by the attached self-driver sidecar, not by external input.
    #[serde(default)]
    pub number: Option<i64>,
    /// Planned switch state of a `switch` step (default `true`).
    #[serde(default)]
    pub state: Option<bool>,
}

/// Key information recorded for a `key` step.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct KeyStepInfo {
    pub name: String,
    pub scancode: u16,
    /// `sendinput` or `postmessage`.
    pub delivery: String,
}

/// Switch information recorded for a planned `switch` step.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SwitchStepInfo {
    pub number: u32,
    pub state: bool,
    /// Always true: a `switch` step records a planned input event, not an
    /// observation of table state. State observations come only from explicit
    /// `VPX_MCP_STATE` marker lines.
    pub planned: bool,
    /// True when a self-driver sidecar was attached for this session.
    pub self_driver_attached: bool,
}

/// Result of one step.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct StepResult {
    pub id: String,
    pub kind: String,
    pub ok: bool,
    /// Milliseconds from the start of the session.
    pub t_ms: u64,
    /// What happened, for example `matched 'acdr_087h'` or a timeout.
    pub detail: String,
    /// Byte offset of the matched log line (wait_log).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_offset: Option<u64>,
    /// Matched log line text (wait_log).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_line: Option<String>,
    /// True when the matched log line was consumed by advancing the cursor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_consumed: Option<bool>,
    /// Key name, scancode and delivery for a key step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<KeyStepInfo>,
    /// Requested delay in milliseconds for a wait step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_ms: Option<u64>,
    /// Switch number/state/planned flags for a `switch` step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switch: Option<SwitchStepInfo>,
}

/// Who the session launched.
#[derive(Debug, Serialize)]
pub struct PlayerRun {
    pub exe: String,
    pub build: u32,
    pub pid: Option<u32>,
}

/// Result of one session.
#[derive(Debug, Serialize)]
pub struct SessionReport {
    pub schema_version: u32,
    pub platform: &'static str,
    /// Table value exactly as supplied in the request.
    pub table: String,
    /// Table path resolved by the shared table-path rule before launch.
    pub resolved_table: String,
    /// Actual command line used to launch the player.
    pub command_line: String,
    /// Working directory the player was launched in.
    pub working_directory: Option<String>,
    pub player: PlayerRun,
    /// `completed`, `timeout` or `crash`.
    pub result: String,
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
    pub steps: Vec<StepResult>,
    /// Last lines of the player log from the session's window.
    pub log_tail: Vec<String>,
    /// Last lines of the player's own stdout and stderr.
    pub stdout_tail: Vec<String>,
    pub stderr_tail: Vec<String>,
    /// Table-side script file I/O failures parsed from the session log window.
    pub script_file_io_failures: Vec<FileIoFailure>,
    /// Bounded script/runtime error summaries parsed from the session log
    /// window (script/compile errors with line/column and missing timer/object
    /// messages such as `This table has no timer named ...`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runtime_errors: Vec<RuntimeErrorSummary>,
    /// Explicit `VPX_MCP_STATE` marker lines observed in the session log
    /// window. Data only: no state is inferred beyond the marker fields.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub state_observations: Vec<StateObservation>,
    /// Working copy, sidecar script and digests when a self-driver was attached.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub self_driver: Option<SelfDriverEvidence>,
    /// Captures taken during the session, with basis, rect, size and digest.
    pub captures: Vec<Capture>,
    /// Which stop path the session took (`kill`, `close` or `leave` requested,
    /// and what actually happened).
    pub stop: StopEvidence,
    /// NVRAM size and SHA-256 before and after the session, as data.
    pub nvram: NvramEvidence,
    /// The receipt in the shape `--runtime-receipt` validates.
    pub receipt: Receipt,
    pub notes: Vec<String>,
    /// Always false: a session receipt is data, not a certification.
    pub runtime_tested: bool,
}

fn platform() -> &'static str {
    if cfg!(windows) { "windows" } else { "other" }
}

/// Copy-ready default key map (PC set-1 scancodes): coin = key 5, start = key 1,
/// flippers = Left/Right Shift, plunger = Space. A player with custom key
/// bindings should replace these values with the scancodes it actually uses.
pub fn default_keymap() -> BTreeMap<String, u16> {
    BTreeMap::from([
        ("insert_coin".to_string(), 0x06),
        ("start".to_string(), 0x02),
        ("flipper_left".to_string(), 0x2A),
        ("flipper_right".to_string(), 0x36),
        ("plunger".to_string(), 0x39),
    ])
}

/// JSON text printed by `--keymap-example` / `--print-default-keymap`.
pub fn keymap_example_json() -> String {
    let map = default_keymap();
    let actions: Vec<&str> = map.keys().map(String::as_str).collect();
    let value = serde_json::json!({
        "keys": map,
        "actions": actions,
        "actions_template": actions,
        "note": "PC set-1 scancodes for the default key layout (coin=5 key, start=1 key, flippers=Left/Right Shift, plunger=Space). Replace values with the scancodes from the player's key configuration. Each key step must name an action from this map."
    });
    serde_json::to_string_pretty(&value).unwrap_or_default()
}

fn is_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn valid_self_driver_path(input: &str) -> bool {
    let trimmed = input.trim();
    !trimmed.is_empty()
        && trimmed.chars().count() <= MAX_SELF_DRIVER_PATH_CHARS
        && !trimmed.contains('\0')
        && !trimmed.starts_with(['/', '\\'])
        && trimmed
            .split(['/', '\\'])
            .all(|part| !part.is_empty() && part != "." && part != ".." && !part.contains(':'))
}

/// Validates a request before anything is launched.
fn validate(request: &Request) -> Result<()> {
    if request.schema_version != SCHEMA_VERSION {
        bail!("schema_version must be {SCHEMA_VERSION}");
    }
    if !is_sha256(&request.candidate_sha256) {
        bail!("candidate_sha256 must be a lowercase SHA-256");
    }
    if !is_sha256(&request.effective_script_sha256) {
        bail!("effective_script_sha256 must be a lowercase SHA-256");
    }
    if request.player.build < crate::runtime_receipt::MINIMUM_PLAYER_BUILD {
        bail!(
            "player build {} is below the minimum supported 10.9 build {}",
            request.player.build,
            crate::runtime_receipt::MINIMUM_PLAYER_BUILD
        );
    }
    if request.table.trim().is_empty() {
        bail!("table must name the table the player opens");
    }
    if request.steps.len() > MAX_STEPS {
        bail!("request exceeds the {MAX_STEPS}-step limit");
    }
    if request.stop.max_seconds == 0 || request.stop.max_seconds > MAX_SECONDS {
        bail!("stop.max_seconds must be between 1 and {MAX_SECONDS}");
    }
    if let Some(mode) = &request.stop.mode
        && parse_stop_mode(mode).is_none()
    {
        bail!("stop.mode must be kill, close or leave");
    }
    if let Some(KillOnExit::Mode(mode)) = &request.stop.kill_on_exit
        && parse_stop_mode(mode).is_none()
    {
        bail!("stop.kill_on_exit must be a boolean or kill, close or leave");
    }
    if request.stop.close_wait_ms == 0 || request.stop.close_wait_ms > MAX_CLOSE_WAIT_MS {
        bail!("stop.close_wait_ms must be between 1 and {MAX_CLOSE_WAIT_MS}");
    }
    if let Some(delivery) = &request.key_delivery
        && parse_key_delivery(delivery).is_none()
    {
        bail!("key_delivery must be sendinput or postmessage");
    }
    if let Some(nvram) = &request.nvram
        && (nvram.trim().is_empty()
            || nvram.chars().count() > MAX_NVRAM_PATH_CHARS
            || nvram.contains('\0'))
    {
        bail!("nvram must be a path of 1-{MAX_NVRAM_PATH_CHARS} characters");
    }
    if let Some(rom) = &request.rom {
        let valid = !rom.is_empty()
            && rom.chars().count() <= MAX_ROM_CHARS
            && rom
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.'))
            && !rom.contains("..");
        if !valid {
            bail!("rom must be 1-{MAX_ROM_CHARS} characters of a plain ROM name");
        }
    }
    if request.self_driver.is_some() && request.self_driver_file.is_some() {
        bail!("self_driver and self_driver_file cannot be combined");
    }
    if let Some(driver) = &request.self_driver {
        if driver.trim().is_empty() {
            bail!("self_driver must contain a VBScript snippet");
        }
        if driver.len() > MAX_DRIVER_BYTES {
            bail!("self_driver exceeds the {MAX_DRIVER_BYTES}-byte limit");
        }
        if driver.contains('\0') {
            bail!("self_driver must not contain NUL bytes");
        }
    }
    if let Some(file) = &request.self_driver_file
        && !valid_self_driver_path(file)
    {
        bail!(
            "self_driver_file must be a relative path under the session output root (for example assets/driver.vbs), 1-{MAX_SELF_DRIVER_PATH_CHARS} characters with no parent traversal"
        );
    }
    for (name, scancode) in &request.keys {
        if *scancode == 0 || *scancode > 0xFF {
            bail!("key '{name}' scancode must be between 1 and 255 (a set-1 scancode)");
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    for step in &request.steps {
        if step.id.trim().is_empty() || step.id.chars().count() > 128 {
            bail!("a step needs an id of 1–128 characters");
        }
        if !seen.insert(step.id.as_str()) {
            bail!("duplicate step id '{}'", step.id);
        }
        if let Some(delivery) = &step.delivery {
            if parse_key_delivery(delivery).is_none() {
                bail!(
                    "key step '{}' delivery must be sendinput or postmessage",
                    step.id
                );
            }
            if step.kind != "key" {
                bail!("step '{}' delivery is only valid on key steps", step.id);
            }
        }
        match step.kind.as_str() {
            "wait_log" => {
                let pattern = step
                    .pattern
                    .as_deref()
                    .filter(|pattern| !pattern.trim().is_empty())
                    .with_context(|| format!("wait_log step '{}' needs a pattern", step.id))?;
                if pattern.chars().count() > 256 {
                    bail!(
                        "wait_log step '{}' pattern is longer than 256 characters",
                        step.id
                    );
                }
            }
            "wait_window" => {}
            "key" => {
                let name = step
                    .name
                    .as_deref()
                    .with_context(|| format!("key step '{}' needs a name", step.id))?;
                if !request.keys.contains_key(name) {
                    bail!(
                        "key step '{}' names '{name}', which is not in the request's keys map",
                        step.id
                    );
                }
                if step.hold_ms.is_some_and(|hold| hold > 10_000) {
                    bail!("key step '{}' hold_ms must not exceed 10000", step.id);
                }
            }
            "capture" => {
                if let Some(window) = &step.window
                    && crate::window_capture::Window::parse(window).is_none()
                {
                    bail!(
                        "capture step '{}' names window '{window}'; expected playfield, scoreview, lcd, dmd or desktop",
                        step.id
                    );
                }
                if step.window.is_none() {
                    bail!("capture step '{}' needs a window", step.id);
                }
                let out = step
                    .out
                    .as_deref()
                    .filter(|out| !out.trim().is_empty())
                    .with_context(|| format!("capture step '{}' needs an out folder", step.id))?;
                if out
                    .split(['/', '\\'])
                    .any(|part| part == ".." || part == ":")
                    || out.contains(':')
                    || out.chars().count() > 128
                {
                    bail!(
                        "capture step '{}' out must be a plain relative folder name",
                        step.id
                    );
                }
                let frames = step.frames.unwrap_or(1);
                if frames == 0 || frames > MAX_CAPTURE_FRAMES {
                    bail!(
                        "capture step '{}' frames must be between 1 and {MAX_CAPTURE_FRAMES}",
                        step.id
                    );
                }
                if let Some(format) = &step.format
                    && crate::window_capture::CaptureFormat::parse(format).is_none()
                {
                    bail!("capture step '{}' format must be png or jpeg", step.id);
                }
                if let Some(max_width) = step.max_width
                    && !(1..=16_384).contains(&max_width)
                {
                    bail!(
                        "capture step '{}' max_width must be between 1 and 16384",
                        step.id
                    );
                }
            }
            "wait" => {
                let ms = step
                    .ms
                    .with_context(|| format!("wait step '{}' needs ms", step.id))?;
                if ms == 0 || ms > MAX_WAIT_MS {
                    bail!(
                        "wait step '{}' ms must be between 1 and {MAX_WAIT_MS}",
                        step.id
                    );
                }
            }
            "switch" => {
                let number = step
                    .number
                    .with_context(|| format!("switch step '{}' needs a number", step.id))?;
                if !(0..=MAX_SWITCH_NUMBER).contains(&number) {
                    bail!(
                        "switch step '{}' number must be between 0 and {MAX_SWITCH_NUMBER}",
                        step.id
                    );
                }
            }
            other => bail!("unsupported step kind '{other}'"),
        }
    }
    Ok(())
}

/// Reads the session log window starting at `from`, bounded to the last
/// `MAX_LOG_WINDOW_BYTES` and dropping an incomplete first line when the
/// window was truncated. Returns the decoded text and its starting offset.
fn log_window_text(path: &Path, from: u64) -> (String, u64) {
    let Ok(mut file) = std::fs::File::open(path) else {
        return (String::new(), from);
    };
    let len = file.metadata().map(|meta| meta.len()).unwrap_or(0);
    if len <= from {
        return (String::new(), from);
    }
    let mut start = from.max(len.saturating_sub(MAX_LOG_WINDOW_BYTES));
    if file.seek(SeekFrom::Start(start)).is_err() {
        return (String::new(), start);
    }
    let mut bytes = Vec::new();
    let _ = (&mut file)
        .take(MAX_LOG_WINDOW_BYTES)
        .read_to_end(&mut bytes);
    if start > from
        && let Some(position) = bytes.iter().position(|byte| *byte == b'\n')
    {
        bytes.drain(..=position);
        start = start.saturating_add(position as u64 + 1);
    }
    (String::from_utf8_lossy(&bytes).into_owned(), start)
}

/// Last non-empty lines of a log window.
fn tail_lines(text: &str, max_lines: usize) -> Vec<String> {
    let mut lines: Vec<String> = text
        .lines()
        .map(|line| line.trim_end_matches('\r').to_string())
        .filter(|line| !line.is_empty())
        .collect();
    if lines.len() > max_lines {
        lines.drain(..lines.len() - max_lines);
    }
    lines
}

/// Runs one `capture` step and returns the captures, geometry metadata and notes.
fn capture_step(
    step: &Step,
    table: &Path,
    pid: u32,
    out_root: &Path,
) -> (Outcome, Vec<Capture>, Vec<String>) {
    let window = crate::window_capture::Window::parse(step.window.as_deref().unwrap_or("desktop"))
        .unwrap_or(crate::window_capture::Window::Desktop);
    let frames = step.frames.unwrap_or(1);
    let every = Duration::from_millis(step.every_ms.unwrap_or(DEFAULT_EVERY_MS).min(60_000));
    let folder = step.out.clone().unwrap_or_else(|| step.id.clone());
    let format = step
        .format
        .as_deref()
        .and_then(crate::window_capture::CaptureFormat::parse)
        .unwrap_or(crate::window_capture::CaptureFormat::Png);
    let mut captures = Vec::new();
    let mut notes = Vec::new();
    let mut last_detail = String::new();
    for index in 0..frames {
        let file = format!("{folder}/{}-{index:02}.{}", step.id, format.extension());
        let options = crate::window_capture::Options {
            window,
            table: Some(table.to_path_buf()),
            pid: Some(pid),
            rect: None,
            out: out_root.join(&file),
            metadata: step.metadata.clone(),
            json: None,
            format,
            max_width: step.max_width,
        };
        match crate::window_capture::capture(&options) {
            Ok(report) => {
                for note in &report.notes {
                    if !notes.contains(note) {
                        notes.push(note.clone());
                    }
                }
                last_detail = format!(
                    "basis={} rect={},{},{},{} {}x{} {}B format={}",
                    report.basis,
                    report.rect[0],
                    report.rect[1],
                    report.rect[2],
                    report.rect[3],
                    report.width,
                    report.height,
                    report.bytes,
                    report.format
                );
                captures.push(Capture {
                    file: file.clone(),
                    window: window.name().to_string(),
                    step: step.id.clone(),
                    sha256: report.sha256,
                    basis: Some(report.basis.to_string()),
                    rect: Some(report.rect),
                    width: Some(report.width),
                    height: Some(report.height),
                    bytes: Some(report.bytes),
                    format: Some(report.format.clone()),
                    metadata: step
                        .metadata
                        .as_ref()
                        .and_then(|metadata| serde_json::to_value(metadata).ok()),
                });
            }
            Err(error) => {
                return (
                    Outcome::failed(format!("capture {file} failed: {error:#}")),
                    captures,
                    notes,
                );
            }
        }
        if index + 1 < frames {
            std::thread::sleep(every);
        }
    }
    (
        Outcome::ok(format!(
            "captured {frames} frame(s) of {} into {folder} ({last_detail})",
            window.name()
        )),
        captures,
        notes,
    )
}

/// What one step did.
struct Outcome {
    ok: bool,
    detail: String,
    timed_out: bool,
    /// The player process ended while the step was waiting.
    player_gone: bool,
    log_offset: Option<u64>,
    log_line: Option<String>,
    log_consumed: Option<bool>,
}

impl Outcome {
    fn ok(detail: String) -> Self {
        Self {
            ok: true,
            detail,
            timed_out: false,
            player_gone: false,
            log_offset: None,
            log_line: None,
            log_consumed: None,
        }
    }

    fn failed(detail: String) -> Self {
        Self {
            ok: false,
            detail,
            timed_out: false,
            player_gone: false,
            log_offset: None,
            log_line: None,
            log_consumed: None,
        }
    }

    fn timeout(detail: String) -> Self {
        Self {
            ok: false,
            detail,
            timed_out: true,
            player_gone: false,
            log_offset: None,
            log_line: None,
            log_consumed: None,
        }
    }

    fn gone(detail: String) -> Self {
        Self {
            ok: false,
            detail,
            timed_out: false,
            player_gone: true,
            log_offset: None,
            log_line: None,
            log_consumed: None,
        }
    }

    fn with_log(mut self, offset: u64, line: String, consumed: bool) -> Self {
        self.log_offset = Some(offset);
        self.log_line = Some(line);
        self.log_consumed = Some(consumed);
        self
    }
}

fn elapsed(start: Instant) -> u64 {
    start.elapsed().as_millis() as u64
}

/// One matched log line and the cursor position after consuming it.
struct LogMatch {
    offset: u64,
    line: String,
    next_offset: u64,
}

/// Finds the earliest occurrence of the ASCII-lowercase needle at or after
/// `from`, consuming the complete matched line. Returns the line start offset,
/// the line text and the next offset (after the line ending when present).
fn find_log_match(path: &Path, from: u64, needle: &str) -> Option<LogMatch> {
    let bytes = std::fs::read(path).ok()?;
    let start = usize::try_from(from).unwrap_or(0).min(bytes.len());
    if start >= bytes.len() || needle.is_empty() {
        return None;
    }
    let slice = &bytes[start..];
    let lowered: Vec<u8> = slice.iter().map(|byte| byte.to_ascii_lowercase()).collect();
    let wanted: Vec<u8> = needle
        .as_bytes()
        .iter()
        .map(|byte| byte.to_ascii_lowercase())
        .collect();
    let found = lowered
        .windows(wanted.len())
        .position(|window| window == wanted.as_slice())?;
    let line_start = slice[..found]
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |index| index + 1);
    let line_end = slice[found..]
        .iter()
        .position(|byte| *byte == b'\n')
        .map_or(slice.len(), |index| found + index + 1);
    let mut text_end = line_end;
    if text_end > line_start && slice[text_end - 1] == b'\n' {
        text_end -= 1;
    }
    if text_end > line_start && slice[text_end - 1] == b'\r' {
        text_end -= 1;
    }
    let line = String::from_utf8_lossy(&slice[line_start..text_end])
        .chars()
        .take(2048)
        .collect();
    Some(LogMatch {
        offset: from + line_start as u64,
        line,
        next_offset: from + line_end as u64,
    })
}

fn wait_log(
    path: &Path,
    cursor: &mut u64,
    pattern: &str,
    timeout: Duration,
    child: &mut Child,
) -> Outcome {
    let needle = pattern.to_ascii_lowercase();
    let step_start = Instant::now();
    loop {
        let size = std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
        if size < *cursor {
            *cursor = 0;
        }
        if let Some(found) = find_log_match(path, *cursor, &needle) {
            *cursor = found.next_offset;
            let detail = format!(
                "log matched '{pattern}' at offset {} (consumed): {}",
                found.offset, found.line
            );
            return Outcome::ok(detail).with_log(found.offset, found.line, true);
        }
        if let Ok(Some(status)) = child.try_wait() {
            return Outcome::gone(format!(
                "player exited with {} before the log matched '{pattern}'",
                status
                    .code()
                    .map_or_else(|| "no code".to_string(), |c| c.to_string())
            ));
        }
        if step_start.elapsed() >= timeout {
            return Outcome::timeout(format!("timeout waiting for '{pattern}' in the player log"));
        }
        std::thread::sleep(Duration::from_millis(POLL_MS));
    }
}

/// Fixed delay without captures or fake key input. Polls the player process so
/// an early exit is reported instead of waiting out the full delay.
fn wait_delay(ms: u64, child: &mut Child) -> Outcome {
    let until = Instant::now() + Duration::from_millis(ms);
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            return Outcome::gone(format!(
                "player exited with {} during a {ms} ms wait step",
                status
                    .code()
                    .map_or_else(|| "no code".to_string(), |c| c.to_string())
            ));
        }
        let now = Instant::now();
        if now >= until {
            return Outcome::ok(format!("waited {ms} ms"));
        }
        let remaining = until.saturating_duration_since(now);
        std::thread::sleep(remaining.min(Duration::from_millis(50)));
    }
}

fn wait_window(pid: u32, timeout: Duration, child: &mut Child) -> Outcome {
    let step_start = Instant::now();
    loop {
        if let Some(window) = crate::win32::find_window(pid) {
            let focused = crate::win32::focus_window(window.handle);
            return Outcome::ok(format!(
                "window '{}' at {},{}–{},{} ({})",
                window.title,
                window.rect[0],
                window.rect[1],
                window.rect[2],
                window.rect[3],
                if focused { "focused" } else { "not focused" }
            ));
        }
        if let Ok(Some(status)) = child.try_wait() {
            return Outcome::gone(format!(
                "player exited with {} before a window appeared",
                status
                    .code()
                    .map_or_else(|| "no code".to_string(), |c| c.to_string())
            ));
        }
        if step_start.elapsed() >= timeout {
            return Outcome::timeout("timeout waiting for a player window".to_string());
        }
        std::thread::sleep(Duration::from_millis(POLL_MS));
    }
}

fn send_key(pid: u32, name: &str, scancode: u16, hold_ms: u64, delivery: KeyDelivery) -> Outcome {
    match delivery {
        KeyDelivery::SendInput => {
            let mut detail = format!(
                "delivery sendinput: sent {name} (scancode {scancode:#04x}) for {hold_ms} ms"
            );
            match crate::win32::find_window(pid) {
                Some(window) => {
                    if crate::win32::focus_window(window.handle) {
                        detail.push_str(" to the player window");
                    } else {
                        detail.push_str(
                            " to the foreground window; the player window could not be focused",
                        );
                    }
                }
                None => detail
                    .push_str(" to the foreground window; no player window was found for the pid"),
            }
            if let Err(error) = crate::win32::send_scancode(scancode, false) {
                return Outcome::failed(format!("{error:#}"));
            }
            std::thread::sleep(Duration::from_millis(hold_ms));
            if let Err(error) = crate::win32::send_scancode(scancode, true) {
                return Outcome::failed(format!("{error:#}"));
            }
            Outcome::ok(format!(
                "{detail}; SendInput does not guarantee the player is foreground"
            ))
        }
        KeyDelivery::PostMessage => {
            let Some(window) = crate::win32::find_window(pid) else {
                return Outcome::failed(format!(
                    "postmessage key delivery for {name} (scancode {scancode:#04x}) needs the player window, but no visible window was found for pid {pid}"
                ));
            };
            if let Err(error) = crate::win32::post_key_scancode(window.handle, scancode, false) {
                return Outcome::failed(format!("postmessage key delivery: {error:#}"));
            }
            std::thread::sleep(Duration::from_millis(hold_ms));
            if let Err(error) = crate::win32::post_key_scancode(window.handle, scancode, true) {
                return Outcome::failed(format!("postmessage key delivery: {error:#}"));
            }
            Outcome::ok(format!(
                "delivery postmessage: sent {name} (scancode {scancode:#04x}) for {hold_ms} ms to window '{}' with WM_KEYDOWN/WM_KEYUP; neither sendinput nor postmessage guarantees the player is foreground",
                window.title
            ))
        }
    }
}

/// Resolves the NVRAM file named by the request, or `<rom>.nv` under the
/// `--doctor`-resolved NVRAM folder. Read-only.
struct NvramTarget {
    path: Option<PathBuf>,
    source: String,
}

fn rom_from_table(table: &Path) -> Option<String> {
    if !table.is_file() {
        return None;
    }
    if let Ok((script, _)) = crate::gamedata_resilience::read_script(table)
        && let Ok(description) = crate::controller_description::describe(&script, None)
        && let Some(rom) = description.rom
    {
        return Some(rom.name);
    }
    None
}

fn resolve_nvram(request: &Request, table: &Path) -> NvramTarget {
    if let Some(explicit) = &request.nvram {
        return NvramTarget {
            path: Some(PathBuf::from(explicit)),
            source: "request".to_string(),
        };
    }
    let rom = request.rom.clone().or_else(|| rom_from_table(table));
    // `--doctor` resolves the player from `VPX_PLAYER_EXE`; the session uses
    // the same player when it is set and exists, and otherwise the player it
    // launches.
    let env_player = std::env::var_os("VPX_PLAYER_EXE")
        .map(PathBuf::from)
        .filter(|path| path.is_file());
    let player = env_player
        .clone()
        .unwrap_or_else(|| PathBuf::from(&request.player.exe));
    if let Some(rom) = rom
        && let Some((path, source)) =
            crate::conversion_environment::resolve_nvram_file(&rom, Some(&player))
    {
        return NvramTarget {
            path: Some(path),
            source: source.to_string(),
        };
    }
    NvramTarget {
        path: None,
        source: "unresolved".to_string(),
    }
}

/// Size and SHA-256 of the raw NVRAM bytes, read-only. No format is parsed or
/// claimed, so this works for PinMAME NVRAM files and VPMU `.nv` files alike.
fn nvram_snapshot(path: Option<&Path>) -> NvramSnapshot {
    let Some(path) = path else {
        return NvramSnapshot {
            exists: false,
            size: None,
            sha256: None,
        };
    };
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return NvramSnapshot {
                exists: false,
                size: None,
                sha256: None,
            };
        }
        Err(_) => {
            return NvramSnapshot {
                exists: true,
                size: Some(0),
                sha256: None,
            };
        }
    };
    if !metadata.is_file() || metadata.len() > MAX_NVRAM_BYTES {
        return NvramSnapshot {
            exists: true,
            size: Some(metadata.len()),
            sha256: None,
        };
    }
    let Ok(file) = std::fs::File::open(path) else {
        return NvramSnapshot {
            exists: true,
            size: Some(metadata.len()),
            sha256: None,
        };
    };
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut size = 0u64;
    let mut reader = file.take(MAX_NVRAM_BYTES + 1);
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                size += read as u64;
                if size > MAX_NVRAM_BYTES {
                    return NvramSnapshot {
                        exists: true,
                        size: Some(size),
                        sha256: None,
                    };
                }
                hasher.update(&buffer[..read]);
            }
            Err(_) => {
                return NvramSnapshot {
                    exists: true,
                    size: Some(size),
                    sha256: None,
                };
            }
        }
    }
    NvramSnapshot {
        exists: true,
        size: Some(size),
        sha256: Some(format!("{:x}", hasher.finalize())),
    }
}

fn nvram_evidence(
    target: &NvramTarget,
    before: &NvramSnapshot,
    after: &NvramSnapshot,
) -> NvramEvidence {
    let changed = before != after;
    let unreadable =
        (before.exists && before.sha256.is_none()) || (after.exists && after.sha256.is_none());
    let state = if target.path.is_none() {
        "unresolved"
    } else if unreadable {
        "unreadable"
    } else {
        match (before.exists, after.exists) {
            (false, false) => "missing",
            (false, true) => "created",
            (true, false) => "removed",
            (true, true) if changed => "changed",
            (true, true) => "unchanged",
        }
    };
    NvramEvidence {
        path: target.path.as_ref().map(|path| path.display().to_string()),
        source: target.source.clone(),
        before: before.clone(),
        after: after.clone(),
        changed,
        state: state.to_string(),
    }
}

fn classify_result(
    timed_out: bool,
    player_gone: bool,
    exited_by_itself: bool,
    stop: &StopEvidence,
    exit_code: Option<i32>,
) -> &'static str {
    if timed_out {
        return "timeout";
    }
    let graceful_close = stop.path == "closed";
    let nonzero_exit = exit_code.is_some_and(|code| code != 0);
    if player_gone || ((exited_by_itself || graceful_close) && nonzero_exit) {
        "crash"
    } else {
        "completed"
    }
}

fn wait_for_exit(child: &mut Child, timeout: Duration, exit_code: &mut Option<i32>) -> bool {
    let wait_until = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                *exit_code = status.code();
                return true;
            }
            Ok(None) => {}
            Err(_) => {}
        }
        if Instant::now() >= wait_until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Worst-case milliseconds one step may take, from its own declared times.
fn step_budget(step: &Step) -> u64 {
    match step.kind.as_str() {
        "wait_log" | "wait_window" => step.timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS),
        "key" => step.hold_ms.unwrap_or(DEFAULT_HOLD_MS),
        "wait" => step.ms.unwrap_or(0),
        "switch" => step.timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS),
        "capture" => {
            let frames = u64::from(step.frames.unwrap_or(1));
            let every = step.every_ms.unwrap_or(DEFAULT_EVERY_MS);
            frames.saturating_mul(every)
        }
        _ => 0,
    }
}

/// The scenario a runtime receipt is checked against: the steps the request
/// planned, with cumulative deadlines from the request's own times.
///
/// It is built from the request, never from what the session observed, so
/// `--runtime-receipt` still compares a plan with a run instead of confirming
/// the run against itself.
pub fn scenario(request: &Request) -> Result<crate::runtime_receipt::Scenario> {
    let id = match &request.id {
        Some(id) if !id.trim().is_empty() => id.clone(),
        _ => {
            let stem = Path::new(&request.table)
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_else(|| "table".to_string());
            format!("session:{stem}")
        }
    };
    let mut deadline_ms = 0u64;
    let mut steps = Vec::new();
    for step in &request.steps {
        deadline_ms = deadline_ms.saturating_add(step_budget(step));
        let (kind, name, value) = match step.kind.as_str() {
            "key" => ("input", step.name.clone().unwrap_or_default(), None),
            "wait_log" | "wait_window" | "wait" => ("observation", step.id.clone(), Some(1)),
            "capture" => (
                "observation",
                step.id.clone(),
                Some(i64::from(step.frames.unwrap_or(1))),
            ),
            "switch" => {
                let number = step
                    .number
                    .with_context(|| format!("switch step '{}' needs a number", step.id))?;
                let state = step.state.unwrap_or(true);
                (
                    "input",
                    format!("switch.{number}"),
                    Some(if state { 1 } else { 0 }),
                )
            }
            other => bail!("unsupported step kind '{other}'"),
        };
        steps.push(crate::runtime_receipt::Step {
            id: step.id.clone(),
            kind: kind.to_string(),
            name,
            value,
            deadline_ms,
        });
    }
    Ok(crate::runtime_receipt::Scenario {
        id,
        candidate_sha256: request.candidate_sha256.clone(),
        effective_script_sha256: request.effective_script_sha256.clone(),
        player_build: request.player.build,
        platform: platform().to_string(),
        steps,
    })
}

fn quote_arg(value: &str) -> String {
    if value.is_empty() || value.chars().any(char::is_whitespace) || value.contains('"') {
        format!("\"{}\"", value.replace('"', "\\\""))
    } else {
        value.to_string()
    }
}

fn command_line(exe: &Path, table: &Path) -> String {
    format!(
        "{} -Play {}",
        quote_arg(&exe.display().to_string()),
        quote_arg(&table.display().to_string())
    )
}

/// Last bytes of a child's redirected stdout/stderr file as non-empty lines.
fn read_process_tail(file: &mut std::fs::File, max_bytes: usize) -> Vec<String> {
    let len = file.metadata().map(|meta| meta.len()).unwrap_or(0);
    let start = len.saturating_sub(max_bytes as u64);
    if file.seek(SeekFrom::Start(start)).is_err() {
        return Vec::new();
    }
    let mut buffer = vec![0u8; (len - start).min(max_bytes as u64) as usize];
    let mut read = 0usize;
    while read < buffer.len() {
        match file.read(&mut buffer[read..]) {
            Ok(0) => break,
            Ok(count) => read += count,
            Err(_) => break,
        }
    }
    let text = String::from_utf8_lossy(&buffer[..read]).into_owned();
    let mut lines: Vec<String> = text
        .lines()
        .map(|line| line.trim_end_matches('\r').to_string())
        .filter(|line| !line.is_empty())
        .collect();
    if lines.len() > LOG_TAIL_LINES {
        lines.drain(..lines.len() - LOG_TAIL_LINES);
    }
    lines
}

/// Table-side script file I/O failures found in the session's log window.
fn script_io_failures_in_window(text: &str, base_offset: u64) -> Vec<FileIoFailure> {
    let mut failures = Vec::new();
    let mut offset = base_offset;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if let Some(mut failure) = file_io_failure(trimmed) {
            failure.offset = Some(offset);
            failures.push(failure);
        }
        offset = offset.saturating_add(line.len() as u64);
        if failures.len() >= 64 {
            break;
        }
    }
    failures
}

fn sha256_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn sha256_file(path: &Path) -> Result<String> {
    let mut file =
        std::fs::File::open(path).with_context(|| format!("Cannot open {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .with_context(|| format!("Cannot read {}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn driver_stem(table: &Path) -> String {
    let raw = table
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("table");
    let mut stem: String = raw
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-') {
                ch
            } else {
                '_'
            }
        })
        .take(48)
        .collect();
    if stem.is_empty() {
        stem.push_str("table");
    }
    stem
}

fn write_fresh_bytes(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(bytes)
}

/// A prepared working table copy and its sidecar driver script.
struct PreparedSelfDriver {
    launch_table: PathBuf,
    evidence: SelfDriverEvidence,
    notes: Vec<String>,
}

/// Prepares a fresh working copy of `table` under `out_root/self-driver/`
/// with a `<copy>.vbs` sidecar containing the original embedded script
/// followed by the requested driver snippet. The source table is only read.
fn prepare_self_driver(
    request: &Request,
    table: &Path,
    out_root: &Path,
) -> Result<Option<PreparedSelfDriver>> {
    let (mode, snippet) = match (&request.self_driver, &request.self_driver_file) {
        (None, None) => return Ok(None),
        (Some(text), None) => ("inline", text.clone()),
        (None, Some(relative)) => {
            let root = if out_root.exists() {
                dunce::canonicalize(out_root).with_context(|| {
                    format!("Cannot resolve session output root {}", out_root.display())
                })?
            } else {
                bail!(
                    "session output root {} does not exist; cannot resolve self_driver_file '{}'",
                    out_root.display(),
                    relative
                )
            };
            let path = dunce::canonicalize(root.join(relative)).with_context(|| {
                format!(
                    "self_driver_file '{}' does not exist under {}",
                    relative,
                    root.display()
                )
            })?;
            if !path.starts_with(&root) {
                bail!("self_driver_file '{relative}' escapes the session output root");
            }
            let metadata = std::fs::metadata(&path)
                .with_context(|| format!("Cannot inspect self_driver_file '{relative}'"))?;
            if !metadata.is_file() {
                bail!("self_driver_file '{relative}' is not a regular file");
            }
            if metadata.len() > MAX_DRIVER_BYTES as u64 {
                bail!("self_driver_file '{relative}' exceeds the {MAX_DRIVER_BYTES}-byte limit");
            }
            let bytes = std::fs::read(&path)
                .with_context(|| format!("Cannot read self_driver_file '{relative}'"))?;
            let text = String::from_utf8(bytes).with_context(|| {
                format!("self_driver_file '{relative}' must be UTF-8 VBScript text")
            })?;
            ("file", text)
        }
        (Some(_), Some(_)) => bail!("self_driver and self_driver_file cannot be combined"),
    };
    if snippet.trim().is_empty() {
        bail!("self_driver must contain a VBScript snippet");
    }
    if snippet.len() > MAX_DRIVER_BYTES {
        bail!("self_driver exceeds the {MAX_DRIVER_BYTES}-byte limit");
    }
    let mut notes = Vec::new();
    let source_sidecar = table.with_extension("vbs");
    let original = if source_sidecar.is_file() {
        let metadata = std::fs::metadata(&source_sidecar).with_context(|| {
            format!(
                "Cannot inspect existing sidecar script {}",
                source_sidecar.display()
            )
        })?;
        if metadata.len() as usize > MAX_EMBEDDED_SCRIPT_BYTES {
            bail!(
                "existing sidecar script {} exceeds the {MAX_EMBEDDED_SCRIPT_BYTES}-byte self-driver sidecar limit",
                source_sidecar.display()
            );
        }
        let bytes = std::fs::read(&source_sidecar).with_context(|| {
            format!(
                "Cannot read existing sidecar script {} for the self-driver sidecar",
                source_sidecar.display()
            )
        })?;
        let text = String::from_utf8(bytes).with_context(|| {
            format!(
                "existing sidecar script {} must be UTF-8 VBScript text",
                source_sidecar.display()
            )
        })?;
        notes.push(format!(
            "self-driver used the existing sidecar script {} as the base script instead of the embedded script",
            source_sidecar.display()
        ));
        text
    } else {
        let (embedded, _) = crate::gamedata_resilience::read_script(table).with_context(|| {
            format!(
                "Cannot read the embedded script from {} for the self-driver sidecar",
                table.display()
            )
        })?;
        embedded
    };
    if original.len() > MAX_EMBEDDED_SCRIPT_BYTES {
        bail!(
            "effective script from {} exceeds the {MAX_EMBEDDED_SCRIPT_BYTES}-byte self-driver sidecar limit",
            table.display()
        );
    }
    if !out_root.exists() {
        std::fs::create_dir_all(out_root)
            .with_context(|| format!("Cannot create session output root {}", out_root.display()))?;
    }
    let root = dunce::canonicalize(out_root)
        .with_context(|| format!("Cannot resolve session output root {}", out_root.display()))?;
    let base = root.join("self-driver");
    std::fs::create_dir_all(&base)
        .with_context(|| format!("Cannot create self-driver folder {}", base.display()))?;
    let stem = driver_stem(table);
    let mut chosen = None;
    for attempt in 0..1000u32 {
        let name = if attempt == 0 {
            format!("{stem}-{}", std::process::id())
        } else {
            format!("{stem}-{}-{attempt}", std::process::id())
        };
        let candidate = base.join(name);
        match std::fs::create_dir(&candidate) {
            Ok(()) => {
                chosen = Some(candidate);
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("Cannot create {}", candidate.display()));
            }
        }
    }
    let directory = chosen.context("Cannot allocate a fresh self-driver working folder")?;
    let working_copy = directory.join(format!("{stem}.driver.vpx"));
    std::fs::copy(table, &working_copy).with_context(|| {
        format!(
            "Cannot copy {} to self-driver working copy {}",
            table.display(),
            working_copy.display()
        )
    })?;
    for extension in ["ini", "nix", "directb2s"] {
        let source = table.with_extension(extension);
        if !source.is_file() {
            continue;
        }
        let metadata = std::fs::symlink_metadata(&source)
            .with_context(|| format!("Cannot inspect table-local sidecar {}", source.display()))?;
        let is_symlink_or_reparse = metadata.file_type().is_symlink() || {
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                metadata.file_attributes() & 0x400 != 0
            }
            #[cfg(not(windows))]
            {
                false
            }
        };
        if is_symlink_or_reparse || !metadata.file_type().is_file() {
            notes.push(format!(
                "table-local sidecar {} is not a regular file (symlink or reparse point) and was not copied into the self-driver working folder",
                source.display()
            ));
            continue;
        }
        if metadata.len() > 64 * 1024 * 1024 {
            notes.push(format!(
                "table-local sidecar {} exceeds 64 MiB and was not copied into the self-driver working folder",
                source.display()
            ));
            continue;
        }
        let destination = working_copy.with_extension(extension);
        std::fs::copy(&source, &destination).with_context(|| {
            format!(
                "Cannot copy table-local sidecar {} to {}",
                source.display(),
                destination.display()
            )
        })?;
        notes.push(format!(
            "copied table-local sidecar {} into the self-driver working folder",
            source.display()
        ));
    }
    let sidecar_path = working_copy.with_extension("vbs");
    let mut sidecar = original;
    if !sidecar.ends_with('\n') {
        sidecar.push_str("\r\n");
    }
    sidecar.push_str(&snippet);
    if !sidecar.ends_with('\n') {
        sidecar.push('\n');
    }
    let sidecar_bytes = sidecar.as_bytes();
    let table_sha256 = sha256_file(&working_copy)?;
    write_fresh_bytes(&sidecar_path, sidecar_bytes).with_context(|| {
        format!(
            "Cannot write self-driver sidecar {}",
            sidecar_path.display()
        )
    })?;
    let evidence = SelfDriverEvidence {
        mode: mode.to_string(),
        working_copy: working_copy.display().to_string(),
        sidecar: sidecar_path.display().to_string(),
        driver_sha256: sha256_bytes(snippet.as_bytes()),
        driver_bytes: snippet.len() as u64,
        sidecar_sha256: sha256_bytes(sidecar_bytes),
        table_sha256,
        retained: true,
    };
    Ok(Some(PreparedSelfDriver {
        launch_table: working_copy,
        evidence,
        notes,
    }))
}

/// Runs one session. `out_root` receives the capture folders.
pub fn run(request: &Request, out_root: &Path) -> Result<SessionReport> {
    validate(request)?;
    let table = crate::cli_path::resolve_table_file(Path::new(&request.table))
        .with_context(|| format!("Cannot resolve table '{}'", request.table))?;
    let exe = PathBuf::from(&request.player.exe);
    if !exe.is_file() {
        bail!("player executable {} does not exist", exe.display());
    }
    let log_path = match &request.log {
        Some(path) => PathBuf::from(path),
        None => crate::conversion_environment::default_log_path()
            .context("APPDATA is not set; name the log file as `log` in the request")?,
    };
    let log_from = std::fs::metadata(&log_path)
        .map(|meta| meta.len())
        .unwrap_or(0);
    let mut log_cursor = log_from;
    let nvram_target = resolve_nvram(request, &table);
    let nvram_before = nvram_snapshot(nvram_target.path.as_deref());
    let prepared_driver = prepare_self_driver(request, &table, out_root)?;
    let self_driver_evidence = prepared_driver
        .as_ref()
        .map(|driver| driver.evidence.clone());
    let launch_table = prepared_driver
        .as_ref()
        .map(|driver| driver.launch_table.clone())
        .unwrap_or_else(|| table.clone());
    let has_switch_steps = request.steps.iter().any(|step| step.kind == "switch");
    let start = Instant::now();
    let deadline = start + Duration::from_secs(request.stop.max_seconds);
    let mut notes: Vec<String> = Vec::new();
    if let Some(driver) = &prepared_driver {
        notes.extend(driver.notes.iter().cloned());
    }
    if let Some(evidence) = &self_driver_evidence {
        notes.push(format!(
            "self-driver attached (mode={}, driver_sha256={}, sidecar_sha256={}, driver_bytes={}): launched working copy {} with sidecar {}; retained={}",
            evidence.mode,
            evidence.driver_sha256,
            evidence.sidecar_sha256,
            evidence.driver_bytes,
            evidence.working_copy,
            evidence.sidecar,
            evidence.retained
        ));
    }
    if has_switch_steps {
        if self_driver_evidence.is_some() {
            notes.push(
                "switch steps are planned input events; actual Controller.Switch injection depends on the attached self-driver snippet implementing it, and state_observations only come from explicit VPX_MCP_STATE marker lines".into(),
            );
        } else {
            notes.push(
                "switch steps were recorded as planned input events only; attach self_driver or self_driver_file (with a snippet that performs Controller.Switch injection) to have the sidecar driver perform it".into(),
            );
        }
    }
    let working_directory = exe.parent().map(Path::to_path_buf);
    let launch_line = command_line(&exe, &launch_table);
    let working_directory_text = working_directory
        .as_ref()
        .map(|directory| directory.display().to_string());
    let mut stdout_file =
        tempfile::tempfile().context("Cannot create player stdout capture file")?;
    let mut stderr_file =
        tempfile::tempfile().context("Cannot create player stderr capture file")?;
    let mut command = Command::new(&exe);
    command
        .arg("-Play")
        .arg(&launch_table)
        .stdin(Stdio::null())
        .stdout(Stdio::from(
            stdout_file
                .try_clone()
                .context("Cannot redirect player stdout")?,
        ))
        .stderr(Stdio::from(
            stderr_file
                .try_clone()
                .context("Cannot redirect player stderr")?,
        ));
    if let Some(directory) = &working_directory {
        command.current_dir(directory);
    }
    let mut child = command
        .spawn()
        .with_context(|| format!("Cannot launch {}", exe.display()))?;
    let pid = child.id();
    let mut step_results: Vec<StepResult> = Vec::new();
    let mut events: Vec<Event> = Vec::new();
    let mut captures: Vec<Capture> = Vec::new();
    let mut includes: Vec<String> = vec![log_path.display().to_string()];
    let mut timed_out = false;
    let mut player_gone = false;
    let mut hard_failure: Option<(String, String)> = None;
    for step in &request.steps {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            timed_out = true;
            step_results.push(StepResult {
                id: step.id.clone(),
                kind: step.kind.clone(),
                ok: false,
                t_ms: elapsed(start),
                detail: "stop.max_seconds reached".into(),
                log_offset: None,
                log_line: None,
                log_consumed: None,
                key: None,
                wait_ms: None,
                switch: None,
            });
            break;
        }
        let timeout =
            Duration::from_millis(step.timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS)).min(remaining);
        let mut recorded: Vec<Capture> = Vec::new();
        let mut key_info: Option<KeyStepInfo> = None;
        let mut switch_info: Option<SwitchStepInfo> = None;
        let outcome = match step.kind.as_str() {
            "wait_log" => wait_log(
                &log_path,
                &mut log_cursor,
                step.pattern.as_deref().unwrap_or_default(),
                timeout,
                &mut child,
            ),
            "wait_window" => wait_window(pid, timeout, &mut child),
            "wait" => {
                let requested = step.ms.unwrap_or(0);
                let remaining_ms = u64::try_from(remaining.as_millis()).unwrap_or(u64::MAX);
                let effective = requested.min(remaining_ms.max(1));
                let capped = effective < requested;
                let mut outcome = wait_delay(effective, &mut child);
                if capped && outcome.ok {
                    outcome = Outcome::timeout(format!(
                        "timeout waiting {requested} ms (stop.max_seconds reached)"
                    ));
                }
                outcome
            }
            "key" => {
                let name = step.name.as_deref().unwrap_or_default();
                let scancode = request.keys.get(name).copied().unwrap_or(0);
                let delivery = step
                    .delivery
                    .as_deref()
                    .or(request.key_delivery.as_deref())
                    .and_then(parse_key_delivery)
                    .unwrap_or(KeyDelivery::SendInput);
                key_info = Some(KeyStepInfo {
                    name: name.to_string(),
                    scancode,
                    delivery: match delivery {
                        KeyDelivery::SendInput => "sendinput",
                        KeyDelivery::PostMessage => "postmessage",
                    }
                    .to_string(),
                });
                send_key(
                    pid,
                    name,
                    scancode,
                    step.hold_ms.unwrap_or(DEFAULT_HOLD_MS),
                    delivery,
                )
            }
            "switch" => {
                let number = step.number.unwrap_or(0) as u32;
                let state = step.state.unwrap_or(true);
                switch_info = Some(SwitchStepInfo {
                    number,
                    state,
                    planned: true,
                    self_driver_attached: self_driver_evidence.is_some(),
                });
                if let Ok(Some(status)) = child.try_wait() {
                    Outcome::gone(format!(
                        "player exited with {} before planned switch {number}={state} could be recorded",
                        status
                            .code()
                            .map_or_else(|| "no code".to_string(), |c| c.to_string())
                    ))
                } else {
                    let injection = if self_driver_evidence.is_some() {
                        "the attached self-driver snippet is responsible for performing Controller.Switch injection when it implements it"
                    } else {
                        "no self-driver was attached, so no Controller.Switch injection was performed"
                    };
                    Outcome::ok(format!(
                        "planned switch {number}={state} recorded as an input event, not an observation; {injection}"
                    ))
                }
            }
            "capture" => {
                let (outcome, found, capture_notes) = capture_step(step, &table, pid, out_root);
                recorded = found;
                for note in capture_notes {
                    if !notes.contains(&note) {
                        notes.push(note);
                    }
                }
                outcome
            }
            other => Outcome::failed(format!("unsupported step kind '{other}'")),
        };
        let t_ms = elapsed(start);
        if outcome.ok {
            match step.kind.as_str() {
                "key" => events.push(Event {
                    t_ms,
                    kind: "input".into(),
                    name: step.name.clone().unwrap_or_default(),
                    value: None,
                    planned: None,
                }),
                "switch" => events.push(Event {
                    t_ms,
                    kind: "input".into(),
                    name: format!("switch.{}", step.number.unwrap_or(0)),
                    value: Some(if step.state.unwrap_or(true) { 1 } else { 0 }),
                    planned: Some(true),
                }),
                "wait_log" | "wait_window" | "wait" => events.push(Event {
                    t_ms,
                    kind: "observation".into(),
                    name: step.id.clone(),
                    value: Some(1),
                    planned: None,
                }),
                // A capture is observed as the number of frames it took, which
                // is what the planned scenario checks it against.
                "capture" => events.push(Event {
                    t_ms,
                    kind: "observation".into(),
                    name: step.id.clone(),
                    value: Some(recorded.len() as i64),
                    planned: None,
                }),
                _ => {}
            }
        }
        for capture in recorded {
            includes.push(capture.file.clone());
            captures.push(capture);
        }
        step_results.push(StepResult {
            id: step.id.clone(),
            kind: step.kind.clone(),
            ok: outcome.ok,
            t_ms,
            detail: outcome.detail.clone(),
            log_offset: outcome.log_offset,
            log_line: outcome.log_line.clone(),
            log_consumed: outcome.log_consumed,
            key: key_info,
            wait_ms: (step.kind == "wait").then_some(step.ms.unwrap_or(0)),
            switch: switch_info,
        });
        if !outcome.ok {
            timed_out |= outcome.timed_out;
            player_gone |= outcome.player_gone;
            // A step that failed for neither reason (a capture or key error) is
            // an execution failure, not an incomplete session.
            if !outcome.timed_out && !outcome.player_gone {
                hard_failure = Some((step.id.clone(), outcome.detail.clone()));
            }
            break;
        }
    }

    // Stop the player: an exit it made on its own is reported, a kill is not.
    let requested_stop = requested_stop_mode(&request.stop);
    let mut stop = StopEvidence {
        requested: match requested_stop {
            StopMode::Kill => "kill",
            StopMode::Close => "close",
            StopMode::Leave => "leave",
        }
        .to_string(),
        path: "still_running".to_string(),
        close_sent: false,
        killed: false,
        exited_by_itself: false,
        close_wait_ms: request.stop.close_wait_ms,
    };
    let mut exit_code: Option<i32> = None;
    let mut exited_by_itself = false;
    if let Ok(Some(status)) = child.try_wait() {
        exit_code = status.code();
        exited_by_itself = true;
    }
    if exited_by_itself {
        stop.exited_by_itself = true;
        stop.path = "already_exited".to_string();
    } else {
        match requested_stop {
            StopMode::Leave => {
                if wait_for_exit(&mut child, Duration::from_secs(3), &mut exit_code) {
                    exited_by_itself = true;
                    stop.exited_by_itself = true;
                    stop.path = "already_exited".to_string();
                } else {
                    notes.push("the player was still running when the session ended".into());
                    stop.path = "left_running".to_string();
                }
            }
            StopMode::Kill => {
                if child.kill().is_ok() {
                    stop.killed = true;
                }
                if wait_for_exit(&mut child, Duration::from_secs(3), &mut exit_code) {
                    stop.path = "killed".to_string();
                } else {
                    notes.push("the player was still running when the session ended".into());
                    stop.path = "still_running".to_string();
                }
            }
            StopMode::Close => {
                match crate::win32::find_window(pid) {
                    Some(window) => match crate::win32::close_window(window.handle) {
                        Ok(()) => stop.close_sent = true,
                        Err(error) => {
                            notes.push(format!("WM_CLOSE could not be sent: {error:#}"));
                        }
                    },
                    None => notes.push(
                        "no visible player window was found for the pid; WM_CLOSE could not be sent"
                            .into(),
                    ),
                }
                if stop.close_sent {
                    let waited = Duration::from_millis(request.stop.close_wait_ms);
                    if wait_for_exit(&mut child, waited, &mut exit_code) {
                        stop.path = "closed".to_string();
                        notes
                            .push("the player was closed with WM_CLOSE after the last step".into());
                    } else {
                        if child.kill().is_ok() {
                            stop.killed = true;
                        }
                        if wait_for_exit(&mut child, Duration::from_secs(3), &mut exit_code) {
                            stop.path = "closed_then_killed".to_string();
                            notes.push(format!(
                                "the player did not exit within {} ms after WM_CLOSE; it was terminated",
                                request.stop.close_wait_ms
                            ));
                        } else {
                            notes
                                .push("the player was still running when the session ended".into());
                            stop.path = "still_running".to_string();
                        }
                    }
                } else {
                    if child.kill().is_ok() {
                        stop.killed = true;
                    }
                    if wait_for_exit(&mut child, Duration::from_secs(3), &mut exit_code) {
                        stop.path = "killed".to_string();
                        notes.push(
                            "the player was terminated by the session after the last step".into(),
                        );
                    } else {
                        notes.push("the player was still running when the session ended".into());
                        stop.path = "still_running".to_string();
                    }
                }
            }
        }
    }
    let nvram_after = nvram_snapshot(nvram_target.path.as_deref());
    let nvram = nvram_evidence(&nvram_target, &nvram_before, &nvram_after);
    if nvram.state == "unresolved" {
        notes.push(
            "no NVRAM file was resolved; name `nvram` or `rom` in the request or set VPX_NVRAM_DIR / VPX_PLAYER_EXE"
                .into(),
        );
    }
    let stdout_tail = read_process_tail(&mut stdout_file, MAX_PROCESS_OUTPUT_BYTES);
    let stderr_tail = read_process_tail(&mut stderr_file, MAX_PROCESS_OUTPUT_BYTES);
    let (log_window, log_window_base) = log_window_text(&log_path, log_from);
    let io_failures = script_io_failures_in_window(&log_window, log_window_base);
    if !io_failures.is_empty() {
        let summary: Vec<String> = io_failures
            .iter()
            .take(3)
            .map(|failure| match &failure.path {
                Some(path) => format!("{} ({path})", failure.error),
                None => failure.error.clone(),
            })
            .collect();
        notes.push(format!(
            "{} script file I/O failure(s) in the session log window: {}",
            io_failures.len(),
            summary.join("; ")
        ));
    }
    let runtime_errors = runtime_errors_in_window(&log_window, log_window_base);
    if !runtime_errors.is_empty() {
        let summary: Vec<String> = runtime_errors
            .iter()
            .take(3)
            .map(|error| {
                let location = match (error.line_number, error.column) {
                    (Some(line), Some(column)) => format!(" line {line} col {column}"),
                    (Some(line), None) => format!(" line {line}"),
                    _ => String::new(),
                };
                format!("{} ({}{})", error.kind, error.text, location)
            })
            .collect();
        notes.push(format!(
            "{} runtime error(s) in the session log window: {}",
            runtime_errors.len(),
            summary.join("; ")
        ));
    }
    let state_observations = state_observations_in_window(&log_window, log_window_base);
    if !state_observations.is_empty() {
        notes.push(format!(
            "{} {} marker observation(s) parsed from the session log window",
            state_observations.len(),
            STATE_MARKER
        ));
    }
    if let Some((id, detail)) = hard_failure {
        bail!("step '{id}' failed: {detail}");
    }
    let result = classify_result(timed_out, player_gone, exited_by_itself, &stop, exit_code);
    if player_gone || result == "crash" {
        let diagnostic = format!(
            "player early exit: exit_code={exit_code:?} resolved_table={} command=`{launch_line}` working_directory={} stdout_tail={stdout_tail:?} stderr_tail={stderr_tail:?}",
            launch_table.display(),
            working_directory_text
                .as_deref()
                .unwrap_or("(current directory)")
        );
        notes.push(diagnostic.clone());
        if let Some(step) = step_results.iter_mut().rev().find(|step| !step.ok) {
            step.detail = format!("{} | {diagnostic}", step.detail);
        }
    }
    let report_captures = captures.clone();
    let receipt = Receipt {
        source: "player".to_string(),
        candidate_sha256: request.candidate_sha256.clone(),
        effective_script_sha256: request.effective_script_sha256.clone(),
        player_build: request.player.build,
        platform: platform().to_string(),
        result: result.to_string(),
        // A self-driver modifies the sidecar script and a switch step is a
        // scripted diagnostic input; both are recorded as a diagnostic replay.
        injected_diagnostics: self_driver_evidence.is_some() || has_switch_steps,
        includes,
        events,
        captures,
        stop: Some(stop.clone()),
        nvram: Some(nvram.clone()),
        runtime_errors: runtime_errors.clone(),
        state_observations: state_observations.clone(),
        self_driver: self_driver_evidence.clone(),
    };
    Ok(SessionReport {
        schema_version: SCHEMA_VERSION,
        platform: platform(),
        table: request.table.clone(),
        resolved_table: table.display().to_string(),
        command_line: launch_line,
        working_directory: working_directory_text,
        player: PlayerRun {
            exe: exe.display().to_string(),
            build: request.player.build,
            pid: Some(pid),
        },
        result: result.to_string(),
        exit_code,
        duration_ms: elapsed(start),
        steps: step_results,
        log_tail: tail_lines(&log_window, LOG_TAIL_LINES),
        stdout_tail,
        stderr_tail,
        script_file_io_failures: io_failures,
        runtime_errors,
        state_observations,
        self_driver: self_driver_evidence,
        captures: report_captures,
        stop,
        nvram,
        receipt,
        notes,
        runtime_tested: false,
    })
}

/// Set to `1` to allow a session to launch the player.
pub const OPT_IN_ENV: &str = "VPX_ENABLE_PLAYER_SESSION";

/// Entry point for `--player-session --request <session.json> [--json <fresh>]`.
pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    if args.len() == 1
        && args[0]
            .to_str()
            .is_some_and(|value| matches!(value, "--keymap-example" | "--print-default-keymap"))
    {
        println!("{}", keymap_example_json());
        return 0;
    }
    if std::env::var_os(OPT_IN_ENV).as_deref() != Some(std::ffi::OsStr::new("1")) {
        eprintln!(
            "VPX_PLAYER_SESSION_INVALID_INPUT: set {OPT_IN_ENV}=1 to allow the session to launch the player"
        );
        return 2;
    }
    let options = match parse(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_PLAYER_SESSION_INVALID_INPUT: {error:#}");
            return 2;
        }
    };
    let bytes = match std::fs::read(&options.request) {
        Ok(bytes) if bytes.len() <= 1024 * 1024 => bytes,
        Ok(_) => {
            eprintln!("VPX_PLAYER_SESSION_INVALID_INPUT: request exceeds the 1 MiB limit");
            return 2;
        }
        Err(error) => {
            eprintln!(
                "VPX_PLAYER_SESSION_INVALID_INPUT: cannot read {}: {error}",
                options.request.display()
            );
            return 2;
        }
    };
    let request: Request = match serde_json::from_slice(&bytes) {
        Ok(request) => request,
        Err(error) => {
            eprintln!("VPX_PLAYER_SESSION_INVALID_INPUT: invalid request JSON: {error}");
            return 2;
        }
    };
    if let Err(error) = validate(&request) {
        eprintln!("VPX_PLAYER_SESSION_INVALID_INPUT: {error:#}");
        return 2;
    }
    // Validate the resolved table and player before any output or launch step.
    if let Err(error) = crate::cli_path::resolve_table_file(std::path::Path::new(&request.table)) {
        eprintln!("VPX_PLAYER_SESSION_INVALID_INPUT: {error:#}");
        return 2;
    }
    let exe = PathBuf::from(&request.player.exe);
    if !exe.is_file() {
        eprintln!(
            "VPX_PLAYER_SESSION_INVALID_INPUT: player executable {} does not exist",
            exe.display()
        );
        return 2;
    }
    // Refuse existing outputs before launching the player, so a failed output
    // check cannot still change player or NVRAM state.
    if let Some(path) = &options.json
        && path.exists()
    {
        eprintln!(
            "VPX_PLAYER_SESSION_OUTPUT_ERROR: {} already exists",
            path.display()
        );
        return 4;
    }
    if let Some(path) = &options.runtime_request
        && path.exists()
    {
        eprintln!(
            "VPX_PLAYER_SESSION_OUTPUT_ERROR: {} already exists",
            path.display()
        );
        return 4;
    }
    let out_root = options
        .out_root
        .clone()
        .or_else(|| {
            options
                .json
                .as_ref()
                .and_then(|path| path.parent())
                .filter(|path| !path.as_os_str().is_empty())
                .map(Path::to_path_buf)
        })
        .unwrap_or_else(|| PathBuf::from("."));
    let report = match run(&request, &out_root) {
        Ok(report) => report,
        Err(error) => {
            let message = format!("{error:#}");
            if message.contains("does not exist")
                || message.contains("APPDATA is not set")
                || message.contains("self_driver")
                || message.contains("self-driver")
            {
                eprintln!("VPX_PLAYER_SESSION_INVALID_INPUT: {message}");
                return 2;
            }
            eprintln!("VPX_PLAYER_SESSION_EXECUTION_ERROR: {message}");
            return 4;
        }
    };
    let text = match serde_json::to_string_pretty(&report) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("VPX_PLAYER_SESSION_OUTPUT_ERROR: {error}");
            return 4;
        }
    };
    if let Some(path) = &options.json {
        if let Err(error) = write_fresh_output(path, &format!("{text}\n")) {
            eprintln!("VPX_PLAYER_SESSION_OUTPUT_ERROR: {error}");
            return 4;
        }
    }
    // `--runtime-request` writes the `{schema_version, scenario, receipt}`
    // document `--runtime-receipt` reads, so the session hands its receipt
    // over without the caller rebuilding it.
    if let Some(path) = &options.runtime_request {
        let scenario = match scenario(&request) {
            Ok(scenario) => scenario,
            Err(error) => {
                eprintln!("VPX_PLAYER_SESSION_INVALID_INPUT: {error:#}");
                return 2;
            }
        };
        let runtime = serde_json::json!({
            "schema_version": 1,
            "scenario": scenario,
            "receipt": &report.receipt,
        });
        match serde_json::to_string_pretty(&runtime) {
            Ok(text) => {
                if let Err(error) = write_fresh_output(path, &format!("{text}\n")) {
                    eprintln!("VPX_PLAYER_SESSION_OUTPUT_ERROR: {error}");
                    return 4;
                }
            }
            Err(error) => {
                eprintln!("VPX_PLAYER_SESSION_OUTPUT_ERROR: {error}");
                return 4;
            }
        }
    }
    println!("{text}");
    if report.result == "completed" { 0 } else { 3 }
}

/// Creates a fresh output file without clobbering an existing file.
fn write_fresh_output(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(text.as_bytes())
}

struct Options {
    request: PathBuf,
    json: Option<PathBuf>,
    runtime_request: Option<PathBuf>,
    out_root: Option<PathBuf>,
}

fn parse(args: Vec<std::ffi::OsString>) -> Result<Options> {
    let mut request = None;
    let mut json = None;
    let mut runtime_request = None;
    let mut out_root = None;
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
            "--request" => request = Some(PathBuf::from(next("--request")?)),
            "--json" => json = Some(PathBuf::from(next("--json")?)),
            "--runtime-request" => {
                runtime_request = Some(PathBuf::from(next("--runtime-request")?))
            }
            "--out-root" => out_root = Some(PathBuf::from(next("--out-root")?)),
            other => bail!("unknown option {other}"),
        }
    }
    Ok(Options {
        request: request.ok_or_else(|| anyhow::anyhow!("--request is required"))?,
        json,
        runtime_request,
        out_root,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn request(stop: serde_json::Value, extra: serde_json::Value) -> serde_json::Value {
        let mut value = json!({
            "schema_version": 1,
            "table": "tables/Stub.vpx",
            "candidate_sha256": "a".repeat(64),
            "effective_script_sha256": "b".repeat(64),
            "player": { "exe": "stub.exe", "build": 7328 },
            "keys": { "start": 1 },
            "log": "stub.log",
            "steps": [{ "id": "boot", "kind": "wait_window", "timeout_ms": 100 }],
            "stop": stop
        });
        if let (Some(target), Some(extra)) = (value.as_object_mut(), extra.as_object()) {
            for (key, item) in extra {
                target.insert(key.clone(), item.clone());
            }
        }
        value
    }

    fn parsed(value: serde_json::Value) -> Result<Request> {
        Ok(serde_json::from_value(value)?)
    }

    #[test]
    fn stop_modes_keep_legacy_requests_and_validate_bounded_values() {
        let legacy = parsed(request(
            json!({ "max_seconds": 30, "kill_on_exit": true }),
            json!({}),
        ))
        .unwrap();
        validate(&legacy).unwrap();
        assert_eq!(requested_stop_mode(&legacy.stop), StopMode::Kill);

        let leave = parsed(request(json!({ "kill_on_exit": false }), json!({}))).unwrap();
        validate(&leave).unwrap();
        assert_eq!(requested_stop_mode(&leave.stop), StopMode::Leave);

        let close = parsed(request(
            json!({ "mode": "close", "close_wait_ms": 250 }),
            json!({}),
        ))
        .unwrap();
        validate(&close).unwrap();
        assert_eq!(requested_stop_mode(&close.stop), StopMode::Close);

        let close_wins = parsed(request(
            json!({ "mode": "close", "kill_on_exit": true }),
            json!({}),
        ))
        .unwrap();
        validate(&close_wins).unwrap();
        assert_eq!(requested_stop_mode(&close_wins.stop), StopMode::Close);

        let string_mode = parsed(request(json!({ "kill_on_exit": "leave" }), json!({}))).unwrap();
        validate(&string_mode).unwrap();
        assert_eq!(requested_stop_mode(&string_mode.stop), StopMode::Leave);

        for (stop, expected) in [
            (json!({ "mode": "explode" }), "stop.mode must be"),
            (json!({ "close_wait_ms": 0 }), "close_wait_ms must be"),
            (json!({ "close_wait_ms": 60_001 }), "close_wait_ms must be"),
            (json!({ "kill_on_exit": "explode" }), "kill_on_exit must be"),
        ] {
            let request = parsed(request(stop, json!({}))).unwrap();
            let error = validate(&request).unwrap_err().to_string();
            assert!(error.contains(expected), "{error}");
        }

        let unknown_stop = request(json!({ "mode": "close", "extra": true }), json!({}));
        assert!(parsed(unknown_stop).is_err());
    }

    #[test]
    fn key_delivery_is_validated_at_request_and_step_level() {
        let valid_request = parsed(request(
            json!({}),
            json!({
                "key_delivery": "postmessage",
                "steps": [
                    { "id": "k1", "kind": "key", "name": "start", "delivery": "postmessage" },
                    { "id": "k2", "kind": "key", "name": "start" }
                ]
            }),
        ))
        .unwrap();
        validate(&valid_request).unwrap();

        let bad_default = parsed(request(json!({}), json!({ "key_delivery": "mouse" }))).unwrap();
        assert!(
            validate(&bad_default)
                .unwrap_err()
                .to_string()
                .contains("key_delivery must be")
        );

        let bad_step = parsed(request(
            json!({}),
            json!({ "steps": [
                { "id": "k1", "kind": "key", "name": "start", "delivery": "raw" }
            ] }),
        ))
        .unwrap();
        assert!(
            validate(&bad_step)
                .unwrap_err()
                .to_string()
                .contains("delivery must be sendinput or postmessage")
        );

        let wrong_kind = parsed(request(
            json!({}),
            json!({ "steps": [
                { "id": "w", "kind": "wait_window", "delivery": "postmessage" }
            ] }),
        ))
        .unwrap();
        assert!(
            validate(&wrong_kind)
                .unwrap_err()
                .to_string()
                .contains("only valid on key steps")
        );
    }

    #[test]
    fn nvram_snapshots_are_read_only_and_report_created_changed_removed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stub.nv");
        let target = NvramTarget {
            path: Some(path.clone()),
            source: "request".into(),
        };
        let missing = nvram_snapshot(Some(&path));
        assert!(!missing.exists);
        assert_eq!(missing.size, None);
        assert_eq!(missing.sha256, None);
        let first = nvram_evidence(&target, &missing, &missing);
        assert_eq!(first.state, "missing");
        assert!(!first.changed);

        std::fs::write(&path, b"first").unwrap();
        let present = nvram_snapshot(Some(&path));
        assert!(present.exists);
        assert_eq!(present.size, Some(5));
        assert_eq!(present.sha256.as_deref().map(str::len), Some(64));
        let created = nvram_evidence(&target, &missing, &present);
        assert_eq!(created.state, "created");
        assert!(created.changed);

        let unchanged = nvram_evidence(&target, &present, &present);
        assert_eq!(unchanged.state, "unchanged");
        assert!(!unchanged.changed);

        std::fs::write(&path, b"second").unwrap();
        let modified = nvram_snapshot(Some(&path));
        assert_ne!(present.sha256, modified.sha256);
        assert_eq!(
            nvram_evidence(&target, &present, &modified).state,
            "changed"
        );
        assert_eq!(
            nvram_evidence(&target, &modified, &missing).state,
            "removed"
        );

        let unresolved = NvramTarget {
            path: None,
            source: "unresolved".into(),
        };
        assert_eq!(
            nvram_evidence(&unresolved, &missing, &missing).state,
            "unresolved"
        );
    }

    #[test]
    fn request_rejects_bad_nvram_paths_rom_names_and_unknown_fields() {
        let long_path = "x".repeat(MAX_NVRAM_PATH_CHARS + 1);
        let empty_nvram = parsed(request(json!({}), json!({ "nvram": "  " }))).unwrap();
        assert!(
            validate(&empty_nvram)
                .unwrap_err()
                .to_string()
                .contains("nvram must be")
        );
        let long = parsed(request(json!({}), json!({ "nvram": long_path }))).unwrap();
        assert!(
            validate(&long)
                .unwrap_err()
                .to_string()
                .contains("nvram must be")
        );
        let bad_rom = parsed(request(json!({}), json!({ "rom": "../acdr" }))).unwrap();
        assert!(
            validate(&bad_rom)
                .unwrap_err()
                .to_string()
                .contains("rom must be")
        );
        let unknown = request(json!({}), json!({ "not_a_field": 1 }));
        assert!(parsed(unknown).is_err());
    }

    #[test]
    fn key_scancodes_are_limited_to_set_one_bytes() {
        for bad in [0u16, 0x100, 0x300] {
            let invalid = parsed(request(json!({}), json!({ "keys": { "start": bad } }))).unwrap();
            let error = validate(&invalid).unwrap_err().to_string();
            assert!(
                error.contains("scancode must be between 1 and 255"),
                "{error}"
            );
        }
        let valid = parsed(request(
            json!({}),
            json!({ "keys": { "start": 1, "flipper": 255 } }),
        ))
        .unwrap();
        validate(&valid).unwrap();
    }

    #[test]
    fn non_zero_exit_after_wm_close_is_a_crash() {
        let stop = StopEvidence {
            requested: "close".into(),
            path: "closed".into(),
            close_sent: true,
            killed: false,
            exited_by_itself: false,
            close_wait_ms: 5000,
        };
        assert_eq!(
            classify_result(false, false, false, &stop, Some(7)),
            "crash"
        );
        assert_eq!(
            classify_result(false, false, false, &stop, Some(0)),
            "completed"
        );
        let killed = StopEvidence {
            path: "killed".into(),
            killed: true,
            close_sent: false,
            ..stop.clone()
        };
        assert_eq!(
            classify_result(false, false, false, &killed, Some(7)),
            "completed"
        );
        assert_eq!(
            classify_result(true, false, false, &stop, Some(0)),
            "timeout"
        );
    }

    #[test]
    fn unreadable_nvram_is_not_reported_as_missing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stub.nv");
        std::fs::write(&path, b"bytes").unwrap();
        let target = NvramTarget {
            path: Some(path.clone()),
            source: "request".into(),
        };
        let unreadable = NvramSnapshot {
            exists: true,
            size: Some(5),
            sha256: None,
        };
        let evidence = nvram_evidence(&target, &unreadable, &unreadable);
        assert_eq!(evidence.state, "unreadable");
        assert!(!evidence.changed);
        // A directory named as the explicit NVRAM path exists but is not a regular file.
        let directory = nvram_snapshot(Some(dir.path()));
        assert!(directory.exists);
        assert_eq!(directory.sha256, None);
    }
}
