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
    DEFAULT_STUCK_BALL_MS, FileIoFailure, MAX_STUCK_BALL_MS, MIN_STUCK_BALL_MS,
    ObservationCalibration, ObservationSummary, RuntimeErrorSummary, STATE_MARKER,
    StateObservation, file_io_failure, observation_summary_valid, runtime_errors_in_window,
    state_observations_in_window, state_observations_in_window_bounded,
    summarize_state_observations,
};
use crate::runtime_receipt::{
    AssertionFinding, BackgroundEvidence, Capture, Event, MAX_FINDINGS, MAX_TIMELINE_EVENTS,
    NvramEvidence, NvramFixtureEvidence, NvramSnapshot, Receipt, SelfDriverEvidence, StopEvidence,
    TraceEvent,
};
use crate::visual_compare::CaptureMetadata;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom, Write};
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
const MAX_FIXTURE_NAME_CHARS: usize = 64;
const MAX_BACKGROUND_EVERY_MS: u64 = 60_000;
const MAX_MOVEMENT_EPSILON: f64 = 1000.0;
/// Largest inline or file-loaded self-driver snippet.
const MAX_DRIVER_BYTES: usize = 64 * 1024;
/// Largest embedded script copied into a self-driver sidecar.
const MAX_EMBEDDED_SCRIPT_BYTES: usize = 4 * 1024 * 1024;
/// Largest `self_driver_file` relative path.
const MAX_SELF_DRIVER_PATH_CHARS: usize = 256;
/// Largest VPM/VPX switch number accepted by a `switch` step.
const MAX_SWITCH_NUMBER: i64 = 1023;
/// Bounds on declarative ball/switch assertions and steps (WF-10).
const MAX_COORD: f64 = 100_000.0;
const MAX_VELOCITY: f64 = 100_000.0;
const MAX_PULSE_MS: u64 = 10_000;
const DEFAULT_PULSE_MS: u64 = 100;
const MAX_MIN_HITS: u32 = 10_000;
const MAX_STEP_CAPTURE_FRAMES: u32 = 120;
/// Bounds on structural handler probes and capture state controls.
const MAX_HANDLER_PROBES: usize = 50;
const MAX_HANDLER_NAME_CHARS: usize = 128;
const MAX_PROBE_MARKER_CHARS: usize = 256;
const MAX_CAPTURE_STATE_ENTRIES: usize = 64;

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

/// Structural probe injected into an existing `Sub` handler in the disposable
/// working-copy effective script. Injected diagnostics only.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct HandlerProbe {
    pub sub: String,
    pub marker: String,
}

/// Evidence of requested handler probes recorded in the session report.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct HandlerProbeReport {
    pub requested: Vec<String>,
    pub injected: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<String>,
}

/// Forced lamp/GI state for a capture step: either a map of index -> value or
/// a list of `{index, value}` entries.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(untagged)]
pub enum ForcedStateSetting {
    Map(BTreeMap<String, serde_json::Value>),
    List(Vec<ForcedStateEntry>),
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ForcedStateEntry {
    pub index: i64,
    pub value: serde_json::Value,
}

/// Report entry for planned capture-step state controls (injected diagnostics).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct CaptureStateControlReport {
    pub step_id: String,
    pub planned: bool,
    pub marker: String,
}

#[derive(Debug, Clone, Deserialize)]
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
    /// Deterministic NVRAM fixture restored or seeded before launch. A string
    /// is a snapshot path; an object may name the snapshot, path, allowed
    /// root and mode (`restore` or `seed`). Paths are bounded and validated
    /// before launch.
    #[serde(default)]
    pub nvram_fixture: Option<NvramFixtureSetting>,
    /// Bounded calibration for derived observation summaries and stuck-ball
    /// detection.
    #[serde(default, alias = "observations")]
    pub observation: Option<ObservationRequest>,
    /// Background gameplay mode: hidden/offscreen launch with isolated
    /// preferences/ini and a self-driver instead of foreground key injection.
    #[serde(default, alias = "background_play")]
    pub background: Option<BackgroundSetting>,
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
    /// Optional structural probes injected into the disposable working-copy
    /// effective script (`LogMsg "<marker>"` as the first statement of an
    /// existing `Sub <sub>`). Missing handlers fail validation (exit 2) before
    /// the player launches.
    #[serde(default)]
    pub handler_probes: Vec<HandlerProbe>,
    /// Optional packaged scenario macro name (for example `boot_smoke`).
    #[serde(default)]
    pub scenario: Option<String>,
    /// Optional packaged scenario macro names expanded in order.
    #[serde(default)]
    pub macros: Vec<String>,
    pub steps: Vec<Step>,
    #[serde(default)]
    pub stop: Stop,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Player {
    pub exe: String,
    pub build: u32,
}

/// NVRAM fixture request: either a plain snapshot path or explicit options.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum NvramFixtureSetting {
    Path(String),
    Options(NvramFixtureOptions),
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct NvramFixtureOptions {
    /// Named snapshot label, 1-64 plain characters. When `path` is absent it
    /// resolves `nvram-fixtures/<name>.nv` under the session output root.
    #[serde(default)]
    pub name: Option<String>,
    /// Snapshot path: relative to `root`/session output root, or an explicit
    /// absolute path checked for safety.
    #[serde(default, alias = "snapshot", alias = "snapshot_path", alias = "source")]
    pub path: Option<String>,
    /// Optional allowed root the resolved snapshot must stay under.
    #[serde(default, alias = "allowed_root")]
    pub root: Option<String>,
    /// `restore` (default, replaces target) or `seed` (creates only when the
    /// target NVRAM is absent).
    #[serde(default)]
    pub mode: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct ObservationRequest {
    #[serde(default, alias = "stuck_ball_ms", alias = "stuck_ms")]
    pub stuck_ball_threshold_ms: Option<u64>,
    #[serde(default)]
    pub movement_epsilon: Option<f64>,
}

/// Background gameplay request: `true` selects the default hidden mode, or an
/// object tunes hidden/offscreen behavior.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum BackgroundSetting {
    Enabled(bool),
    Options(BackgroundOptions),
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct BackgroundOptions {
    /// `hidden` (default) or `offscreen`.
    #[serde(default)]
    pub mode: Option<String>,
    /// Create isolated preferences/ini under the output root (default true).
    #[serde(default)]
    pub isolate_preferences: Option<bool>,
    /// Request hidden-window behavior (default true in hidden mode).
    #[serde(default)]
    pub window_hidden: Option<bool>,
    /// Set SDL offscreen environment variables (default true in offscreen mode).
    #[serde(default)]
    pub sdl_offscreen: Option<bool>,
    /// Require an explicit `self_driver`/`self_driver_file` instead of the
    /// generated background driver snippet.
    #[serde(default)]
    pub require_self_driver: Option<bool>,
    /// Optional background frames captured after the steps (bounded).
    #[serde(default)]
    pub frames: Option<u32>,
    /// Delay between optional background frames in milliseconds.
    #[serde(default)]
    pub every_ms: Option<u64>,
    /// Window region for optional background frames (default `playfield`).
    #[serde(default)]
    pub window: Option<String>,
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

#[derive(Debug, Clone, Deserialize)]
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

#[derive(Debug, Clone, Deserialize)]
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
    #[serde(default, alias = "n")]
    pub number: Option<i64>,
    /// Planned switch state of a `switch` step (default `true`).
    #[serde(default)]
    pub state: Option<bool>,
    /// Ball injection position and velocity (WF-10 `ball_inject`).
    #[serde(default)]
    pub x: Option<f64>,
    #[serde(default)]
    pub y: Option<f64>,
    #[serde(default)]
    pub vx: Option<f64>,
    #[serde(default)]
    pub vy: Option<f64>,
    #[serde(default)]
    pub vz: Option<f64>,
    /// Minimum switch hits an `expect_switch` assertion requires (default 1).
    #[serde(default)]
    pub min_hits: Option<u32>,
    /// Expected ball region for `expect_ball`.
    #[serde(default)]
    pub region: Option<BallRegion>,
    /// Whether `expect_ball` expects the ball to be drained.
    #[serde(default)]
    pub drained: Option<bool>,
    /// Whether `expect_ball` expects the ball to be in play and not stuck.
    #[serde(default)]
    pub not_stuck: Option<bool>,
    /// Optional capture taken after this step succeeds.
    #[serde(default)]
    pub capture: Option<StepCapture>,
    /// Capture-step forced lamp state (map of index -> value or list of
    /// `{index, value}`). Planned injected diagnostic, not an observation.
    #[serde(default)]
    pub forced_lamps: Option<ForcedStateSetting>,
    /// Capture-step forced GI state (same shape as `forced_lamps`).
    #[serde(default)]
    pub forced_gi: Option<ForcedStateSetting>,
    /// Capture-step solenoid numbers to force as a planned diagnostic.
    #[serde(default)]
    pub forced_solenoids: Option<Vec<i64>>,
    /// Capture-step POV override object (planned injected diagnostic).
    #[serde(default)]
    pub pov: Option<BTreeMap<String, serde_json::Value>>,
}

/// Inclusive rectangular ball-position region for `expect_ball`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BallRegion {
    #[serde(alias = "x_min")]
    pub min_x: f64,
    #[serde(alias = "x_max")]
    pub max_x: f64,
    #[serde(alias = "y_min")]
    pub min_y: f64,
    #[serde(alias = "y_max")]
    pub max_y: f64,
    #[serde(default)]
    pub min_z: Option<f64>,
    #[serde(default)]
    pub max_z: Option<f64>,
}

/// Optional capture attached to a declarative step.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StepCapture {
    pub window: String,
    #[serde(default)]
    pub out: Option<String>,
    #[serde(default)]
    pub frames: Option<u32>,
    #[serde(default)]
    pub every_ms: Option<u64>,
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub max_width: Option<u32>,
    #[serde(default)]
    pub metadata: Option<CaptureMetadata>,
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
    /// Planned capture-state control marker for a `capture` step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture_state: Option<CaptureStateControlReport>,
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
    /// Bounded switch/coil/lamp/ball/trough/stuck-ball summary derived from
    /// explicit `VPX_MCP_STATE` markers, when any markers or runtime errors
    /// were present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observation_summary: Option<ObservationSummary>,
    /// Working copy, sidecar script and digests when a self-driver was attached.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub self_driver: Option<SelfDriverEvidence>,

    /// Structural handler probe evidence, when `handler_probes` were requested.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handler_probes: Option<HandlerProbeReport>,
    /// Planned capture-step state controls (injected diagnostics).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub state_controls: Vec<CaptureStateControlReport>,
    /// Background gameplay launch evidence, when the request ran in background.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<BackgroundEvidence>,
    /// Bounded timeline/trace (ball positions, switch/coil/lamp transitions)
    /// built from explicit `VPX_MCP_STATE` markers and declarative steps.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub timeline: Vec<TraceEvent>,
    /// Pass/fail outcomes of declarative assertion steps.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<AssertionFinding>,
    /// True when the timeline was capped at `MAX_TIMELINE_EVENTS`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub timeline_truncated: bool,
    /// Captures taken during the session, with basis, rect, size and digest.
    pub captures: Vec<Capture>,
    /// Which stop path the session took (`kill`, `close` or `leave` requested,
    /// and what actually happened).
    pub stop: StopEvidence,
    /// NVRAM size and SHA-256 before and after the session, as data.
    pub nvram: NvramEvidence,
    /// Deterministic NVRAM fixture evidence, when the request named one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nvram_fixture: Option<NvramFixtureEvidence>,
    /// The receipt in the shape `--runtime-receipt` validates.
    pub receipt: Receipt,
    pub notes: Vec<String>,
    /// Always false: a session receipt is data, not a certification.
    pub runtime_tested: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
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

fn valid_plain_segment(input: &str, max_chars: usize) -> bool {
    let trimmed = input.trim();
    !trimmed.is_empty()
        && trimmed == input
        && input.chars().count() <= max_chars
        && !input.contains('\0')
        && input != "."
        && input != ".."
        && !input.contains(['/', '\\', ':'])
        && !input.chars().any(char::is_control)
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

#[derive(Debug, Clone)]
struct ResolvedFixture {
    name: Option<String>,
    path: Option<String>,
    root: Option<String>,
    mode: &'static str,
}

#[derive(Debug, Clone)]
struct ResolvedBackground {
    mode: &'static str,
    isolate_preferences: bool,
    window_hidden: bool,
    sdl_offscreen: bool,
    require_self_driver: bool,
    frames: Option<u32>,
    every_ms: Option<u64>,
    window: String,
}

fn valid_fixture_name(name: &str) -> bool {
    let trimmed = name.trim();
    !trimmed.is_empty()
        && trimmed.chars().count() <= MAX_FIXTURE_NAME_CHARS
        && !trimmed.contains("..")
        && trimmed
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.'))
}

fn path_looks_absolute(value: &str) -> bool {
    value.starts_with(['/', '\\'])
        || (value.len() >= 2
            && value.as_bytes()[0].is_ascii_alphabetic()
            && value.as_bytes()[1] == b':')
}

fn valid_fixture_path(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > MAX_NVRAM_PATH_CHARS
        || trimmed.contains('\0')
    {
        return false;
    }
    let parts = trimmed.split(['/', '\\']);
    if parts.clone().any(|part| part == "..") {
        return false;
    }
    if !path_looks_absolute(trimmed)
        && !parts
            .clone()
            .all(|part| !part.is_empty() && part != "." && !part.contains(':'))
    {
        return false;
    }
    true
}

fn resolve_fixture_request(request: &Request) -> Result<Option<ResolvedFixture>> {
    let Some(setting) = &request.nvram_fixture else {
        return Ok(None);
    };
    let options = match setting {
        NvramFixtureSetting::Path(path) => NvramFixtureOptions {
            path: Some(path.clone()),
            ..Default::default()
        },
        NvramFixtureSetting::Options(options) => options.clone(),
    };
    if let Some(name) = &options.name
        && !valid_fixture_name(name)
    {
        bail!(
            "nvram_fixture.name must be 1-{MAX_FIXTURE_NAME_CHARS} plain characters (letters, digits, '_', '-', '.')"
        );
    }
    if let Some(path) = &options.path
        && !valid_fixture_path(path)
    {
        bail!(
            "nvram_fixture.path must be a safe path of 1-{MAX_NVRAM_PATH_CHARS} characters without parent traversal or NUL bytes"
        );
    }
    if let Some(root) = &options.root
        && (root.trim().is_empty()
            || root.chars().count() > MAX_NVRAM_PATH_CHARS
            || root.contains('\0')
            || root.split(['/', '\\']).any(|part| part == ".."))
    {
        bail!(
            "nvram_fixture.root must be a safe path of 1-{MAX_NVRAM_PATH_CHARS} characters without parent traversal"
        );
    }
    if options.path.is_none() && options.name.is_none() {
        bail!("nvram_fixture needs a snapshot path or name");
    }
    let mode = match options
        .mode
        .as_deref()
        .map(str::trim)
        .filter(|mode| !mode.is_empty())
        .unwrap_or("restore")
        .to_ascii_lowercase()
        .as_str()
    {
        "restore" => "restore",
        "seed" => "seed",
        other => bail!("nvram_fixture.mode must be restore or seed, not '{other}'"),
    };
    Ok(Some(ResolvedFixture {
        name: options.name.map(|name| name.trim().to_string()),
        path: options.path.map(|path| path.trim().to_string()),
        root: options.root.map(|root| root.trim().to_string()),
        mode,
    }))
}

fn resolve_observation_calibration(request: &Request) -> Result<ObservationCalibration> {
    let mut calibration = ObservationCalibration::default();
    let Some(options) = &request.observation else {
        return Ok(calibration);
    };
    if let Some(threshold) = options.stuck_ball_threshold_ms {
        if !(MIN_STUCK_BALL_MS..=MAX_STUCK_BALL_MS).contains(&threshold) {
            bail!(
                "observation.stuck_ball_threshold_ms must be between {MIN_STUCK_BALL_MS} and {MAX_STUCK_BALL_MS}"
            );
        }
        calibration.stuck_ball_ms = threshold;
    }
    if let Some(epsilon) = options.movement_epsilon {
        if !epsilon.is_finite() || !(0.0..=MAX_MOVEMENT_EPSILON).contains(&epsilon) {
            bail!(
                "observation.movement_epsilon must be a finite number between 0 and {MAX_MOVEMENT_EPSILON}"
            );
        }
        calibration.movement_epsilon = epsilon;
    }
    Ok(calibration)
}

fn resolve_background(request: &Request) -> Result<Option<ResolvedBackground>> {
    let Some(setting) = &request.background else {
        return Ok(None);
    };
    let options = match setting {
        BackgroundSetting::Enabled(false) => return Ok(None),
        BackgroundSetting::Enabled(true) => BackgroundOptions::default(),
        BackgroundSetting::Options(options) => options.clone(),
    };
    let mode = match options
        .mode
        .as_deref()
        .map(str::trim)
        .filter(|mode| !mode.is_empty())
        .unwrap_or("hidden")
        .to_ascii_lowercase()
        .as_str()
    {
        "hidden" => "hidden",
        "offscreen" => "offscreen",
        other => bail!("background.mode must be hidden or offscreen, not '{other}'"),
    };
    let window_hidden = options.window_hidden.unwrap_or(mode == "hidden");
    let sdl_offscreen = options.sdl_offscreen.unwrap_or(mode == "offscreen");
    if mode == "hidden" && options.window_hidden == Some(false) {
        bail!(
            "background mode 'hidden' conflicts with background.window_hidden=false; use mode 'offscreen' or a separate desktop session"
        );
    }
    if mode == "offscreen" && options.sdl_offscreen == Some(false) && !window_hidden {
        bail!(
            "background mode 'offscreen' conflicts with both window_hidden=false and sdl_offscreen=false; enable one or run in a separate desktop session"
        );
    }
    if let Some(frames) = options.frames
        && (frames == 0 || frames > MAX_CAPTURE_FRAMES)
    {
        bail!("background.frames must be between 1 and {MAX_CAPTURE_FRAMES}");
    }
    if let Some(every) = options.every_ms
        && !(1..=MAX_BACKGROUND_EVERY_MS).contains(&every)
    {
        bail!("background.every_ms must be between 1 and {MAX_BACKGROUND_EVERY_MS}");
    }
    let window = options.window.unwrap_or_else(|| "playfield".to_string());
    if crate::window_capture::Window::parse(&window).is_none() {
        bail!(
            "background.window must be playfield, scoreview, lcd, dmd or desktop, not '{window}'"
        );
    }
    Ok(Some(ResolvedBackground {
        mode,
        isolate_preferences: options.isolate_preferences.unwrap_or(true),
        window_hidden,
        sdl_offscreen,
        require_self_driver: options.require_self_driver.unwrap_or(false),
        frames: options.frames,
        every_ms: options.every_ms,
        window,
    }))
}

/// Validates a request before anything is launched.
fn valid_handler_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_HANDLER_NAME_CHARS
        && name
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

fn valid_probe_marker(marker: &str) -> bool {
    !marker.is_empty()
        && marker.chars().count() <= MAX_PROBE_MARKER_CHARS
        && marker.chars().all(|ch| ch.is_ascii_graphic() || ch == ' ')
        && !marker.contains('"')
}

fn validate_handler_probes_request(probes: &[HandlerProbe]) -> Result<()> {
    if probes.len() > MAX_HANDLER_PROBES {
        bail!("handler_probes exceeds the {MAX_HANDLER_PROBES}-entry limit");
    }
    for (index, probe) in probes.iter().enumerate() {
        if !valid_handler_name(&probe.sub) {
            bail!(
                "handler_probes[{index}].sub must be a safe ASCII Sub name (1-{MAX_HANDLER_NAME_CHARS} letters, digits or underscore)"
            );
        }
        if !valid_probe_marker(&probe.marker) {
            bail!(
                "handler_probes[{index}].marker must be 1-{MAX_PROBE_MARKER_CHARS} printable ASCII characters without double quotes"
            );
        }
    }
    Ok(())
}

fn valid_control_scalar(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Bool(_) => true,
        serde_json::Value::Number(number) => number.as_f64().is_some_and(f64::is_finite),
        serde_json::Value::String(text) => {
            !text.is_empty()
                && text.len() <= 64
                && text.chars().all(|ch| ch.is_ascii_graphic() || ch == ' ')
        }
        _ => false,
    }
}

fn validate_forced_state_setting(label: &str, setting: &ForcedStateSetting) -> Result<()> {
    match setting {
        ForcedStateSetting::Map(map) => {
            if map.len() > MAX_CAPTURE_STATE_ENTRIES {
                bail!("{label} exceeds the {MAX_CAPTURE_STATE_ENTRIES}-entry limit");
            }
            for (key, value) in map {
                let Ok(index) = key.parse::<i64>() else {
                    bail!("{label} map keys must be integer indices, got '{key}'");
                };
                if !(0..=MAX_SWITCH_NUMBER).contains(&index) {
                    bail!("{label} index {index} must be between 0 and {MAX_SWITCH_NUMBER}");
                }
                if !valid_control_scalar(value) {
                    bail!("{label}[{key}] must be a boolean, finite number or short ASCII string");
                }
            }
        }
        ForcedStateSetting::List(entries) => {
            if entries.len() > MAX_CAPTURE_STATE_ENTRIES {
                bail!("{label} exceeds the {MAX_CAPTURE_STATE_ENTRIES}-entry limit");
            }
            for entry in entries {
                if !(0..=MAX_SWITCH_NUMBER).contains(&entry.index) {
                    bail!(
                        "{label} index {} must be between 0 and {MAX_SWITCH_NUMBER}",
                        entry.index
                    );
                }
                if !valid_control_scalar(&entry.value) {
                    bail!(
                        "{label}[{}] must be a boolean, finite number or short ASCII string",
                        entry.index
                    );
                }
            }
        }
    }
    Ok(())
}

fn validate_capture_state_controls(step: &Step) -> Result<()> {
    let has_any = step.forced_lamps.is_some()
        || step.forced_gi.is_some()
        || step.forced_solenoids.is_some()
        || step.pov.is_some();
    if !has_any {
        return Ok(());
    }
    if step.kind != "capture" {
        bail!(
            "step '{}' forced_lamps/forced_gi/forced_solenoids/pov are only valid on capture steps",
            step.id
        );
    }
    if let Some(lamps) = &step.forced_lamps {
        validate_forced_state_setting(&format!("capture step '{}' forced_lamps", step.id), lamps)?;
    }
    if let Some(gi) = &step.forced_gi {
        validate_forced_state_setting(&format!("capture step '{}' forced_gi", step.id), gi)?;
    }
    if let Some(solenoids) = &step.forced_solenoids {
        if solenoids.len() > MAX_CAPTURE_STATE_ENTRIES {
            bail!(
                "capture step '{}' forced_solenoids exceeds the {MAX_CAPTURE_STATE_ENTRIES}-entry limit",
                step.id
            );
        }
        for number in solenoids {
            if !(0..=MAX_SWITCH_NUMBER).contains(number) {
                bail!(
                    "capture step '{}' forced_solenoids value {number} must be between 0 and {MAX_SWITCH_NUMBER}",
                    step.id
                );
            }
        }
    }
    if let Some(pov) = &step.pov {
        if pov.len() > MAX_CAPTURE_STATE_ENTRIES {
            bail!(
                "capture step '{}' pov exceeds the {MAX_CAPTURE_STATE_ENTRIES}-entry limit",
                step.id
            );
        }
        for (key, value) in pov {
            let valid_key = !key.is_empty()
                && key.len() <= 64
                && key
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-'));
            if !valid_key {
                bail!(
                    "capture step '{}' pov key '{key}' must be a safe ASCII name",
                    step.id
                );
            }
            if !valid_control_scalar(value) {
                bail!(
                    "capture step '{}' pov[{key}] must be a boolean, finite number or short ASCII string",
                    step.id
                );
            }
        }
    }
    Ok(())
}

const SCENARIO_MACROS: [&str; 5] = [
    "boot_smoke",
    "press_start",
    "plunge",
    "flipper_test",
    "drain_check",
];

fn macro_step(id: String, kind: &str) -> Step {
    Step {
        id,
        kind: kind.to_string(),
        pattern: None,
        name: None,
        window: None,
        hold_ms: None,
        delivery: None,
        frames: None,
        every_ms: None,
        out: None,
        format: None,
        max_width: None,
        ms: None,
        timeout_ms: None,
        metadata: None,
        number: None,
        state: None,
        x: None,
        y: None,
        vx: None,
        vy: None,
        vz: None,
        min_hits: None,
        region: None,
        drained: None,
        not_stuck: None,
        capture: None,
        forced_lamps: None,
        forced_gi: None,
        forced_solenoids: None,
        pov: None,
    }
}

fn macro_name_supported(name: &str) -> bool {
    SCENARIO_MACROS.contains(&name)
}

fn macro_recipe(name: &str, start_index: usize) -> Result<Vec<Step>> {
    if !macro_name_supported(name) {
        bail!(
            "unknown scenario macro '{name}'; supported macros are {}",
            SCENARIO_MACROS.join(", ")
        );
    }
    let prefix = format!("macro_{name}_{start_index}");
    let key = |suffix: &str, action: &str| {
        let mut step = macro_step(format!("{prefix}_{suffix}"), "key");
        step.name = Some(action.to_string());
        step.hold_ms = Some(DEFAULT_HOLD_MS);
        step
    };
    let wait = |suffix: &str, ms: u64| {
        let mut step = macro_step(format!("{prefix}_{suffix}"), "wait");
        step.ms = Some(ms);
        step
    };
    let expect_ball_not_stuck = |suffix: &str| {
        let mut step = macro_step(format!("{prefix}_{suffix}"), "expect_ball");
        step.not_stuck = Some(true);
        step.timeout_ms = Some(DEFAULT_TIMEOUT_MS);
        step
    };
    let steps = match name {
        "boot_smoke" => vec![wait("wait", 1_000), expect_ball_not_stuck("ball")],
        "press_start" => vec![
            key("key", "start"),
            wait("wait", 250),
            expect_ball_not_stuck("ball"),
        ],
        "plunge" => vec![
            key("key", "plunger"),
            wait("wait", 500),
            expect_ball_not_stuck("ball"),
        ],
        "flipper_test" => vec![
            key("left", "flipper_left"),
            wait("left_wait", 100),
            key("right", "flipper_right"),
            wait("right_wait", 100),
            expect_ball_not_stuck("ball"),
        ],
        "drain_check" => {
            let mut ball = macro_step(format!("{prefix}_ball"), "expect_ball");
            ball.drained = Some(true);
            ball.timeout_ms = Some(DEFAULT_TIMEOUT_MS);
            vec![wait("wait", 500), ball]
        }
        _ => unreachable!(),
    };
    Ok(steps)
}

/// Expands optional packaged `scenario`/`macros` names into ordinary steps.
///
/// Macros are sugar over existing declarative steps and assertions; they do not
/// add any launch path or permission beyond the request's normal validation.
pub fn expand_macros(request: &mut Request) -> Result<()> {
    let mut requested = Vec::new();
    if let Some(name) = &request.scenario {
        requested.push(name.clone());
    }
    requested.extend(request.macros.iter().cloned());
    if requested.is_empty() {
        return Ok(());
    }
    let mut generated = Vec::new();
    for name in &requested {
        let mut steps = macro_recipe(name, request.steps.len() + generated.len())?;
        generated.append(&mut steps);
    }
    request.steps.extend(generated);
    request.scenario = None;
    request.macros.clear();
    Ok(())
}

fn validate(request: &Request) -> Result<()> {
    for name in request.scenario.iter().chain(request.macros.iter()) {
        if !macro_name_supported(name) {
            bail!(
                "unknown scenario macro '{name}'; supported macros are {}",
                SCENARIO_MACROS.join(", ")
            );
        }
    }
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
    let _ = resolve_fixture_request(request)?;
    let _ = resolve_observation_calibration(request)?;
    let background = resolve_background(request)?;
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
    validate_handler_probes_request(&request.handler_probes)?;
    for (name, scancode) in &request.keys {
        if *scancode == 0 || *scancode > 0xFF {
            bail!("key '{name}' scancode must be between 1 and 255 (a set-1 scancode)");
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    for step in &request.steps {
        if !valid_plain_segment(&step.id, 128) {
            bail!(
                "a step id '{}' must be a single plain relative path segment of 1-128 characters without separators, '..' or ':'",
                step.id
            );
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
            if !matches!(step.kind.as_str(), "key" | "key_down" | "key_up") {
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
            "key" | "key_down" | "key_up" => {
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
                if step.kind == "key" && step.hold_ms.is_some_and(|hold| hold > 10_000) {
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
                if !valid_plain_segment(out, 128) {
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
            "ball_inject" => {
                let x = step
                    .x
                    .with_context(|| format!("ball_inject step '{}' needs x", step.id))?;
                let y = step
                    .y
                    .with_context(|| format!("ball_inject step '{}' needs y", step.id))?;
                if !finite_in(x, MAX_COORD) || !finite_in(y, MAX_COORD) {
                    bail!(
                        "ball_inject step '{}' x/y must be finite coordinates within +/-{MAX_COORD}",
                        step.id
                    );
                }
                for (label, value) in [
                    ("vx", step.vx.unwrap_or(0.0)),
                    ("vy", step.vy.unwrap_or(0.0)),
                    ("vz", step.vz.unwrap_or(0.0)),
                ] {
                    if !finite_in(value, MAX_VELOCITY) {
                        bail!(
                            "ball_inject step '{}' {label} must be finite and within +/-{MAX_VELOCITY}",
                            step.id
                        );
                    }
                }
            }
            "switch_pulse" => {
                let number = step
                    .number
                    .with_context(|| format!("switch_pulse step '{}' needs n", step.id))?;
                if !(0..=MAX_SWITCH_NUMBER).contains(&number) {
                    bail!(
                        "switch_pulse step '{}' n must be between 0 and {MAX_SWITCH_NUMBER}",
                        step.id
                    );
                }
                let ms = step
                    .ms
                    .with_context(|| format!("switch_pulse step '{}' needs ms", step.id))?;
                if ms == 0 || ms > MAX_PULSE_MS {
                    bail!(
                        "switch_pulse step '{}' ms must be between 1 and {MAX_PULSE_MS}",
                        step.id
                    );
                }
            }
            "expect_switch" => {
                let number = step
                    .number
                    .with_context(|| format!("expect_switch step '{}' needs n", step.id))?;
                if !(0..=MAX_SWITCH_NUMBER).contains(&number) {
                    bail!(
                        "expect_switch step '{}' n must be between 0 and {MAX_SWITCH_NUMBER}",
                        step.id
                    );
                }
                let min_hits = step.min_hits.unwrap_or(1);
                if min_hits == 0 || min_hits > MAX_MIN_HITS {
                    bail!(
                        "expect_switch step '{}' min_hits must be between 1 and {MAX_MIN_HITS}",
                        step.id
                    );
                }
                if let Some(timeout) = step.timeout_ms
                    && (timeout == 0 || timeout > MAX_WAIT_MS)
                {
                    bail!(
                        "expect_switch step '{}' timeout_ms must be between 1 and {MAX_WAIT_MS}",
                        step.id
                    );
                }
            }
            "expect_coil" => {
                let number = step
                    .number
                    .with_context(|| format!("expect_coil step '{}' needs n", step.id))?;
                if !(0..=MAX_SWITCH_NUMBER).contains(&number) {
                    bail!(
                        "expect_coil step '{}' n must be between 0 and {MAX_SWITCH_NUMBER}",
                        step.id
                    );
                }
                if let Some(timeout) = step.timeout_ms
                    && (timeout == 0 || timeout > MAX_WAIT_MS)
                {
                    bail!(
                        "expect_coil step '{}' timeout_ms must be between 1 and {MAX_WAIT_MS}",
                        step.id
                    );
                }
            }
            "expect_ball" => {
                if step.region.is_none() && step.drained.is_none() && step.not_stuck.is_none() {
                    bail!(
                        "expect_ball step '{}' needs region, drained or not_stuck",
                        step.id
                    );
                }
                if let Some(region) = &step.region {
                    for value in [
                        region.min_x,
                        region.max_x,
                        region.min_y,
                        region.max_y,
                        region.min_z.unwrap_or(0.0),
                        region.max_z.unwrap_or(0.0),
                    ] {
                        if !finite_in(value, MAX_COORD) {
                            bail!(
                                "expect_ball step '{}' region bounds must be finite and within +/-{MAX_COORD}",
                                step.id
                            );
                        }
                    }
                    if region.min_x > region.max_x || region.min_y > region.max_y {
                        bail!(
                            "expect_ball step '{}' region min bounds must not exceed max bounds",
                            step.id
                        );
                    }
                    if let (Some(min_z), Some(max_z)) = (region.min_z, region.max_z)
                        && min_z > max_z
                    {
                        bail!(
                            "expect_ball step '{}' region min_z must not exceed max_z",
                            step.id
                        );
                    }
                }
                if let Some(timeout) = step.timeout_ms
                    && (timeout == 0 || timeout > MAX_WAIT_MS)
                {
                    bail!(
                        "expect_ball step '{}' timeout_ms must be between 1 and {MAX_WAIT_MS}",
                        step.id
                    );
                }
            }
            "stuck_ball" => {
                let ms = step
                    .ms
                    .with_context(|| format!("stuck_ball step '{}' needs ms", step.id))?;
                if ms < MIN_STUCK_BALL_MS || ms > MAX_STUCK_BALL_MS {
                    bail!(
                        "stuck_ball step '{}' ms must be between {MIN_STUCK_BALL_MS} and {MAX_STUCK_BALL_MS}",
                        step.id
                    );
                }
            }
            other => bail!("unsupported step kind '{other}'"),
        }
        validate_step_capture(step)?;
        validate_capture_state_controls(step)?;
    }
    if let Some(background) = &background {
        if request.key_delivery.is_some() {
            bail!(
                "key_delivery conflicts with background gameplay; use a self_driver/self_driver_file snippet instead of foreground key injection, or run without background on a separate desktop session"
            );
        }
        if let Some(step) = request
            .steps
            .iter()
            .find(|step| matches!(step.kind.as_str(), "key" | "key_down" | "key_up"))
        {
            bail!(
                "background gameplay cannot run foreground key step '{}'; use a self_driver/self_driver_file snippet instead of key injection, or run on a separate desktop session",
                step.id
            );
        }
        if background.require_self_driver
            && request.self_driver.is_none()
            && request.self_driver_file.is_none()
        {
            bail!(
                "background.require_self_driver requires self_driver or self_driver_file; provide a bounded VBScript driver snippet"
            );
        }
    }
    Ok(())
}

fn finite_in(value: f64, limit: f64) -> bool {
    value.is_finite() && value.abs() <= limit
}

fn validate_step_capture(step: &Step) -> Result<()> {
    let Some(capture) = &step.capture else {
        return Ok(());
    };
    if step.kind == "capture" {
        bail!(
            "capture step '{}' cannot also carry an optional capture",
            step.id
        );
    }
    if crate::window_capture::Window::parse(&capture.window).is_none() {
        bail!(
            "step '{}' capture.window names '{}'; expected playfield, scoreview, lcd, dmd or desktop",
            step.id,
            capture.window
        );
    }
    if let Some(out) = &capture.out {
        if !valid_plain_segment(out, 128) {
            bail!(
                "step '{}' capture.out must be a plain relative folder name",
                step.id
            );
        }
    }
    let frames = capture.frames.unwrap_or(1);
    if frames == 0 || frames > MAX_STEP_CAPTURE_FRAMES {
        bail!(
            "step '{}' capture.frames must be between 1 and {MAX_STEP_CAPTURE_FRAMES}",
            step.id
        );
    }
    if let Some(every) = capture.every_ms
        && !(1..=MAX_BACKGROUND_EVERY_MS).contains(&every)
    {
        bail!(
            "step '{}' capture.every_ms must be between 1 and {MAX_BACKGROUND_EVERY_MS}",
            step.id
        );
    }
    if let Some(format) = &capture.format
        && crate::window_capture::CaptureFormat::parse(format).is_none()
    {
        bail!("step '{}' capture.format must be png or jpeg", step.id);
    }
    if let Some(max_width) = capture.max_width
        && !(1..=16_384).contains(&max_width)
    {
        bail!(
            "step '{}' capture.max_width must be between 1 and 16384",
            step.id
        );
    }
    Ok(())
}

/// Public request-validation entry point for other workers (WF-09/WF-10) that
/// need to validate a session request before launching a player.
pub fn validate_request(request: &Request) -> Result<()> {
    let mut expanded = request.clone();
    expand_macros(&mut expanded)?;
    validate(&expanded)
}

/// Builds bounded `-Play` launch arguments, adding isolated background
/// `-PrefPath`/`-Ini` arguments when background evidence is supplied. Reusable
/// by the worker-pool runner (WF-09).
pub fn launch_args(table: &Path, background: Option<&BackgroundEvidence>) -> Vec<String> {
    let mut args = vec!["-Play".to_string(), table.display().to_string()];
    if let Some(background) = background {
        if let Some(preference_dir) = &background.preference_dir {
            args.push("-PrefPath".to_string());
            args.push(preference_dir.clone());
        }
        if let Some(ini) = &background.ini {
            args.push("-Ini".to_string());
            args.push(ini.clone());
        }
    }
    args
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
    let mut captures = Vec::new();
    let mut notes = Vec::new();
    if !valid_plain_segment(&folder, 128) || !valid_plain_segment(&step.id, 128) {
        return (
            Outcome::failed(format!(
                "capture folder '{}' or step id '{}' is not a plain relative path segment",
                folder, step.id
            )),
            captures,
            notes,
        );
    }
    let root = match dunce::canonicalize(out_root) {
        Ok(root) => root,
        Err(error) => {
            return (
                Outcome::failed(format!(
                    "capture output root {} cannot be resolved: {error:#}",
                    out_root.display()
                )),
                captures,
                notes,
            );
        }
    };
    let folder_path = root.join(&folder);
    if let Ok(metadata) = std::fs::symlink_metadata(&folder_path) {
        if is_symlink_or_reparse(&metadata) || !metadata.file_type().is_dir() {
            return (
                Outcome::failed(format!(
                    "capture folder {} must be a real directory under the output root",
                    folder_path.display()
                )),
                captures,
                notes,
            );
        }
    } else if let Err(error) = std::fs::create_dir_all(&folder_path) {
        return (
            Outcome::failed(format!(
                "Cannot create capture folder {}: {error}",
                folder_path.display()
            )),
            captures,
            notes,
        );
    }
    let canonical_folder = match dunce::canonicalize(&folder_path) {
        Ok(path) if path.starts_with(&root) => path,
        Ok(path) => {
            return (
                Outcome::failed(format!(
                    "capture folder {} escapes the session output root {}",
                    path.display(),
                    root.display()
                )),
                captures,
                notes,
            );
        }
        Err(error) => {
            return (
                Outcome::failed(format!(
                    "capture folder {} cannot be resolved: {error:#}",
                    folder_path.display()
                )),
                captures,
                notes,
            );
        }
    };
    let format = step
        .format
        .as_deref()
        .and_then(crate::window_capture::CaptureFormat::parse)
        .unwrap_or(crate::window_capture::CaptureFormat::Png);
    let mut last_detail = String::new();
    for index in 0..frames {
        let file = format!("{folder}/{}-{index:02}.{}", step.id, format.extension());
        let output_path =
            canonical_folder.join(format!("{}-{index:02}.{}", step.id, format.extension()));
        if !output_path.starts_with(&root) {
            return (
                Outcome::failed(format!(
                    "capture output '{}' escapes the session output root {}",
                    output_path.display(),
                    root.display()
                )),
                captures,
                notes,
            );
        }
        if std::fs::symlink_metadata(&output_path).is_ok() {
            return (
                Outcome::failed(format!(
                    "capture output {} already exists or is a symlink/reparse point",
                    output_path.display()
                )),
                captures,
                notes,
            );
        }
        let options = crate::window_capture::Options {
            window,
            table: Some(table.to_path_buf()),
            pid: Some(pid),
            rect: None,
            out: output_path,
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

fn wait_window(pid: u32, timeout: Duration, child: &mut Child, focus: bool) -> Outcome {
    let step_start = Instant::now();
    loop {
        let window = if focus {
            crate::win32::find_window(pid)
        } else {
            crate::win32::find_window_any(pid)
        };
        if let Some(window) = window {
            let focused = focus && crate::win32::focus_window(window.handle);
            let focus_state = if !focus {
                "not focused (background)"
            } else if focused {
                "focused"
            } else {
                "not focused"
            };
            return Outcome::ok(format!(
                "window '{}' at {},{}–{},{} ({focus_state})",
                window.title, window.rect[0], window.rect[1], window.rect[2], window.rect[3]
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

fn marker_scalar_i64(value: &serde_json::Value) -> Option<i64> {
    match value {
        serde_json::Value::Number(number) => number.as_i64(),
        serde_json::Value::String(text) => text.trim().parse::<i64>().ok(),
        _ => None,
    }
}

fn marker_scalar_f64(value: &serde_json::Value) -> Option<f64> {
    match value {
        serde_json::Value::Number(number) => number.as_f64().filter(|v| v.is_finite()),
        serde_json::Value::String(text) => {
            text.trim().parse::<f64>().ok().filter(|v| v.is_finite())
        }
        _ => None,
    }
}

fn observation_millis(fields: &BTreeMap<String, serde_json::Value>) -> Option<u64> {
    for key in ["t_ms", "time_ms", "at_ms", "ms"] {
        if let Some(value) = fields.get(key).and_then(marker_scalar_i64)
            && value >= 0
        {
            return Some(value as u64);
        }
    }
    None
}

fn observation_truthy(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Bool(flag) => *flag,
        serde_json::Value::Number(number) => number.as_f64().is_some_and(|v| v != 0.0),
        serde_json::Value::String(text) => {
            let lower = text.trim().to_ascii_lowercase();
            matches!(
                lower.as_str(),
                "true" | "on" | "1" | "yes" | "hit" | "active" | "closed" | "fired"
            ) || lower.parse::<f64>().is_ok_and(|v| v != 0.0)
        }
        _ => false,
    }
}

fn observation_category(key: &str, singular: &str, plural: &str) -> Option<String> {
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

fn observation_position(fields: &BTreeMap<String, serde_json::Value>) -> Option<(f64, f64, f64)> {
    let x = fields
        .get("ball_x")
        .or_else(|| fields.get("ball.x"))
        .or_else(|| fields.get("x"))
        .and_then(marker_scalar_f64)?;
    let y = fields
        .get("ball_y")
        .or_else(|| fields.get("ball.y"))
        .or_else(|| fields.get("y"))
        .and_then(marker_scalar_f64)?;
    let z = fields
        .get("ball_z")
        .or_else(|| fields.get("ball.z"))
        .or_else(|| fields.get("z"))
        .and_then(marker_scalar_f64)
        .unwrap_or(0.0);
    Some((x, y, z))
}

fn observation_ball_count(fields: &BTreeMap<String, serde_json::Value>) -> Option<i64> {
    for key in ["ball_count", "balls", "ball.count"] {
        if let Some(value) = fields.get(key).and_then(marker_scalar_i64) {
            return Some(value);
        }
    }
    fields.get("ball").and_then(marker_scalar_i64)
}

struct ObservationAnalysis {
    timeline: Vec<TraceEvent>,
    timeline_truncated: bool,
    switch_hits: BTreeMap<String, u32>,
    switches: BTreeMap<String, serde_json::Value>,
    coil_fired: std::collections::BTreeSet<String>,
    coils: BTreeMap<String, serde_json::Value>,
    lamps: BTreeMap<String, serde_json::Value>,
    ball_count: Option<i64>,
    ball_state: Option<serde_json::Value>,
    latest_position: Option<(f64, f64, f64)>,
    last_observed_position: Option<(f64, f64, f64)>,
    latest_position_timestamped: bool,
    drained: bool,
}

impl ObservationAnalysis {
    fn push(&mut self, event: TraceEvent) {
        if self.timeline.len() < MAX_TIMELINE_EVENTS {
            self.timeline.push(event);
        } else {
            self.timeline_truncated = true;
        }
    }
}

fn analyze_observations(observations: &[StateObservation]) -> ObservationAnalysis {
    let mut analysis = ObservationAnalysis {
        timeline: Vec::new(),
        timeline_truncated: false,
        switch_hits: BTreeMap::new(),
        switches: BTreeMap::new(),
        coil_fired: std::collections::BTreeSet::new(),
        coils: BTreeMap::new(),
        lamps: BTreeMap::new(),
        ball_count: None,
        ball_state: None,
        latest_position: None,
        last_observed_position: None,
        latest_position_timestamped: false,
        drained: false,
    };
    let mut switch_truth: BTreeMap<String, bool> = BTreeMap::new();
    let mut coil_truth: BTreeMap<String, bool> = BTreeMap::new();
    let mut lamp_latest: BTreeMap<String, serde_json::Value> = BTreeMap::new();
    let mut ball_state_latest: Option<serde_json::Value> = None;
    let mut now_ms = 0u64;
    let tail_start = observations
        .len()
        .saturating_sub(crate::player_log::MAX_STATE_OBSERVATIONS);
    for observation in &observations[tail_start..] {
        let fields = &observation.fields;
        if let Some(millis) = observation_millis(fields) {
            now_ms = millis;
        }
        let explicit_count = observation_ball_count(fields);
        if let Some(count) = explicit_count {
            analysis.ball_count = Some(count);
        }
        for (key, value) in fields {
            if let Some(name) = observation_category(key, "switch", "switches") {
                if name == "switch" {
                    if let Some(number) = marker_scalar_i64(value)
                        && (0..=MAX_SWITCH_NUMBER).contains(&number)
                    {
                        let id = number.to_string();
                        *analysis.switch_hits.entry(id.clone()).or_insert(0) += 1;
                        analysis
                            .switches
                            .insert(id.clone(), serde_json::Value::Bool(true));
                        if switch_truth.insert(id.clone(), true) != Some(true) {
                            analysis.push(TraceEvent {
                                t_ms: now_ms,
                                kind: "switch".into(),
                                name: Some(id),
                                state: Some(serde_json::Value::Bool(true)),
                                x: None,
                                y: None,
                                z: None,
                                detail: None,
                            });
                        }
                    }
                } else {
                    let truth = observation_truthy(value);
                    analysis.switches.insert(name.clone(), value.clone());
                    if truth && !switch_truth.get(&name).copied().unwrap_or(false) {
                        *analysis.switch_hits.entry(name.clone()).or_insert(0) += 1;
                    }
                    if switch_truth.insert(name.clone(), truth) != Some(truth) {
                        analysis.push(TraceEvent {
                            t_ms: now_ms,
                            kind: "switch".into(),
                            name: Some(name),
                            state: Some(value.clone()),
                            x: None,
                            y: None,
                            z: None,
                            detail: None,
                        });
                    }
                }
            } else if let Some(name) = observation_category(key, "coil", "coils") {
                let mut target = name.clone();
                let mut fired = observation_truthy(value);
                if name == "coil"
                    && let Some(number) = marker_scalar_i64(value)
                    && (0..=MAX_SWITCH_NUMBER).contains(&number)
                {
                    target = number.to_string();
                    fired = true;
                }
                if target == "coil" {
                    continue;
                }
                analysis.coils.insert(target.clone(), value.clone());
                if fired {
                    analysis.coil_fired.insert(target.clone());
                }
                if coil_truth.insert(target.clone(), fired) != Some(fired) {
                    analysis.push(TraceEvent {
                        t_ms: now_ms,
                        kind: "coil".into(),
                        name: Some(target),
                        state: Some(value.clone()),
                        x: None,
                        y: None,
                        z: None,
                        detail: None,
                    });
                }
            } else if let Some(name) = observation_category(key, "lamp", "lamps") {
                analysis.lamps.insert(name.clone(), value.clone());
                if lamp_latest.insert(name.clone(), value.clone()).as_ref() != Some(value) {
                    analysis.push(TraceEvent {
                        t_ms: now_ms,
                        kind: "lamp".into(),
                        name: Some(name),
                        state: Some(value.clone()),
                        x: None,
                        y: None,
                        z: None,
                        detail: None,
                    });
                }
            } else if key.eq_ignore_ascii_case("ball") || key.eq_ignore_ascii_case("ball_state") {
                analysis.ball_state = Some(value.clone());
                if ball_state_latest.as_ref() != Some(value) {
                    ball_state_latest = Some(value.clone());
                    analysis.push(TraceEvent {
                        t_ms: now_ms,
                        kind: "ball".into(),
                        name: Some("ball".into()),
                        state: Some(value.clone()),
                        x: None,
                        y: None,
                        z: None,
                        detail: None,
                    });
                }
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
        if state_drained || explicit_count == Some(0) {
            analysis.ball_count = Some(0);
            analysis.latest_position = None;
            analysis.last_observed_position = None;
            analysis.latest_position_timestamped = false;
            analysis.drained = true;
        } else {
            if let Some(count) = explicit_count {
                analysis.ball_count = Some(count);
                analysis.drained = count <= 0;
            }
            if state_in_play {
                if analysis.ball_count.is_none_or(|count| count <= 0) {
                    analysis.ball_count = Some(1);
                }
                analysis.drained = false;
            }
            if let Some((x, y, z)) = observation_position(fields) {
                analysis.latest_position = Some((x, y, z));
                analysis.last_observed_position = Some((x, y, z));
                analysis.latest_position_timestamped = observation_millis(fields).is_some();
                if analysis.ball_count.is_none_or(|count| count <= 0) {
                    analysis.ball_count = Some(1);
                }
                analysis.drained = false;
                analysis.push(TraceEvent {
                    t_ms: now_ms,
                    kind: "ball".into(),
                    name: None,
                    state: Some(serde_json::Value::String("position".into())),
                    x: Some(x),
                    y: Some(y),
                    z: Some(z),
                    detail: None,
                });
            }
        }
    }
    analysis
}

fn current_state_observations(log_path: &Path, log_from: u64) -> Vec<StateObservation> {
    let (window, base) = log_window_text(log_path, log_from);
    state_observations_in_window(&window, base)
}

fn evaluate_assertion(
    step: &Step,
    observations: &[StateObservation],
    calibration: &ObservationCalibration,
) -> (
    bool,
    String,
    Option<serde_json::Value>,
    Option<serde_json::Value>,
) {
    let analysis = analyze_observations(observations);
    let mut conditions: Vec<bool> = Vec::new();
    let mut details: Vec<String> = Vec::new();
    let mut expected = serde_json::Map::new();
    let mut observed = serde_json::Map::new();
    match step.kind.as_str() {
        "expect_switch" => {
            let number = step.number.unwrap_or(0);
            let id = number.to_string();
            let hits = analysis.switch_hits.get(&id).copied().unwrap_or(0);
            let min_hits = step.min_hits.unwrap_or(1);
            let passed = hits >= min_hits;
            conditions.push(passed);
            details.push(format!(
                "switch {number} hits={hits} (min_hits={min_hits}){}",
                if passed { "" } else { " - expected more hits" }
            ));
            expected.insert("switch".into(), serde_json::json!(number));
            expected.insert("min_hits".into(), serde_json::json!(min_hits));
            observed.insert("hits".into(), serde_json::json!(hits));
        }
        "expect_coil" => {
            let number = step.number.unwrap_or(0);
            let id = number.to_string();
            let fired = analysis.coil_fired.contains(&id);
            conditions.push(fired);
            details.push(format!(
                "coil {number} fired={fired}{}",
                if fired {
                    ""
                } else {
                    " - expected coil to fire"
                }
            ));
            expected.insert("coil".into(), serde_json::json!(number));
            observed.insert("fired".into(), serde_json::json!(fired));
        }
        "expect_ball" => {
            if let Some(region) = &step.region {
                let position = analysis.latest_position;
                let inside = position.is_some_and(|(x, y, z)| {
                    x >= region.min_x
                        && x <= region.max_x
                        && y >= region.min_y
                        && y <= region.max_y
                        && region.min_z.is_none_or(|min| z >= min)
                        && region.max_z.is_none_or(|max| z <= max)
                });
                conditions.push(inside);
                details.push(format!(
                    "ball position {} inside region {}",
                    position
                        .map(|(x, y, z)| format!("({x},{y},{z})"))
                        .unwrap_or_else(|| "unobserved".into()),
                    if inside { "matched" } else { "not matched" }
                ));
                expected.insert(
                    "region".into(),
                    serde_json::json!({
                        "min_x": region.min_x, "max_x": region.max_x,
                        "min_y": region.min_y, "max_y": region.max_y,
                        "min_z": region.min_z, "max_z": region.max_z
                    }),
                );
                observed.insert(
                    "position".into(),
                    position.map_or(
                        serde_json::Value::Null,
                        |(x, y, z)| serde_json::json!({"x": x, "y": y, "z": z}),
                    ),
                );
            }
            let ball_state_text = analysis
                .ball_state
                .as_ref()
                .and_then(|value| value.as_str())
                .map(|text| text.to_ascii_lowercase());
            if let Some(drained) = step.drained {
                let explicitly_drained = analysis.drained;
                let ball_present = !explicitly_drained
                    && (analysis.ball_count.is_some_and(|count| count > 0)
                        || analysis.latest_position.is_some()
                        || ball_state_text.as_deref().is_some_and(|state| {
                            matches!(state, "in_play" | "playing" | "kick" | "live")
                        }));
                let passed = if drained {
                    explicitly_drained
                } else {
                    ball_present
                };
                conditions.push(passed);
                details.push(format!(
                    "drained={drained} observed ball_count={:?} state={:?}",
                    analysis.ball_count, analysis.ball_state
                ));
                expected.insert("drained".into(), serde_json::json!(drained));
                observed.insert(
                    "drained".into(),
                    serde_json::json!(if drained {
                        explicitly_drained
                    } else {
                        !explicitly_drained && ball_present
                    }),
                );
            }
            if let Some(not_stuck) = step.not_stuck {
                let summary = summarize_state_observations(observations, 0, calibration);
                let ball_evidence = !analysis.drained
                    && analysis.latest_position.is_some()
                    && analysis.latest_position_timestamped;
                let passed = if not_stuck {
                    ball_evidence && !summary.stuck_ball.detected
                } else {
                    summary.stuck_ball.detected
                };
                conditions.push(passed);
                details.push(format!(
                    "not_stuck={not_stuck} detected={} stationary_ms={:?} samples={}",
                    summary.stuck_ball.detected,
                    summary.stuck_ball.stationary_ms,
                    summary.stuck_ball.samples
                ));
                expected.insert("not_stuck".into(), serde_json::json!(not_stuck));
                observed.insert(
                    "stuck_ball_detected".into(),
                    serde_json::json!(summary.stuck_ball.detected),
                );
            }
            observed.insert(
                "ball_count".into(),
                analysis
                    .ball_count
                    .map_or(serde_json::Value::Null, |value| serde_json::json!(value)),
            );
        }
        "stuck_ball" => {
            let threshold = step.ms.unwrap_or(calibration.stuck_ball_ms);
            let mut strict = *calibration;
            strict.stuck_ball_ms = threshold;
            let summary = summarize_state_observations(observations, 0, &strict);
            let ball_evidence = summary.stuck_ball.samples > 0;
            let passed = ball_evidence && !summary.stuck_ball.detected;
            conditions.push(passed);
            if ball_evidence {
                details.push(format!(
                    "stuck ball detected={} stationary_ms={:?} threshold_ms={threshold}",
                    summary.stuck_ball.detected, summary.stuck_ball.stationary_ms
                ));
            } else {
                details.push(format!(
                    "no timestamped ball position evidence for stuck_ball (need VPX_MCP_STATE markers with ball_count>0, ball_x/ball_y and t_ms); threshold_ms={threshold}"
                ));
            }
            expected.insert("stuck".into(), serde_json::json!(false));
            expected.insert("threshold_ms".into(), serde_json::json!(threshold));
            observed.insert(
                "detected".into(),
                serde_json::json!(summary.stuck_ball.detected),
            );
            observed.insert("ball_evidence".into(), serde_json::json!(ball_evidence));
            observed.insert(
                "samples".into(),
                serde_json::json!(summary.stuck_ball.samples),
            );
            observed.insert(
                "stationary_ms".into(),
                summary
                    .stuck_ball
                    .stationary_ms
                    .map_or(serde_json::Value::Null, |value| serde_json::json!(value)),
            );
        }
        _ => {
            conditions.push(false);
            details.push(format!("unsupported assertion '{}'", step.kind));
        }
    }
    let passed = !conditions.is_empty() && conditions.iter().all(|passed| *passed);
    (
        passed,
        details.join("; "),
        Some(serde_json::Value::Object(expected)),
        Some(serde_json::Value::Object(observed)),
    )
}

fn run_assertion_step(
    step: &Step,
    log_path: &Path,
    log_from: u64,
    calibration: &ObservationCalibration,
    timeout: Duration,
    child: &mut Child,
) -> (Outcome, AssertionFinding) {
    let start = Instant::now();
    let is_stuck_ball = step.kind == "stuck_ball";
    loop {
        let observations = current_state_observations(log_path, log_from);
        let (passed, detail, expected, observed) =
            evaluate_assertion(step, &observations, calibration);
        let window_elapsed = start.elapsed() >= timeout;
        if passed && (!is_stuck_ball || window_elapsed) {
            let detail = if is_stuck_ball {
                format!(
                    "{detail}; no stuck ball detected over the {} ms window",
                    timeout.as_millis()
                )
            } else {
                detail
            };
            return (
                Outcome::ok(format!("{}: {detail}", step.kind)),
                AssertionFinding {
                    step_id: step.id.clone(),
                    kind: step.kind.clone(),
                    passed: true,
                    detail,
                    expected,
                    observed,
                },
            );
        }
        if let Ok(Some(status)) = child.try_wait() {
            if is_stuck_ball && passed {
                return (
                    Outcome::ok(format!("{}: {detail}", step.kind)),
                    AssertionFinding {
                        step_id: step.id.clone(),
                        kind: step.kind.clone(),
                        passed: true,
                        detail,
                        expected,
                        observed,
                    },
                );
            }
            let detail = format!(
                "{detail}; player exited with {} before the assertion was satisfied",
                status
                    .code()
                    .map_or_else(|| "no code".to_string(), |code| code.to_string())
            );
            return (
                Outcome::failed(detail.clone()),
                AssertionFinding {
                    step_id: step.id.clone(),
                    kind: step.kind.clone(),
                    passed: false,
                    detail,
                    expected,
                    observed,
                },
            );
        }
        if window_elapsed {
            let detail = format!("timeout after {} ms: {detail}", timeout.as_millis());
            return (
                Outcome::failed(detail.clone()),
                AssertionFinding {
                    step_id: step.id.clone(),
                    kind: step.kind.clone(),
                    passed: false,
                    detail,
                    expected,
                    observed,
                },
            );
        }
        let remaining = timeout.saturating_sub(start.elapsed());
        std::thread::sleep(remaining.min(Duration::from_millis(25)));
    }
}

fn has_capture_state_controls(request: &Request) -> bool {
    request.steps.iter().any(|step| {
        step.kind == "capture"
            && (step.forced_lamps.is_some()
                || step.forced_gi.is_some()
                || step.forced_solenoids.is_some()
                || step.pov.is_some())
    })
}

fn control_value_text(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Bool(flag) => flag.to_string(),
        serde_json::Value::Number(number) => number.to_string(),
        serde_json::Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn forced_state_text(setting: &ForcedStateSetting) -> String {
    let mut values = BTreeMap::new();
    match setting {
        ForcedStateSetting::Map(map) => {
            for (key, value) in map {
                if let Ok(index) = key.parse::<i64>() {
                    values.insert(index, control_value_text(value));
                }
            }
        }
        ForcedStateSetting::List(entries) => {
            for entry in entries {
                values.insert(entry.index, control_value_text(&entry.value));
            }
        }
    }
    values
        .into_iter()
        .map(|(index, value)| format!("{index}:{value}"))
        .collect::<Vec<_>>()
        .join(",")
}

fn capture_state_marker(step: &Step) -> Option<String> {
    let mut marker = format!("VPX_MCP_FORCED_STATE step={} planned=true", step.id);
    let mut any = false;
    if let Some(lamps) = &step.forced_lamps {
        marker.push_str(&format!(" forced_lamps={}", forced_state_text(lamps)));
        any = true;
    }
    if let Some(gi) = &step.forced_gi {
        marker.push_str(&format!(" forced_gi={}", forced_state_text(gi)));
        any = true;
    }
    if let Some(solenoids) = &step.forced_solenoids {
        let list = solenoids
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join(",");
        marker.push_str(&format!(" forced_solenoids={list}"));
        any = true;
    }
    if let Some(pov) = &step.pov {
        let values = pov
            .iter()
            .map(|(key, value)| format!("{key}={}", control_value_text(value)))
            .collect::<Vec<_>>()
            .join(",");
        marker.push_str(&format!(" pov={values}"));
        any = true;
    }
    any.then_some(marker)
}

fn capture_state_control_markers(request: &Request) -> Vec<(String, String)> {
    request
        .steps
        .iter()
        .filter(|step| step.kind == "capture")
        .filter_map(|step| capture_state_marker(step).map(|marker| (step.id.clone(), marker)))
        .collect()
}

fn state_control_driver_snippet(markers: &[(String, String)]) -> String {
    let mut snippet = String::from(
        "' vpx-mcp generated capture state-control diagnostics (injected_diagnostics)\r\n' These markers record PLANNED forced lamp/GI/solenoid/POV state for capture diagnostics.\r\n' They are not observations of player state; this generated driver only logs the planned markers.\r\nSub VpxMcpCaptureStateDiagnostics()\r\n  On Error Resume Next\r\n",
    );
    for (_, marker) in markers {
        let escaped = marker.replace('"', "\"\"");
        snippet.push_str(&format!("  LogMsg \"{escaped}\"\r\n"));
    }
    snippet.push_str("End Sub\r\nVpxMcpCaptureStateDiagnostics\r\n");
    snippet
}

/// Injects `LogMsg "<marker>"` as the first statement inside matching existing
/// `Sub <name>`/`Sub <name>(...)` definitions, case-insensitively. Returns the
/// rewritten script, injected sub names and missing sub names.
fn inject_handler_probes(
    script: &str,
    probes: &[HandlerProbe],
) -> (String, Vec<String>, Vec<String>) {
    if probes.is_empty() {
        return (script.to_string(), Vec::new(), Vec::new());
    }
    let newline = if script.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut insertions: BTreeMap<usize, Vec<(usize, String)>> = BTreeMap::new();
    let mut injected = Vec::new();
    let mut missing = Vec::new();
    for (order, probe) in probes.iter().enumerate() {
        let pattern = format!(
            r"(?im)^[ \t]*Sub[ \t]+{}(?:[ \t]*\([^)\r\n]*\))?[ \t]*(?:'[^\r\n]*)?(?:\r?\n|$)",
            regex::escape(&probe.sub)
        );
        let regex = regex::Regex::new(&pattern).expect("valid handler probe regex");
        if let Some(found) = regex.find(script) {
            let matched = found.as_str();
            let line = if matched.ends_with('\n') {
                format!("  LogMsg \"{}\"{newline}", probe.marker)
            } else {
                format!("{newline}  LogMsg \"{}\"{newline}", probe.marker)
            };
            insertions
                .entry(found.end())
                .or_default()
                .push((order, line));
            if !injected
                .iter()
                .any(|name: &String| name.eq_ignore_ascii_case(&probe.sub))
            {
                injected.push(probe.sub.clone());
            }
        } else if !missing
            .iter()
            .any(|name: &String| name.eq_ignore_ascii_case(&probe.sub))
        {
            missing.push(probe.sub.clone());
        }
    }
    if insertions.is_empty() {
        return (script.to_string(), injected, missing);
    }
    let mut result = String::with_capacity(script.len() + insertions.len() * 32);
    let mut cursor = 0usize;
    for (offset, mut lines) in insertions {
        result.push_str(&script[cursor..offset]);
        lines.sort_by_key(|(order, _)| *order);
        for (_, line) in lines {
            result.push_str(&line);
        }
        cursor = offset;
    }
    result.push_str(&script[cursor..]);
    (result, injected, missing)
}

fn has_declarative_driver_steps(request: &Request) -> bool {
    request
        .steps
        .iter()
        .any(|step| matches!(step.kind.as_str(), "ball_inject" | "switch_pulse"))
}

fn declarative_driver_snippet(control_path: &Path, log_path: &Path) -> String {
    let escaped = control_path.display().to_string().replace('"', "\"\"");
    let log_escaped = log_path.display().to_string().replace('"', "\"\"");
    format!(
        r#"' vpx-mcp generated declarative step driver (WF-10)
' Bounded control file: {escaped}
' Bounded state log: {log_escaped}
' Commands appended by the session: BALL_INJECT|x|y|vx|vy|vz or SWITCH_PULSE|n|ms.
' The self-driver working copy also contains the Timer VpxMcpDeclarativeTimer
' (50 ms) and invisible Kicker VpxMcpBallKicker added by vpx-mcp.
Const VpxMcpControlFile = "{escaped}"
Const VpxMcpStateLog = "{log_escaped}"
Const VpxMcpMaxPulses = 64
Const VpxMcpMaxStateWrites = 200
Dim VpxMcpProcessedLines, VpxMcpPulseCount, VpxMcpStateWrites, VpxMcpReleasedCount
Dim VpxMcpPulseSwitch(VpxMcpMaxPulses), VpxMcpPulseUntil(VpxMcpMaxPulses)
Dim VpxMcpReleasedSwitch(VpxMcpMaxPulses)
VpxMcpProcessedLines = 0
VpxMcpPulseCount = 0
VpxMcpStateWrites = 0
VpxMcpReleasedCount = 0

Sub VpxMcpDeclarativeTimer_Timer()
  On Error Resume Next
  Dim fso, ts, line, parts, idx, i, r, alreadyReleased
  Dim releasedSwitch, stillActive
  i = VpxMcpPulseCount - 1
  Do While i >= 0
    If Timer >= VpxMcpPulseUntil(i) Then
      releasedSwitch = VpxMcpPulseSwitch(i)
      idx = i
      Do While idx < VpxMcpPulseCount - 1
        VpxMcpPulseSwitch(idx) = VpxMcpPulseSwitch(idx + 1)
        VpxMcpPulseUntil(idx) = VpxMcpPulseUntil(idx + 1)
        idx = idx + 1
      Loop
      VpxMcpPulseCount = VpxMcpPulseCount - 1
      stillActive = False
      For r = 0 To VpxMcpPulseCount - 1
        If VpxMcpPulseSwitch(r) = releasedSwitch Then stillActive = True
      Next
      If Not stillActive Then
        Controller.Switch(releasedSwitch) = False
        alreadyReleased = False
        For r = 0 To VpxMcpReleasedCount - 1
          If VpxMcpReleasedSwitch(r) = releasedSwitch Then alreadyReleased = True
        Next
        If Not alreadyReleased And VpxMcpReleasedCount < VpxMcpMaxPulses Then
          VpxMcpReleasedSwitch(VpxMcpReleasedCount) = releasedSwitch
          VpxMcpReleasedCount = VpxMcpReleasedCount + 1
        End If
      End If
    End If
    i = i - 1
  Loop
  Set fso = CreateObject("Scripting.FileSystemObject")
  If fso.FileExists(VpxMcpControlFile) Then
    Set ts = fso.OpenTextFile(VpxMcpControlFile, 1, False)
    idx = 0
    Do While Not ts.AtEndOfStream
      line = ts.ReadLine
      idx = idx + 1
      If idx > VpxMcpProcessedLines Then
        VpxMcpProcessedLines = idx
        parts = Split(line, "|")
        If UBound(parts) >= 1 Then
          If parts(0) = "BALL_INJECT" And UBound(parts) >= 5 Then
            VpxMcpBallInject CDbl(parts(1)), CDbl(parts(2)), CDbl(parts(3)), CDbl(parts(4)), CDbl(parts(5))
          ElseIf parts(0) = "SWITCH_PULSE" And UBound(parts) >= 2 Then
            VpxMcpSwitchPulse CInt(parts(1)), CLng(parts(2))
          End If
        End If
      End If
    Loop
    ts.Close
  End If
  VpxMcpEmitState
End Sub

Sub VpxMcpEmitState()
  If VpxMcpStateWrites >= VpxMcpMaxStateWrites Then Exit Sub
  On Error Resume Next
  Dim balls, ball, count, bx, by, bz, ms, line, i, j, k
  Dim emitted(VpxMcpMaxPulses), emittedCount, releasedEmitted, duplicate
  Dim fso, ts
  count = 0
  bx = 0
  by = 0
  bz = 0
  Set balls = GetBalls
  If Not balls Is Nothing Then
    count = balls.Count
    If count > 0 Then
      Set ball = balls.Item(0)
      If Not ball Is Nothing Then
        bx = ball.X
        by = ball.Y
        bz = ball.Z
      End If
    End If
  End If
  If count < 0 Then count = 0
  ms = CLng(Timer * 1000)
  line = "VPX_MCP_STATE ball_count=" & count & " t_ms=" & ms
  If count > 0 Then
    line = line & " ball=in_play ball_x=" & VpxMcpNum(bx) & " ball_y=" & VpxMcpNum(by) & " ball_z=" & VpxMcpNum(bz)
  Else
    line = line & " ball=drained"
  End If
  emittedCount = 0
  releasedEmitted = 0
  ' Active pulses take precedence over pending release markers for the same switch.
  For i = 0 To VpxMcpPulseCount - 1
    If emittedCount < 8 Then
      duplicate = False
      For j = 0 To emittedCount - 1
        If emitted(j) = VpxMcpPulseSwitch(i) Then duplicate = True
      Next
      If Not duplicate Then
        line = line & " switch." & VpxMcpPulseSwitch(i) & "=true"
        emitted(emittedCount) = VpxMcpPulseSwitch(i)
        emittedCount = emittedCount + 1
      End If
    End If
  Next
  For i = 0 To VpxMcpReleasedCount - 1
    If releasedEmitted < 4 And emittedCount < 8 Then
      duplicate = False
      For j = 0 To emittedCount - 1
        If emitted(j) = VpxMcpReleasedSwitch(i) Then duplicate = True
      Next
      If Not duplicate Then
        line = line & " switch." & VpxMcpReleasedSwitch(i) & "=false"
        emitted(emittedCount) = VpxMcpReleasedSwitch(i)
        emittedCount = emittedCount + 1
      End If
      releasedEmitted = releasedEmitted + 1
    End If
  Next
  If releasedEmitted > 0 Then
    k = 0
    For i = releasedEmitted To VpxMcpReleasedCount - 1
      VpxMcpReleasedSwitch(k) = VpxMcpReleasedSwitch(i)
      k = k + 1
    Next
    VpxMcpReleasedCount = k
  End If
  Set fso = CreateObject("Scripting.FileSystemObject")
  Set ts = fso.OpenTextFile(VpxMcpStateLog, 8, True)
  ts.WriteLine line
  ts.Close
  VpxMcpStateWrites = VpxMcpStateWrites + 1
End Sub

Function VpxMcpNum(value)
  VpxMcpNum = Replace(CStr(value), ",", ".")
End Function

Sub VpxMcpBallInject(x, y, vx, vy, vz)
  On Error Resume Next
  Dim ball
  VpxMcpBallKicker.Enabled = False
  VpxMcpBallKicker.X = x
  VpxMcpBallKicker.Y = y
  Set ball = VpxMcpBallKicker.CreateSizedBallWithMass(25, 1)
  If ball Is Nothing Then
    Set ball = VpxMcpBallKicker.CreateBall()
  End If
  If Not ball Is Nothing Then
    ball.X = x
    ball.Y = y
    ball.VelX = vx
    ball.VelY = vy
    ball.VelZ = vz
  End If
End Sub

Sub VpxMcpSwitchPulse(n, ms)
  On Error Resume Next
  Dim r, k
  If ms < 1 Then ms = 1
  If VpxMcpPulseCount < VpxMcpMaxPulses Then
    Controller.Switch(n) = True
    k = 0
    For r = 0 To VpxMcpReleasedCount - 1
      If VpxMcpReleasedSwitch(r) <> n Then
        VpxMcpReleasedSwitch(k) = VpxMcpReleasedSwitch(r)
        k = k + 1
      End If
    Next
    VpxMcpReleasedCount = k
    VpxMcpPulseSwitch(VpxMcpPulseCount) = n
    VpxMcpPulseUntil(VpxMcpPulseCount) = Timer + (ms / 1000.0)
    VpxMcpPulseCount = VpxMcpPulseCount + 1
  Else
    Controller.Switch(n) = False
  End If
End Sub
"#
    )
}

fn queue_driver_command(path: &Path, line: &str) -> Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| {
            format!(
                "Cannot open declarative driver control file {}",
                path.display()
            )
        })?;
    file.write_all(format!("{line}\r\n").as_bytes())
        .with_context(|| {
            format!(
                "Cannot write declarative driver control file {}",
                path.display()
            )
        })
}

fn send_key_edge(
    pid: u32,
    name: &str,
    scancode: u16,
    down: bool,
    delivery: KeyDelivery,
) -> Outcome {
    let edge = if down { "key_down" } else { "key_up" };
    match delivery {
        KeyDelivery::SendInput => {
            let focus_note =
                match crate::win32::find_window(pid) {
                    Some(window) if crate::win32::focus_window(window.handle) => {
                        "to the player window".to_string()
                    }
                    Some(_) => "to the foreground window; the player window could not be focused"
                        .to_string(),
                    None => "to the foreground window; no player window was found for the pid"
                        .to_string(),
                };
            if let Err(error) = crate::win32::send_scancode(scancode, !down) {
                return Outcome::failed(format!("{error:#}"));
            }
            Outcome::ok(format!(
                "delivery sendinput: {edge} {name} (scancode {scancode:#04x}) {focus_note}; SendInput does not guarantee the player is foreground"
            ))
        }
        KeyDelivery::PostMessage => {
            let Some(window) = crate::win32::find_window(pid) else {
                return Outcome::failed(format!(
                    "postmessage key delivery for {edge} {name} (scancode {scancode:#04x}) needs the player window, but no visible window was found for pid {pid}"
                ));
            };
            if let Err(error) = crate::win32::post_key_scancode(window.handle, scancode, !down) {
                return Outcome::failed(format!("postmessage key delivery: {error:#}"));
            }
            Outcome::ok(format!(
                "delivery postmessage: {edge} {name} (scancode {scancode:#04x}) to window '{}'; neither sendinput nor postmessage guarantees the player is foreground",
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

fn is_symlink_or_reparse(metadata: &std::fs::Metadata) -> bool {
    metadata.file_type().is_symlink() || {
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            metadata.file_attributes() & 0x400 != 0
        }
        #[cfg(not(windows))]
        {
            false
        }
    }
}

/// Resolves a fixture snapshot path safely and reads its bounded bytes.
fn resolve_fixture_snapshot(
    fixture: &ResolvedFixture,
    out_root: &Path,
) -> Result<(PathBuf, Vec<u8>, String)> {
    let raw = match (&fixture.path, &fixture.name) {
        (Some(path), _) => PathBuf::from(path),
        (None, Some(name)) => PathBuf::from("nvram-fixtures").join(format!("{name}.nv")),
        (None, None) => bail!("nvram_fixture needs a snapshot path or name"),
    };
    let raw_text = raw.to_string_lossy().into_owned();
    let absolute = path_looks_absolute(&raw_text);
    let base = if let Some(root) = &fixture.root {
        let root_path = PathBuf::from(root);
        if !root_path.exists() {
            bail!("nvram_fixture.root {} does not exist", root_path.display());
        }
        let canonical = dunce::canonicalize(&root_path).with_context(|| {
            format!("Cannot resolve nvram_fixture.root {}", root_path.display())
        })?;
        if !canonical.is_dir() {
            bail!(
                "nvram_fixture.root {} is not a directory",
                canonical.display()
            );
        }
        Some(canonical)
    } else if !absolute {
        if !out_root.exists() {
            bail!(
                "session output root {} does not exist; cannot resolve nvram_fixture snapshot '{}'",
                out_root.display(),
                raw_text
            );
        }
        Some(dunce::canonicalize(out_root).with_context(|| {
            format!("Cannot resolve session output root {}", out_root.display())
        })?)
    } else {
        None
    };
    let joined = if absolute {
        raw.clone()
    } else {
        base.as_ref()
            .expect("relative fixture path has a base root")
            .join(&raw)
    };
    let metadata = std::fs::symlink_metadata(&joined).with_context(|| {
        format!(
            "nvram_fixture snapshot '{}' does not exist or cannot be read",
            joined.display()
        )
    })?;
    if is_symlink_or_reparse(&metadata) || !metadata.file_type().is_file() {
        bail!(
            "nvram_fixture snapshot '{}' must be a regular file (symlinks and reparse points are refused)",
            joined.display()
        );
    }
    if metadata.len() == 0 || metadata.len() > MAX_NVRAM_BYTES {
        bail!(
            "nvram_fixture snapshot '{}' must be between 1 and {MAX_NVRAM_BYTES} bytes",
            joined.display()
        );
    }
    let canonical = dunce::canonicalize(&joined)
        .with_context(|| format!("Cannot resolve nvram_fixture snapshot {}", joined.display()))?;
    if let Some(base) = &base
        && !canonical.starts_with(base)
    {
        bail!(
            "nvram_fixture snapshot '{}' escapes the allowed root {}",
            canonical.display(),
            base.display()
        );
    }
    let bytes = std::fs::read(&canonical)
        .with_context(|| format!("Cannot read nvram_fixture snapshot {}", canonical.display()))?;
    if bytes.is_empty() || bytes.len() as u64 > MAX_NVRAM_BYTES {
        bail!(
            "nvram_fixture snapshot '{}' must be between 1 and {MAX_NVRAM_BYTES} bytes",
            canonical.display()
        );
    }
    let sha256 = sha256_bytes(&bytes);
    Ok((canonical, bytes, sha256))
}

struct PreparedNvramFixture {
    evidence: NvramFixtureEvidence,
    pending_write: Option<(PathBuf, Vec<u8>)>,
}

fn prepare_nvram_fixture(
    request: &Request,
    target: &NvramTarget,
    out_root: &Path,
) -> Result<Option<PreparedNvramFixture>> {
    let Some(fixture) = resolve_fixture_request(request)? else {
        return Ok(None);
    };
    let (snapshot_path, bytes, snapshot_sha256) = resolve_fixture_snapshot(&fixture, out_root)?;
    let snapshot = snapshot_path.display().to_string();
    let snapshot_bytes = bytes.len() as u64;
    let Some(target_path) = &target.path else {
        return Ok(Some(PreparedNvramFixture {
            evidence: NvramFixtureEvidence {
                name: fixture.name,
                mode: fixture.mode.to_string(),
                state: "unavailable".into(),
                snapshot: Some(snapshot),
                snapshot_sha256: Some(snapshot_sha256),
                snapshot_bytes: Some(snapshot_bytes),
                target: None,
                credit_state: "unavailable".into(),
                start_state: "unavailable".into(),
            },
            pending_write: None,
        }));
    };
    if let Ok(metadata) = std::fs::symlink_metadata(target_path)
        && (is_symlink_or_reparse(&metadata) || !metadata.file_type().is_file())
    {
        bail!(
            "nvram_fixture target {} must be a regular file (symlinks, reparse points and directories are refused)",
            target_path.display()
        );
    }
    if fixture.mode == "seed" && target_path.is_file() {
        return Ok(Some(PreparedNvramFixture {
            evidence: NvramFixtureEvidence {
                name: fixture.name,
                mode: fixture.mode.to_string(),
                state: "skipped".into(),
                snapshot: Some(snapshot),
                snapshot_sha256: Some(snapshot_sha256),
                snapshot_bytes: Some(snapshot_bytes),
                target: Some(target_path.display().to_string()),
                credit_state: "unknown".into(),
                start_state: "unknown".into(),
            },
            pending_write: None,
        }));
    }
    Ok(Some(PreparedNvramFixture {
        evidence: NvramFixtureEvidence {
            name: fixture.name,
            mode: fixture.mode.to_string(),
            state: "applied".into(),
            snapshot: Some(snapshot),
            snapshot_sha256: Some(snapshot_sha256),
            snapshot_bytes: Some(snapshot_bytes),
            target: Some(target_path.display().to_string()),
            credit_state: "unknown".into(),
            start_state: "unknown".into(),
        },
        pending_write: Some((target_path.clone(), bytes)),
    }))
}

fn write_nvram_atomic(target_path: &Path, bytes: &[u8]) -> Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);
    let parent = target_path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = target_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("nvram");
    let mut temp_path = None;
    let mut temp_file = None;
    for attempt in 0..1000u64 {
        let token = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(
            ".{file_name}.vpx-mcp-{}-{token}-{attempt}.tmp",
            std::process::id()
        ));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => {
                temp_path = Some(candidate);
                temp_file = Some(file);
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(error).with_context(|| {
                    format!(
                        "nvram_fixture could not create temporary NVRAM file in {}",
                        parent.display()
                    )
                });
            }
        }
    }
    let temp_path = temp_path.context("nvram_fixture could not allocate a temporary NVRAM file")?;
    let mut temp_file = temp_file.expect("temporary path has a file");
    let write_result = (|| -> Result<()> {
        temp_file
            .write_all(bytes)
            .with_context(|| format!("nvram_fixture could not write {}", temp_path.display()))?;
        temp_file
            .sync_all()
            .with_context(|| format!("nvram_fixture could not sync {}", temp_path.display()))?;
        drop(temp_file);
        crate::win32::replace_file(&temp_path, target_path).with_context(|| {
            format!(
                "nvram_fixture could not atomically replace {}",
                target_path.display()
            )
        })
    })();
    if write_result.is_err() {
        let _ = std::fs::remove_file(&temp_path);
    }
    write_result
}

fn apply_nvram_fixture(
    plan: &mut PreparedNvramFixture,
) -> Result<Option<(PathBuf, Option<Vec<u8>>)>> {
    let Some((target_path, bytes)) = plan.pending_write.take() else {
        return Ok(None);
    };
    let original = if target_path.is_file() {
        Some(std::fs::read(&target_path).with_context(|| {
            format!(
                "Cannot preserve existing NVRAM target {} before restore",
                target_path.display()
            )
        })?)
    } else {
        None
    };
    if let Some(parent) = target_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).with_context(|| {
            format!(
                "nvram_fixture could not create target directory {}",
                parent.display()
            )
        })?;
    }
    if let Err(error) = write_nvram_atomic(&target_path, &bytes) {
        // Best effort to restore the original if a replace/write partially touched it.
        if let Some(original_bytes) = &original {
            if let Err(restore_error) = write_nvram_atomic(&target_path, original_bytes) {
                return Err(error).context(format!(
                    "additionally could not restore original NVRAM {}: {restore_error:#}",
                    target_path.display()
                ));
            }
        } else {
            let _ = std::fs::remove_file(&target_path);
        }
        return Err(error);
    }
    Ok(Some((target_path, original)))
}

fn restore_nvram_target(saved: &mut Option<(PathBuf, Option<Vec<u8>>)>) -> Result<()> {
    let Some((path, original)) = saved.take() else {
        return Ok(());
    };
    match original {
        Some(bytes) => write_nvram_atomic(&path, &bytes)
            .with_context(|| format!("Cannot restore original NVRAM target {}", path.display())),
        None => match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error)
                .with_context(|| format!("Cannot remove fixture-created NVRAM {}", path.display())),
        },
    }
}

fn restore_after_failure(
    saved: &mut Option<(PathBuf, Option<Vec<u8>>)>,
    error: anyhow::Error,
) -> anyhow::Error {
    match restore_nvram_target(saved) {
        Ok(()) => error,
        Err(restore_error) => error.context(format!(
            "additionally failed to restore the original NVRAM target: {restore_error:#}"
        )),
    }
}

fn generated_background_driver() -> String {
    "' vpx-mcp generated background self-driver\r\n' Emit VPX_MCP_STATE markers from table hooks/timers as needed.\r\nSub VpxMcpBackgroundDriver()\r\nEnd Sub\r\n".to_string()
}

struct PreparedBackground {
    evidence: BackgroundEvidence,
    args: Vec<String>,
    frames: Option<u32>,
    every_ms: Option<u64>,
    capture_window: String,
}

fn prepare_background(
    config: Option<&ResolvedBackground>,
    table: &Path,
    out_root: &Path,
) -> Result<Option<PreparedBackground>> {
    let Some(config) = config else {
        return Ok(None);
    };
    let mut preference_dir = None;
    let mut ini = None;
    let mut args = Vec::new();
    if config.isolate_preferences {
        let root = if out_root.exists() {
            dunce::canonicalize(out_root).with_context(|| {
                format!("Cannot resolve session output root {}", out_root.display())
            })?
        } else {
            std::fs::create_dir_all(out_root).with_context(|| {
                format!("Cannot create session output root {}", out_root.display())
            })?;
            dunce::canonicalize(out_root).with_context(|| {
                format!("Cannot resolve session output root {}", out_root.display())
            })?
        };
        let base = root.join("background");
        std::fs::create_dir_all(&base)
            .with_context(|| format!("Cannot create background folder {}", base.display()))?;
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
        let directory = chosen.context("Cannot allocate a fresh background working folder")?;
        let prefs = directory.join("prefs");
        std::fs::create_dir_all(&prefs)
            .with_context(|| format!("Cannot create background preferences {}", prefs.display()))?;
        let ini_path = directory.join("VPinballX.ini");
        write_fresh_bytes(&ini_path, b"[Player]\r\n")
            .with_context(|| format!("Cannot create background ini {}", ini_path.display()))?;
        args.push("-PrefPath".to_string());
        args.push(prefs.display().to_string());
        args.push("-Ini".to_string());
        args.push(ini_path.display().to_string());
        preference_dir = Some(prefs.display().to_string());
        ini = Some(ini_path.display().to_string());
    }
    let mut env = BTreeMap::new();
    if config.sdl_offscreen {
        env.insert("SDL_VIDEODRIVER".to_string(), "offscreen".to_string());
        env.insert("SDL_RENDER_DRIVER".to_string(), "software".to_string());
    }
    let evidence = BackgroundEvidence {
        mode: config.mode.to_string(),
        isolated_preferences: config.isolate_preferences,
        preference_dir,
        ini,
        window_hidden: config.window_hidden,
        sdl_offscreen: config.sdl_offscreen,
        self_driver_required: config.require_self_driver,
        foreground_key_injection: false,
        compatibility: "unverified".to_string(),
        env,
    };
    Ok(Some(PreparedBackground {
        evidence,
        args,
        frames: config.frames,
        every_ms: config.every_ms,
        capture_window: config.window.clone(),
    }))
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
    let base = match step.kind.as_str() {
        "wait_log" | "wait_window" => step.timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS),
        "key" | "key_down" | "key_up" => step.hold_ms.unwrap_or(DEFAULT_HOLD_MS),
        "wait" => step.ms.unwrap_or(0),
        "switch" | "switch_pulse" => step
            .ms
            .unwrap_or(DEFAULT_PULSE_MS)
            .max(step.timeout_ms.unwrap_or(0)),
        "ball_inject" => 1_000,
        "expect_switch" | "expect_coil" | "expect_ball" => {
            step.timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS)
        }
        "stuck_ball" => step.ms.unwrap_or(0),
        "capture" => {
            let frames = u64::from(step.frames.unwrap_or(1));
            let every = step.every_ms.unwrap_or(DEFAULT_EVERY_MS);
            frames.saturating_mul(every)
        }
        _ => 0,
    };
    let capture = step
        .capture
        .as_ref()
        .map(|capture| {
            let frames = u64::from(capture.frames.unwrap_or(1));
            let every = capture.every_ms.unwrap_or(DEFAULT_EVERY_MS);
            frames.saturating_mul(every)
        })
        .unwrap_or(0);
    base.saturating_add(capture)
}

/// The scenario a runtime receipt is checked against: the steps the request
/// planned, with cumulative deadlines from the request's own times.
///
/// It is built from the request, never from what the session observed, so
/// `--runtime-receipt` still compares a plan with a run instead of confirming
/// the run against itself.
pub fn scenario(request: &Request) -> Result<crate::runtime_receipt::Scenario> {
    let mut expanded = request.clone();
    expand_macros(&mut expanded)?;
    let request = &expanded;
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
            "key" | "key_down" | "key_up" => ("input", step.name.clone().unwrap_or_default(), None),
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
            "ball_inject" => ("input", "ball_inject".to_string(), None),
            "switch_pulse" => {
                let number = step
                    .number
                    .with_context(|| format!("switch_pulse step '{}' needs n", step.id))?;
                ("input", format!("switch.{number}"), Some(1))
            }
            "expect_switch" | "expect_coil" | "expect_ball" | "stuck_ball" => {
                ("observation", step.id.clone(), Some(1))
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

fn command_line(exe: &Path, table: &Path, extra_args: &[String]) -> String {
    let mut parts = vec![
        quote_arg(&exe.display().to_string()),
        "-Play".to_string(),
        quote_arg(&table.display().to_string()),
    ];
    for arg in extra_args {
        parts.push(quote_arg(arg));
    }
    parts.join(" ")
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
    control_file: Option<PathBuf>,
    handler_probes: Option<HandlerProbeReport>,
}

/// Prepares a fresh working copy of `table` under `out_root/self-driver/`
/// with a `<copy>.vbs` sidecar containing the original embedded script
/// followed by the requested driver snippet. The source table is only read.
fn prepare_self_driver(
    request: &Request,
    table: &Path,
    out_root: &Path,
    log_path: &Path,
) -> Result<Option<PreparedSelfDriver>> {
    let background = resolve_background(request)?;
    let declarative_steps = has_declarative_driver_steps(request);
    let state_control_markers = capture_state_control_markers(request);
    let has_state_controls = !state_control_markers.is_empty();
    let has_probes = !request.handler_probes.is_empty();
    let (mode, mut snippet) = match (&request.self_driver, &request.self_driver_file) {
        (None, None) => {
            if let Some(config) = background.as_ref() {
                if config.require_self_driver {
                    bail!(
                        "background.require_self_driver requires self_driver or self_driver_file; provide a bounded VBScript driver snippet"
                    );
                }
                ("generated", generated_background_driver())
            } else if declarative_steps || has_state_controls || has_probes {
                ("generated", String::new())
            } else {
                return Ok(None);
            }
        }
        (Some(text), None) => ("inline", text.clone()),
        (None, Some(relative)) => {
            let root = if out_root.exists() {
                dunce::canonicalize(out_root).map_err(|error| {
                    invalid_error(format!(
                        "Cannot resolve session output root {}: {error:#}",
                        out_root.display()
                    ))
                })?
            } else {
                return Err(invalid_error(format!(
                    "session output root {} does not exist; cannot resolve self_driver_file '{}'",
                    out_root.display(),
                    relative
                )));
            };
            let path = dunce::canonicalize(root.join(relative)).map_err(|error| {
                invalid_error(format!(
                    "self_driver_file '{}' does not exist under {}: {error:#}",
                    relative,
                    root.display()
                ))
            })?;
            if !path.starts_with(&root) {
                return Err(invalid_error(format!(
                    "self_driver_file '{relative}' escapes the session output root"
                )));
            }
            let metadata = std::fs::metadata(&path).map_err(|error| {
                invalid_error(format!(
                    "Cannot inspect self_driver_file '{relative}': {error}"
                ))
            })?;
            if !metadata.is_file() {
                return Err(invalid_error(format!(
                    "self_driver_file '{relative}' is not a regular file"
                )));
            }
            if metadata.len() > MAX_DRIVER_BYTES as u64 {
                return Err(invalid_error(format!(
                    "self_driver_file '{relative}' exceeds the {MAX_DRIVER_BYTES}-byte limit"
                )));
            }
            let bytes = std::fs::read(&path).map_err(|error| {
                invalid_error(format!(
                    "Cannot read self_driver_file '{relative}': {error}"
                ))
            })?;
            let text = String::from_utf8(bytes).map_err(|error| {
                invalid_error(format!(
                    "self_driver_file '{relative}' must be UTF-8 VBScript text: {error}"
                ))
            })?;
            ("file", text)
        }
        (Some(_), Some(_)) => bail!("self_driver and self_driver_file cannot be combined"),
    };
    if has_state_controls {
        if !snippet.is_empty() && !snippet.ends_with('\n') {
            snippet.push_str("\r\n");
        }
        snippet.push_str(&state_control_driver_snippet(&state_control_markers));
    }
    if has_probes && snippet.trim().is_empty() {
        snippet =
            "' vpx-mcp structural handler probes injected into the disposable sidecar script\r\n"
                .to_string();
    }
    if !declarative_steps && snippet.trim().is_empty() {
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
    let (injected_script, injected_names, missing_names) =
        inject_handler_probes(&original, &request.handler_probes);
    if !missing_names.is_empty() {
        return Err(invalid_error(format!(
            "handler_probes requested Sub handler(s) missing from the effective script: {}",
            missing_names.join(", ")
        )));
    }
    let handler_probe_report = has_probes.then(|| HandlerProbeReport {
        requested: request
            .handler_probes
            .iter()
            .map(|probe| probe.sub.clone())
            .collect(),
        injected: injected_names.clone(),
        missing: missing_names,
    });
    if has_probes {
        notes.push(format!(
            "injected handler_probes into the disposable sidecar script: {}",
            injected_names.join(", ")
        ));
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
    if declarative_steps {
        let mut working_table = vpin::vpx::read(&working_copy).with_context(|| {
            format!(
                "Cannot read self-driver working copy {} to add declarative timer/kicker",
                working_copy.display()
            )
        })?;
        let has_timer = working_table.gameitems.iter().any(|item| {
            matches!(
                item,
                vpin::vpx::gameitem::GameItemEnum::Timer(timer)
                    if timer.name.eq_ignore_ascii_case("VpxMcpDeclarativeTimer")
            )
        });
        if !has_timer {
            let mut timer = vpin::vpx::gameitem::timer::Timer::default();
            timer.name = "VpxMcpDeclarativeTimer".to_string();
            timer.timer = vpin::vpx::gameitem::select::TimerData {
                is_enabled: true,
                interval: 50,
            };
            working_table
                .gameitems
                .push(vpin::vpx::gameitem::GameItemEnum::Timer(timer));
        }
        let has_kicker = working_table.gameitems.iter().any(|item| {
            matches!(
                item,
                vpin::vpx::gameitem::GameItemEnum::Kicker(kicker)
                    if kicker.name.eq_ignore_ascii_case("VpxMcpBallKicker")
            )
        });
        if !has_kicker {
            let mut kicker = vpin::vpx::gameitem::kicker::Kicker::default();
            kicker.name = "VpxMcpBallKicker".to_string();
            kicker.radius = 10.0;
            kicker.is_enabled = false;
            kicker.kicker_type = vpin::vpx::gameitem::kicker::KickerType::Invisible;
            working_table
                .gameitems
                .push(vpin::vpx::gameitem::GameItemEnum::Kicker(kicker));
        }
        working_table.gamedata.gameitems_size = working_table.gameitems.len() as u32;
        vpin::vpx::write(&working_copy, &working_table).with_context(|| {
            format!(
                "Cannot write declarative timer/kicker into self-driver working copy {}",
                working_copy.display()
            )
        })?;
        notes.push(
            "added Timer VpxMcpDeclarativeTimer (50 ms) and invisible Kicker VpxMcpBallKicker to the disposable self-driver working copy; the source table was not modified"
                .into(),
        );
    }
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
    let mut control_file = None;
    if declarative_steps {
        let control_path = directory.join("vpx_mcp_control.txt");
        write_fresh_bytes(&control_path, b"").with_context(|| {
            format!(
                "Cannot create declarative driver control file {}",
                control_path.display()
            )
        })?;
        let extra = declarative_driver_snippet(&control_path, log_path);
        if snippet.trim().is_empty() {
            snippet = extra;
        } else {
            if !snippet.ends_with('\n') {
                snippet.push_str("\r\n");
            }
            snippet.push_str(&extra);
        }
        control_file = Some(control_path);
        notes.push(
            "attached the generated declarative step driver for ball_inject/switch_pulse; the source table was not modified"
                .into(),
        );
    }
    if snippet.trim().is_empty() {
        bail!("self_driver must contain a VBScript snippet");
    }
    if snippet.len() > MAX_DRIVER_BYTES {
        bail!("self_driver exceeds the {MAX_DRIVER_BYTES}-byte limit");
    }
    let sidecar_path = working_copy.with_extension("vbs");
    let mut sidecar = injected_script;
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
        control_file,
        handler_probes: handler_probe_report,
    }))
}

#[derive(Debug)]
struct InvalidInputError(anyhow::Error);

impl std::fmt::Display for InvalidInputError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:#}", self.0)
    }
}

impl std::error::Error for InvalidInputError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.0.as_ref())
    }
}

fn invalid_input<T>(result: Result<T>) -> Result<T> {
    result.map_err(|error| anyhow::Error::new(InvalidInputError(error)))
}

fn invalid_error(message: impl Into<String>) -> anyhow::Error {
    anyhow::Error::new(InvalidInputError(anyhow::anyhow!(message.into())))
}

fn is_invalid_input(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| cause.is::<InvalidInputError>())
}

#[cfg(windows)]
fn hide_visible_player_windows(pid: u32, mode: &str) -> Result<bool> {
    let visible = crate::win32::find_windows(pid, false);
    if visible.is_empty() {
        return Ok(false);
    }
    for window in visible {
        if !crate::win32::hide_window(window.handle) {
            bail!(
                "background {mode} mode could not hide the player window for pid {pid}; use a separate desktop or session, or run a player build that supports hidden/offscreen play"
            );
        }
    }
    if crate::win32::find_windows(pid, false)
        .into_iter()
        .next()
        .is_some()
    {
        bail!(
            "background {mode} mode left a visible player window for pid {pid}; refusing to continue with a potentially visible window"
        );
    }
    Ok(true)
}

#[cfg(windows)]
fn hide_background_startup(
    pid: u32,
    background: &PreparedBackground,
    child: &mut Child,
    overall_deadline: Instant,
) -> Result<bool> {
    let mode = background.evidence.mode.as_str();
    let hide_start = Instant::now();
    let mut saw_any_window = false;
    let mut child_exited = false;
    loop {
        if Instant::now() >= overall_deadline {
            break;
        }
        // Hidden-aware lookup finds an already-hidden player window too.
        let all_windows = crate::win32::find_windows(pid, true);
        if !all_windows.is_empty() {
            saw_any_window = true;
        }
        for window in &all_windows {
            if !crate::win32::hide_window(window.handle) {
                bail!(
                    "background {mode} mode could not hide the player window for pid {pid}; use a separate desktop or session, or run a player build that supports hidden/offscreen play"
                );
            }
        }
        let _ = hide_visible_player_windows(pid, mode)?;
        if child.try_wait().ok().flatten().is_some() {
            child_exited = true;
            break;
        }
        if saw_any_window
            || hide_start.elapsed() >= Duration::from_millis(2000)
            || Instant::now() >= overall_deadline
        {
            break;
        }
        let remaining = overall_deadline.saturating_duration_since(Instant::now());
        std::thread::sleep(remaining.min(Duration::from_millis(50)));
    }
    if Instant::now() >= overall_deadline && !child_exited {
        return Ok(true);
    }
    if !saw_any_window && !child_exited && background.evidence.window_hidden {
        bail!(
            "background hidden mode could not locate the player window for pid {pid} within 2s; refusing to continue with a potentially visible window (use mode offscreen or a separate desktop/session)"
        );
    }
    Ok(false)
}

/// Runs one session. `out_root` receives the capture folders.
pub fn run(request: &Request, out_root: &Path) -> Result<SessionReport> {
    let mut expanded = request.clone();
    invalid_input(expand_macros(&mut expanded))?;
    let request = &expanded;
    invalid_input(validate_request(request))?;
    let table = invalid_input(
        crate::cli_path::resolve_table_file(Path::new(&request.table))
            .with_context(|| format!("Cannot resolve table '{}'", request.table)),
    )?;
    let exe = PathBuf::from(&request.player.exe);
    if !exe.is_file() {
        return Err(anyhow::Error::new(InvalidInputError(anyhow::anyhow!(
            "player executable {} does not exist",
            exe.display()
        ))));
    }
    let log_path = match &request.log {
        Some(path) => PathBuf::from(path),
        None => invalid_input(
            crate::conversion_environment::default_log_path()
                .context("APPDATA is not set; name the log file as `log` in the request"),
        )?,
    };
    let log_from = std::fs::metadata(&log_path)
        .map(|meta| meta.len())
        .unwrap_or(0);
    let mut log_cursor = log_from;
    let background_config = invalid_input(resolve_background(request))?;
    if !out_root.exists() {
        std::fs::create_dir_all(out_root)
            .with_context(|| format!("Cannot create session output root {}", out_root.display()))?;
    }
    let nvram_target = resolve_nvram(request, &table);
    let mut nvram_fixture = invalid_input(prepare_nvram_fixture(request, &nvram_target, out_root))?;
    let prepared_background = prepare_background(background_config.as_ref(), &table, out_root)?;
    let prepared_driver = prepare_self_driver(request, &table, out_root, &log_path)?;
    let self_driver_evidence = prepared_driver
        .as_ref()
        .map(|driver| driver.evidence.clone());
    let handler_probe_report = prepared_driver
        .as_ref()
        .and_then(|driver| driver.handler_probes.clone());
    let launch_table = prepared_driver
        .as_ref()
        .map(|driver| driver.launch_table.clone())
        .unwrap_or_else(|| table.clone());
    let has_switch_steps = request.steps.iter().any(|step| step.kind == "switch");
    let has_declarative_steps = has_declarative_driver_steps(request);
    let control_file = prepared_driver
        .as_ref()
        .and_then(|driver| driver.control_file.clone());
    let calibration = invalid_input(resolve_observation_calibration(request))?;
    if prepared_background.is_some() && !cfg!(windows) {
        return Err(anyhow::Error::new(InvalidInputError(anyhow::anyhow!(
            "background gameplay is unsupported on this platform because hidden-window fail-closed handling is only implemented on Windows; refusing to launch without hiding the player window"
        ))));
    }
    let start = Instant::now();
    let overall_deadline = start + Duration::from_secs(request.stop.max_seconds);
    let mut notes: Vec<String> = Vec::new();
    if let Some(background) = &prepared_background {
        notes.push(format!(
            "background gameplay mode={} hidden={} sdl_offscreen={} isolated_preferences={} foreground_key_injection=false compatibility=unverified; if hidden/offscreen play does not advance physics or render on this host, run on a separate desktop/session instead",
            background.evidence.mode,
            background.evidence.window_hidden,
            background.evidence.sdl_offscreen,
            background.evidence.isolated_preferences
        ));
    }
    if let Some(driver) = &prepared_driver {
        notes.extend(driver.notes.iter().cloned());
    }
    if let Some(evidence) = &self_driver_evidence {
        if evidence.mode == "generated" {
            if has_declarative_steps && prepared_background.is_none() {
                notes.push(
                    "generated a declarative sidecar driver for ball_inject/switch_pulse because the request named none; the source table was not modified".into(),
                );
            } else if prepared_background.is_some() && !has_declarative_steps {
                notes.push(
                    "generated a background self-driver snippet because the request named none; attach self_driver/self_driver_file when a table-specific observation or switch driver is needed".into(),
                );
            } else if has_declarative_steps {
                notes.push(
                    "generated and attached the declarative sidecar driver for ball_inject/switch_pulse; the source table was not modified".into(),
                );
            }
        }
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
    let mut nvram_restore = match nvram_fixture.as_mut() {
        Some(plan) => apply_nvram_fixture(plan)?,
        None => None,
    };
    let nvram_before = nvram_snapshot(nvram_target.path.as_deref());
    let working_directory = exe.parent().map(Path::to_path_buf);
    let launch_args = launch_args(
        &launch_table,
        prepared_background
            .as_ref()
            .map(|background| &background.evidence),
    );
    let background_args: &[String] = prepared_background
        .as_ref()
        .map(|background| background.args.as_slice())
        .unwrap_or(&[]);
    let launch_line = command_line(&exe, &launch_table, background_args);
    let working_directory_text = working_directory
        .as_ref()
        .map(|directory| directory.display().to_string());
    let setup_result: Result<(std::fs::File, std::fs::File, Child)> = (|| {
        let stdout_file =
            tempfile::tempfile().context("Cannot create player stdout capture file")?;
        let stderr_file =
            tempfile::tempfile().context("Cannot create player stderr capture file")?;
        let mut command = Command::new(&exe);
        command
            .args(&launch_args)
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
        if let Some(background) = &prepared_background {
            for (key, value) in &background.evidence.env {
                command.env(key, value);
            }
            #[cfg(windows)]
            if background.evidence.window_hidden {
                use std::os::windows::process::CommandExt;
                // CREATE_NO_WINDOW: hidden equivalent for direct exe launches;
                // -WindowStyle Hidden is only available through a shell wrapper.
                command.creation_flags(0x0800_0000);
            }
        }
        if let Some(directory) = &working_directory {
            command.current_dir(directory);
        }
        let child = command
            .spawn()
            .with_context(|| format!("Cannot launch {}", exe.display()))?;
        Ok((stdout_file, stderr_file, child))
    })();
    let (mut stdout_file, mut stderr_file, mut child) = match setup_result {
        Ok(parts) => parts,
        Err(error) => return Err(restore_after_failure(&mut nvram_restore, error)),
    };
    let pid = child.id();
    let mut startup_timed_out = false;
    if let Some(background) = &prepared_background {
        #[cfg(windows)]
        if background.evidence.window_hidden || background.evidence.sdl_offscreen {
            match hide_background_startup(pid, background, &mut child, overall_deadline) {
                Ok(true) => {
                    startup_timed_out = true;
                    let _ = child.kill();
                    let _ = child.wait();
                    if let Err(restore_error) = restore_nvram_target(&mut nvram_restore) {
                        return Err(restore_error);
                    }
                }
                Ok(false) => {}
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(restore_after_failure(&mut nvram_restore, error));
                }
            }
        }
    }
    let step_start = Instant::now();
    let step_deadline = step_start + Duration::from_secs(request.stop.max_seconds);
    let mut step_results: Vec<StepResult> = Vec::new();
    let mut events: Vec<Event> = Vec::new();
    let mut state_controls: Vec<CaptureStateControlReport> = Vec::new();
    let mut captures: Vec<Capture> = Vec::new();
    let mut includes: Vec<String> = vec![log_path.display().to_string()];
    let mut timed_out = startup_timed_out;
    if startup_timed_out {
        notes.push(
            "background startup reached stop.max_seconds before the player window could be hidden; the player was terminated"
                .into(),
        );
    }
    let mut player_gone = false;
    let mut hard_failure: Option<(String, String)> = None;
    let mut findings: Vec<AssertionFinding> = Vec::new();
    for step in &request.steps {
        #[cfg(windows)]
        if let Some(background) = &prepared_background
            && (background.evidence.window_hidden || background.evidence.sdl_offscreen)
        {
            if let Err(error) = hide_visible_player_windows(pid, &background.evidence.mode) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(restore_after_failure(&mut nvram_restore, error));
            }
        }
        let remaining = step_deadline
            .saturating_duration_since(Instant::now())
            .min(overall_deadline.saturating_duration_since(Instant::now()));
        if remaining.is_zero() {
            timed_out = true;
            step_results.push(StepResult {
                id: step.id.clone(),
                kind: step.kind.clone(),
                ok: false,
                t_ms: elapsed(step_start),
                detail: "stop.max_seconds reached".into(),
                log_offset: None,
                log_line: None,
                log_consumed: None,
                key: None,
                wait_ms: None,
                switch: None,
                capture_state: None,
            });
            break;
        }
        let timeout =
            Duration::from_millis(step.timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS)).min(remaining);
        let mut recorded: Vec<Capture> = Vec::new();
        let mut capture_state: Option<CaptureStateControlReport> = None;
        let mut key_info: Option<KeyStepInfo> = None;
        let mut switch_info: Option<SwitchStepInfo> = None;
        let mut new_finding: Option<AssertionFinding> = None;
        let mut outcome = match step.kind.as_str() {
            "wait_log" => wait_log(
                &log_path,
                &mut log_cursor,
                step.pattern.as_deref().unwrap_or_default(),
                timeout,
                &mut child,
            ),
            "wait_window" => wait_window(pid, timeout, &mut child, prepared_background.is_none()),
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
            "key_down" | "key_up" => {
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
                if let Ok(Some(status)) = child.try_wait() {
                    Outcome::gone(format!(
                        "player exited with {} before {} {name} could be sent",
                        status
                            .code()
                            .map_or_else(|| "no code".to_string(), |code| code.to_string()),
                        step.kind
                    ))
                } else {
                    send_key_edge(pid, name, scancode, step.kind == "key_down", delivery)
                }
            }
            "ball_inject" => {
                let x = step.x.unwrap_or(0.0);
                let y = step.y.unwrap_or(0.0);
                let vx = step.vx.unwrap_or(0.0);
                let vy = step.vy.unwrap_or(0.0);
                let vz = step.vz.unwrap_or(0.0);
                if let Ok(Some(status)) = child.try_wait() {
                    Outcome::gone(format!(
                        "player exited with {} before declarative ball_inject could be queued",
                        status
                            .code()
                            .map_or_else(|| "no code".to_string(), |code| code.to_string())
                    ))
                } else if let Some(control) = &control_file {
                    match queue_driver_command(
                        control,
                        &format!("BALL_INJECT|{x}|{y}|{vx}|{vy}|{vz}"),
                    ) {
                        Ok(()) => Outcome::ok(format!(
                            "planned ball_inject x={x} y={y} vx={vx} vy={vy} vz={vz} queued for the attached declarative sidecar driver; recorded as a planned input event, not an observation"
                        )),
                        Err(error) => Outcome::failed(format!("{error:#}")),
                    }
                } else {
                    Outcome::failed(
                        "declarative ball_inject needs the generated sidecar driver, but no control file was prepared"
                            .into(),
                    )
                }
            }
            "switch_pulse" => {
                let number = step.number.unwrap_or(0);
                let ms = step.ms.unwrap_or(DEFAULT_PULSE_MS);
                switch_info = Some(SwitchStepInfo {
                    number: number as u32,
                    state: true,
                    planned: true,
                    self_driver_attached: self_driver_evidence.is_some(),
                });
                if let Ok(Some(status)) = child.try_wait() {
                    Outcome::gone(format!(
                        "player exited with {} before declarative switch_pulse {number}/{ms} ms could be queued",
                        status
                            .code()
                            .map_or_else(|| "no code".to_string(), |code| code.to_string())
                    ))
                } else if let Some(control) = &control_file {
                    match queue_driver_command(control, &format!("SWITCH_PULSE|{number}|{ms}")) {
                        Ok(()) => Outcome::ok(format!(
                            "planned switch_pulse n={number} ms={ms} queued for the attached declarative sidecar driver; recorded as a planned input event, not an observation"
                        )),
                        Err(error) => Outcome::failed(format!("{error:#}")),
                    }
                } else {
                    Outcome::failed(
                        "declarative switch_pulse needs the generated sidecar driver, but no control file was prepared"
                            .into(),
                    )
                }
            }
            "expect_switch" | "expect_coil" | "expect_ball" => {
                let (outcome, finding) = run_assertion_step(
                    step,
                    &log_path,
                    log_from,
                    &calibration,
                    timeout,
                    &mut child,
                );
                new_finding = Some(finding);
                outcome
            }
            "stuck_ball" => {
                let ms = step.ms.unwrap_or(DEFAULT_STUCK_BALL_MS);
                let assertion_timeout = Duration::from_millis(ms).min(remaining);
                let (outcome, finding) = run_assertion_step(
                    step,
                    &log_path,
                    log_from,
                    &calibration,
                    assertion_timeout,
                    &mut child,
                );
                new_finding = Some(finding);
                outcome
            }
            "capture" => {
                let (mut outcome, found, capture_notes) = capture_step(step, &table, pid, out_root);
                recorded = found;
                for note in capture_notes {
                    if !notes.contains(&note) {
                        notes.push(note);
                    }
                }
                if let Some(marker) = capture_state_marker(step) {
                    let report = CaptureStateControlReport {
                        step_id: step.id.clone(),
                        planned: true,
                        marker,
                    };
                    if !notes.iter().any(|note| {
                        note.contains("planned capture state controls (injected diagnostics)")
                            && note.contains(&step.id)
                    }) {
                        notes.push(format!(
                            "planned capture state controls (injected diagnostics, not observed player state) for step '{}': {}",
                            step.id, report.marker
                        ));
                    }
                    if outcome.ok {
                        outcome.detail = format!(
                            "{}; logged planned forced-state marker for injected diagnostics only",
                            outcome.detail
                        );
                    }
                    capture_state = Some(report.clone());
                    state_controls.push(report);
                }
                outcome
            }
            other => Outcome::failed(format!("unsupported step kind '{other}'")),
        };
        if let Some(finding) = new_finding {
            if findings.len() < MAX_FINDINGS {
                findings.push(finding);
            } else if !notes.iter().any(|note| note.contains("findings truncated")) {
                notes.push(format!(
                    "assertion findings truncated at the {MAX_FINDINGS}-finding limit"
                ));
            }
        }
        if outcome.ok
            && let Some(capture) = &step.capture
        {
            let capture_id = format!("{}-capture", step.id);
            let capture_step_def = Step {
                id: capture_id.clone(),
                kind: "capture".to_string(),
                pattern: None,
                name: None,
                window: Some(capture.window.clone()),
                hold_ms: None,
                delivery: None,
                frames: capture.frames,
                every_ms: capture.every_ms,
                out: Some(capture.out.clone().unwrap_or_else(|| capture_id.clone())),
                format: capture.format.clone(),
                max_width: capture.max_width,
                ms: None,
                timeout_ms: None,
                metadata: capture.metadata.clone(),
                number: None,
                state: None,
                x: None,
                y: None,
                vx: None,
                vy: None,
                vz: None,
                min_hits: None,
                region: None,
                drained: None,
                not_stuck: None,
                capture: None,
                forced_lamps: None,
                forced_gi: None,
                forced_solenoids: None,
                pov: None,
            };
            let (capture_outcome, found, capture_notes) =
                capture_step(&capture_step_def, &table, pid, out_root);
            recorded = found;
            for note in capture_notes {
                if !notes.contains(&note) {
                    notes.push(note);
                }
            }
            if capture_outcome.ok {
                outcome.detail = format!("{}; {}", outcome.detail, capture_outcome.detail);
            } else {
                outcome = capture_outcome;
            }
        }
        let t_ms = elapsed(step_start);
        let is_assertion = matches!(
            step.kind.as_str(),
            "expect_switch" | "expect_coil" | "expect_ball" | "stuck_ball"
        );
        if outcome.ok || is_assertion {
            match step.kind.as_str() {
                "key" | "key_down" | "key_up" => events.push(Event {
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
                "ball_inject" => events.push(Event {
                    t_ms,
                    kind: "input".into(),
                    name: "ball_inject".into(),
                    value: None,
                    planned: Some(true),
                }),
                "switch_pulse" => events.push(Event {
                    t_ms,
                    kind: "input".into(),
                    name: format!("switch.{}", step.number.unwrap_or(0)),
                    value: Some(1),
                    planned: Some(true),
                }),
                "wait_log" | "wait_window" | "wait" | "expect_switch" | "expect_coil"
                | "expect_ball" | "stuck_ball" => events.push(Event {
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
            capture_state: capture_state.or_else(|| {
                (step.kind == "capture")
                    .then(|| capture_state_marker(step))
                    .flatten()
                    .map(|marker| CaptureStateControlReport {
                        step_id: step.id.clone(),
                        planned: true,
                        marker,
                    })
            }),
        });
        if !outcome.ok && !is_assertion {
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

    #[cfg(windows)]
    if let Some(background) = &prepared_background
        && (background.evidence.window_hidden || background.evidence.sdl_offscreen)
        && hard_failure.is_none()
    {
        if let Err(error) = hide_visible_player_windows(pid, &background.evidence.mode) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(restore_after_failure(&mut nvram_restore, error));
        }
    }
    if hard_failure.is_none()
        && let Some(background) = &prepared_background
        && let Some(frames) = background.frames
    {
        let step = Step {
            id: "background-frames".to_string(),
            kind: "capture".to_string(),
            pattern: None,
            name: None,
            window: Some(background.capture_window.clone()),
            hold_ms: None,
            delivery: None,
            frames: Some(frames),
            every_ms: background.every_ms,
            out: Some("background-frames".to_string()),
            format: None,
            max_width: None,
            ms: None,
            timeout_ms: None,
            metadata: None,
            number: None,
            state: None,
            x: None,
            y: None,
            vx: None,
            vy: None,
            vz: None,
            min_hits: None,
            region: None,
            drained: None,
            not_stuck: None,
            capture: None,
            forced_lamps: None,
            forced_gi: None,
            forced_solenoids: None,
            pov: None,
        };
        let (outcome, found, capture_notes) = capture_step(&step, &table, pid, out_root);
        for note in capture_notes {
            if !notes.contains(&note) {
                notes.push(note);
            }
        }
        for capture in found {
            includes.push(capture.file.clone());
            captures.push(capture);
        }
        if outcome.ok {
            notes.push(format!("background frames: {}", outcome.detail));
        } else {
            notes.push(format!(
                "background frames were not captured: {}",
                outcome.detail
            ));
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
    if startup_timed_out {
        // The startup timeout path already killed and reaped the child; report
        // that session kill explicitly rather than as a self-exit.
        stop.killed = true;
        stop.path = "killed".to_string();
        stop.exited_by_itself = false;
    } else if {
        if let Ok(Some(status)) = child.try_wait() {
            exit_code = status.code();
            exited_by_itself = true;
        }
        exited_by_itself
    } {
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
                match crate::win32::find_window_any(pid) {
                    Some(window) => match crate::win32::close_window(window.handle) {
                        Ok(()) => stop.close_sent = true,
                        Err(error) => {
                            notes.push(format!("WM_CLOSE could not be sent: {error:#}"));
                        }
                    },
                    None => notes.push(
                        "no player window was found for the pid; WM_CLOSE could not be sent".into(),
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
    let (state_observations, state_truncated) =
        state_observations_in_window_bounded(&log_window, log_window_base);
    if !state_observations.is_empty() {
        notes.push(format!(
            "{} {} marker observation(s) parsed from the session log window{}",
            state_observations.len(),
            STATE_MARKER,
            if state_truncated {
                " (bounded rolling tail; older markers dropped)"
            } else {
                ""
            }
        ));
    }
    let mut observation_summary = if state_observations.is_empty() && runtime_errors.is_empty() {
        None
    } else {
        Some(summarize_state_observations(
            &state_observations,
            runtime_errors.len(),
            &calibration,
        ))
    };
    if let Some(summary) = &mut observation_summary {
        summary.truncated |= state_truncated;
        if !observation_summary_valid(summary) {
            bail!("derived observation_summary is malformed or oversized");
        }
        if summary.stuck_ball.detected {
            notes.push(format!(
                "stuck ball detected: ball_count={} with no movement for {} ms (threshold {} ms)",
                summary.stuck_ball.ball_count.unwrap_or(0),
                summary.stuck_ball.stationary_ms.unwrap_or(0),
                summary.stuck_ball.threshold_ms
            ));
        }
    }
    if let Some(plan) = &mut nvram_fixture {
        let observed_credits = observation_summary
            .as_ref()
            .and_then(|summary| summary.credits)
            .is_some();
        let observed_start = observation_summary
            .as_ref()
            .and_then(|summary| summary.start.as_ref())
            .is_some();
        if plan.evidence.state != "unavailable" {
            if observed_credits {
                plan.evidence.credit_state = "observed".into();
            } else {
                plan.evidence.credit_state = "unknown".into();
            }
            if observed_start {
                plan.evidence.start_state = "observed".into();
            } else {
                plan.evidence.start_state = "unknown".into();
            }
        } else {
            plan.evidence.credit_state = "unavailable".into();
            plan.evidence.start_state = "unavailable".into();
        }
    }
    let nvram_fixture = nvram_fixture.map(|plan| plan.evidence);
    if let Some(fixture) = &nvram_fixture {
        match fixture.state.as_str() {
            "applied" => notes.push(format!(
                "nvram_fixture {} applied from {} to {} (snapshot_sha256={}, snapshot_bytes={}); credit_state={} start_state={}",
                fixture.mode,
                fixture.snapshot.as_deref().unwrap_or("(unknown)"),
                fixture.target.as_deref().unwrap_or("(unknown)"),
                fixture.snapshot_sha256.as_deref().unwrap_or("(unknown)"),
                fixture.snapshot_bytes.unwrap_or(0),
                fixture.credit_state,
                fixture.start_state
            )),
            "skipped" => notes.push(format!(
                "nvram_fixture seed skipped because target {} already exists; credit_state={} start_state={}",
                fixture.target.as_deref().unwrap_or("(unknown)"),
                fixture.credit_state,
                fixture.start_state
            )),
            _ => notes.push(format!(
                "nvram_fixture unavailable: no NVRAM target was resolved; credit_state={} start_state={}",
                fixture.credit_state, fixture.start_state
            )),
        }
    }
    let analysis = analyze_observations(&state_observations);
    let timeline = analysis.timeline;
    let timeline_truncated = analysis.timeline_truncated;
    for finding in findings.iter().filter(|finding| !finding.passed) {
        notes.push(format!(
            "assertion {} ({}) failed: {}",
            finding.step_id, finding.kind, finding.detail
        ));
    }
    let background_evidence = prepared_background
        .as_ref()
        .map(|background| background.evidence.clone());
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
        injected_diagnostics: self_driver_evidence.is_some()
            || has_switch_steps
            || has_declarative_steps
            || !request.handler_probes.is_empty()
            || has_capture_state_controls(request),
        includes,
        events,
        captures,
        stop: Some(stop.clone()),
        nvram: Some(nvram.clone()),
        runtime_errors: runtime_errors.clone(),
        state_observations: state_observations.clone(),
        self_driver: self_driver_evidence.clone(),
        nvram_fixture: nvram_fixture.clone(),
        observation_summary: observation_summary.clone(),
        background: background_evidence.clone(),
        timeline: timeline.clone(),
        findings: findings.clone(),
        timeline_truncated,
        engine_build: None,
        engine_version: None,
        protocol: None,
        simulation: None,
        note: None,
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
        observation_summary,
        self_driver: self_driver_evidence,
        background: background_evidence,
        timeline,
        findings,
        timeline_truncated,
        captures: report_captures,
        stop,
        nvram,
        nvram_fixture,
        receipt,
        handler_probes: handler_probe_report,
        state_controls,
        notes,
        runtime_tested: false,
    })
}

/// Set to `1` to allow a session to launch the player.
pub const OPT_IN_ENV: &str = "VPX_ENABLE_PLAYER_SESSION";

/// Help text for `--player-session --help`. Background play runs hidden or
/// offscreen with isolated preferences/ini and a self-driver instead of
/// foreground key injection; if the host does not advance play hidden or
/// offscreen, run the player on a separate desktop/session instead.
pub fn help_text() -> &'static str {
    "--player-session options:\n  --request <session.json>       session request (schema_version 1)\n  --json <fresh report.json>     write the session report\n  --runtime-request <fresh.json> write the runtime receipt document\n  --out-root <folder>            output root for captures and drivers\n  --help                         show this help\n\nBackground gameplay is enabled with the request field `background` (true or an object with `mode`: `hidden` or `offscreen`). It launches `-Play` with isolated `-PrefPath`/`-Ini`, optional SDL offscreen environment variables, and a generated or attached self-driver instead of foreground key injection. Hidden/offscreen physics and rendering are host-dependent (compatibility is reported as unverified); if unsupported, fail closed and run on a separate desktop/session with the player window not stealing the interactive desktop.\nDeclarative bounded steps and assertions (WF-10): `ball_inject` {x,y,vx,vy,vz}, `switch_pulse` {n,ms}, `key_down`/`key_up`, `wait` {ms}, optional per-step `capture` object, and assertions `expect_switch` {n,min_hits}, `expect_coil` {n}, `expect_ball` (region/drained/not_stuck) and `stuck_ball` {ms}. Assertions return bounded timeline/findings without editing the source table; `expect_ball.region` uses inclusive `min_x`/`max_x`/`min_y`/`max_y` and optional `min_z`/`max_z`, `stuck_ball` fails when a ball is stationary for `ms`.
Handler probes: optional `handler_probes` [{sub,marker}] inject `LogMsg \"<marker>\"` into matching existing Sub handlers in the disposable working-copy effective script (max 50; missing Subs fail validation with exit 2 before launch). Capture steps accept injected-diagnostic state controls `forced_lamps`/`forced_gi` (map or [{index,value}]), `forced_solenoids` (numbers) and `pov` (object); the generated sidecar driver logs planned `VPX_MCP_FORCED_STATE` markers.\nLegal values: request `background` boolean or object; `nvram_fixture` path or object with snapshot/root/mode (`restore` or `seed`). Optional scenario sugar: `scenario` (one name) or `macros` (array) expands packaged recipes `boot_smoke`, `press_start`, `plunge`, `flipper_test` and `drain_check` into ordinary declarative wait/key/expect_ball steps before validation; unknown names are invalid input."
}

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
    if args.len() == 1
        && args[0]
            .to_str()
            .is_some_and(|value| matches!(value, "--help" | "-h"))
    {
        println!("{}", help_text());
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
    let mut request: Request = match serde_json::from_slice(&bytes) {
        Ok(request) => request,
        Err(error) => {
            eprintln!("VPX_PLAYER_SESSION_INVALID_INPUT: invalid request JSON: {error}");
            return 2;
        }
    };
    if let Err(error) = expand_macros(&mut request) {
        eprintln!("VPX_PLAYER_SESSION_INVALID_INPUT: {error:#}");
        return 2;
    }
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
            if is_invalid_input(&error) {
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
    if report.result == "completed" && report.findings.iter().all(|finding| finding.passed) {
        0
    } else {
        3
    }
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
    fn scenario_macros_expand_to_existing_steps_and_reject_unknown_names() {
        let mut expanded = parsed(request(
            json!({}),
            json!({ "scenario": "boot_smoke", "macros": ["drain_check"] }),
        ))
        .unwrap();
        expand_macros(&mut expanded).unwrap();
        let kinds: Vec<&str> = expanded
            .steps
            .iter()
            .map(|step| step.kind.as_str())
            .collect();
        assert_eq!(
            kinds,
            vec!["wait_window", "wait", "expect_ball", "wait", "expect_ball"]
        );
        assert!(expanded.steps[1].id.starts_with("macro_boot_smoke_"));
        assert!(expanded.steps[3].id.starts_with("macro_drain_check_"));
        assert_eq!(expanded.steps[4].drained, Some(true));
        assert!(expanded.scenario.is_none());
        assert!(expanded.macros.is_empty());
        validate(&expanded).unwrap();

        let mut start = parsed(request(
            json!({}),
            json!({ "macros": ["press_start"], "keys": { "start": 1 } }),
        ))
        .unwrap();
        expand_macros(&mut start).unwrap();
        validate(&start).unwrap();
        assert!(start.steps.iter().any(|step| step.kind == "key"));

        let mut flippers = parsed(request(
            json!({}),
            json!({
                "scenario": "flipper_test",
                "keys": { "flipper_left": 42, "flipper_right": 54 }
            }),
        ))
        .unwrap();
        expand_macros(&mut flippers).unwrap();
        validate(&flippers).unwrap();

        let mut unknown = parsed(request(json!({}), json!({ "scenario": "not_a_macro" }))).unwrap();
        let error = expand_macros(&mut unknown).unwrap_err().to_string();
        assert!(error.contains("unknown scenario macro"), "{error}");
        let raw_unknown =
            parsed(request(json!({}), json!({ "macros": ["also_unknown"] }))).unwrap();
        assert!(validate(&raw_unknown).is_err());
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

    #[test]
    fn atomic_nvram_write_failure_leaves_existing_target_untouched() {
        let dir = tempfile::tempdir().unwrap();
        // A directory target cannot be atomically replaced; its contents stay intact.
        let target_dir = dir.path().join("target-dir");
        std::fs::create_dir_all(&target_dir).unwrap();
        let marker = target_dir.join("keep.txt");
        std::fs::write(&marker, b"keep").unwrap();
        assert!(write_nvram_atomic(&target_dir, b"new-bytes").is_err());
        assert_eq!(std::fs::read(&marker).unwrap(), b"keep");
        assert!(
            !std::fs::read_dir(dir.path())
                .unwrap()
                .filter_map(Result::ok)
                .any(|entry| entry.file_name().to_string_lossy().ends_with(".tmp")),
            "failed atomic write must remove its temporary file"
        );

        // Apply fails before touching a target whose parent path is a file.
        let blocker = dir.path().join("blocker");
        std::fs::write(&blocker, b"blocker-bytes").unwrap();
        let target = blocker.join("nested.nv");
        let mut plan = PreparedNvramFixture {
            evidence: NvramFixtureEvidence {
                name: None,
                mode: "restore".into(),
                state: "applied".into(),
                snapshot: None,
                snapshot_sha256: None,
                snapshot_bytes: None,
                target: Some(target.display().to_string()),
                credit_state: "unknown".into(),
                start_state: "unknown".into(),
            },
            pending_write: Some((target.clone(), b"fixture-bytes".to_vec())),
        };
        assert!(apply_nvram_fixture(&mut plan).is_err());
        assert_eq!(std::fs::read(&blocker).unwrap(), b"blocker-bytes");
        assert!(!target.exists());
    }

    #[test]
    fn generated_driver_marker_contract_deduplicates_switches_and_parses() {
        let snippet =
            declarative_driver_snippet(Path::new("control.txt"), Path::new("vpinball.log"));
        assert!(snippet.contains("alreadyReleased"), "{snippet}");
        assert!(
            snippet.contains("releasedEmitted < 4 And emittedCount < 8"),
            "{snippet}"
        );
        assert!(
            snippet.contains("VpxMcpReleasedSwitch(k) = VpxMcpReleasedSwitch(i)"),
            "{snippet}"
        );
        assert!(snippet.contains("If Not duplicate Then"), "{snippet}");
        assert!(snippet.contains("stillActive"), "{snippet}");
        assert!(
            snippet.contains("If VpxMcpReleasedSwitch(r) <> n Then"),
            "{snippet}"
        );
        // Active markers are emitted before released markers, so active true
        // wins over released false for the same switch.
        let active_pos = snippet.find("& \"=true\"").expect("active marker");
        let release_pos = snippet.find("& \"=false\"").expect("release marker");
        assert!(active_pos < release_pos, "{snippet}");
        // A full marker with 8 unique switches (including released false
        // overriding an active true for the same switch) stays within parser
        // limits and has no duplicate keys.
        let marker = "VPX_MCP_STATE ball_count=1 t_ms=100 ball=in_play ball_x=1.5 ball_y=2.5 ball_z=0 switch.1=false switch.2=false switch.3=false switch.4=false switch.5=false switch.6=false switch.7=false switch.8=true";
        let parsed = crate::player_log::state_observation(marker, 0).expect("valid marker");
        assert_eq!(parsed.fields.len(), 14);
        assert_eq!(parsed.fields["switch.1"], serde_json::json!(false));
        assert_eq!(parsed.fields["switch.8"], serde_json::json!(true));
        // A same-switch duplicate would be rejected by the parser, which is
        // why the driver deduplicates active and released entries.
        assert!(
            crate::player_log::state_observation("VPX_MCP_STATE switch.9=true switch.9=false", 0)
                .is_none()
        );
    }
    #[test]
    fn handler_probe_injection_matches_case_and_parameters_and_reports_missing() {
        let script = "Option Explicit\r\n  sub Init()\r\n    x = 1\r\n  End Sub\r\nSub Launch(ball)\r\nEnd Sub\r\n";
        let probes = vec![
            HandlerProbe {
                sub: "init".into(),
                marker: "PROBE_INIT".into(),
            },
            HandlerProbe {
                sub: "LAUNCH".into(),
                marker: "PROBE_LAUNCH".into(),
            },
        ];
        let (injected, names, missing) = inject_handler_probes(script, &probes);
        assert!(missing.is_empty(), "{missing:?}");
        assert_eq!(names, vec!["init", "LAUNCH"]);
        assert!(
            injected.contains("  sub Init()\r\n  LogMsg \"PROBE_INIT\"\r\n"),
            "{injected}"
        );
        assert!(
            injected.contains("Sub Launch(ball)\r\n  LogMsg \"PROBE_LAUNCH\"\r\n"),
            "{injected}"
        );

        let missing_probes = vec![HandlerProbe {
            sub: "DoesNotExist".into(),
            marker: "MISSING".into(),
        }];
        let (_, _, missing) = inject_handler_probes(script, &missing_probes);
        assert_eq!(missing, vec!["DoesNotExist"]);
    }

    #[test]
    fn handler_probe_and_capture_state_fields_are_bounded_and_validated() {
        let too_many: Vec<HandlerProbe> = (0..=MAX_HANDLER_PROBES)
            .map(|index| HandlerProbe {
                sub: format!("Sub{index}"),
                marker: "M".into(),
            })
            .collect();
        let too_many_request =
            parsed(request(json!({}), json!({ "handler_probes": too_many }))).unwrap();
        assert!(
            validate(&too_many_request)
                .unwrap_err()
                .to_string()
                .contains("handler_probes exceeds")
        );

        let bad_sub = parsed(request(
            json!({}),
            json!({ "handler_probes": [{ "sub": "bad-name", "marker": "M" }] }),
        ))
        .unwrap();
        assert!(
            validate(&bad_sub)
                .unwrap_err()
                .to_string()
                .contains("safe ASCII Sub name")
        );

        let capture_request = parsed(request(
            json!({}),
            json!({
                "steps": [{
                    "id": "shot",
                    "kind": "capture",
                    "window": "playfield",
                    "out": "shots",
                    "forced_lamps": { "1": true, "2": 0.5 },
                    "forced_gi": [{ "index": 3, "value": "on" }],
                    "forced_solenoids": [4, 5],
                    "pov": { "x": 1.5, "lock": true }
                }]
            }),
        ))
        .unwrap();
        validate(&capture_request).unwrap();
        let markers = capture_state_control_markers(&capture_request);
        assert_eq!(markers.len(), 1, "{markers:?}");
        assert!(markers[0].1.contains("planned=true"), "{markers:?}");
        assert!(
            markers[0].1.contains("forced_lamps=1:true,2:0.5"),
            "{markers:?}"
        );
        assert!(markers[0].1.contains("forced_gi=3:on"), "{markers:?}");
        assert!(markers[0].1.contains("forced_solenoids=4,5"), "{markers:?}");
        assert!(markers[0].1.contains("pov=lock=true,x=1.5"), "{markers:?}");
        let snippet = state_control_driver_snippet(&markers);
        assert!(
            snippet.contains("LogMsg \"VPX_MCP_FORCED_STATE step=shot planned=true"),
            "{snippet}"
        );
        assert!(snippet.contains("injected_diagnostics"), "{snippet}");

        let wrong_kind = parsed(request(
            json!({}),
            json!({
                "steps": [{
                    "id": "wait",
                    "kind": "wait",
                    "ms": 10,
                    "forced_lamps": { "1": true }
                }]
            }),
        ))
        .unwrap();
        assert!(
            validate(&wrong_kind)
                .unwrap_err()
                .to_string()
                .contains("only valid on capture steps")
        );
    }
}
