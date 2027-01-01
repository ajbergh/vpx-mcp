//! CLI-only headless simulation runner (Phase 1 of the HeadlessSim roadmap).
//!
//! Launches `<VPX_PLAYER_EXE> -HeadlessSim <spec.json>` against a disposable
//! table copy under the output root, parses the engine's `vpxsim/1` JSON-lines
//! stream from stdout, evaluates bounded assertions in vpx-mcp and writes a
//! report/receipt-shaped artifact. It is opt-in through
//! `VPX_ENABLE_HEADLESS_SIM=1`, never accepts an executable path from the
//! request and is never registered as an MCP tool. A headless run is
//! engine/script/physics evidence only, not a render/capture/controller or
//! full player compatibility test.
use crate::player_log::{DEFAULT_STUCK_BALL_MS, MAX_STUCK_BALL_MS, MIN_STUCK_BALL_MS};
use crate::runtime_common::{
    CopiedTable, allocate_fresh_dir, command_line, copy_table_with_sidecars, invalid_error,
    invalid_input, is_invalid_input, sha256_bytes, sha256_file, terminate_child, write_fresh_bytes,
    write_fresh_output, write_private_ini,
};
use crate::runtime_receipt::{
    AssertionFinding, Event, HEADLESS_SIM_SOURCE, MAX_FINDINGS, MAX_TIMELINE_EVENTS, Receipt,
    SimulationEvidence, TraceEvent, VPXSIM_PROTOCOL,
};
use anyhow::{Context, Result, bail};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::io::{BufRead, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const SCHEMA_VERSION: u32 = 1;
pub const OPT_IN_ENV: &str = "VPX_ENABLE_HEADLESS_SIM";
pub const ENGINE_ENV: &str = "VPX_PLAYER_EXE";
pub const PROTOCOL: &str = "vpxsim/1";

const MAX_REQUEST_BYTES: usize = 1024 * 1024;
const MAX_STEPS: usize = 256;
const MAX_DRIVER_BYTES: usize = 64 * 1024;
const MAX_SELF_DRIVER_PATH_CHARS: usize = 256;
const MAX_COORD: f64 = 1_000_000.0;
const MAX_VELOCITY: f64 = 1_000_000.0;
const MAX_BALL_RADIUS: f64 = 1_000.0;
const MAX_BALL_MASS: f64 = 1_000.0;
const MAX_DURATION_MS: u64 = 3_600_000;
const DEFAULT_DURATION_MS: u64 = 10_000;
const DEFAULT_FRAME_MS: f64 = 16.6667;
const DEFAULT_SIM_TIMEOUT_MS: u64 = 1_000;
const DEFAULT_SAMPLING_EVERY_MS: u64 = 100;
const DEFAULT_TIMEOUT_GRACE_MS: u64 = 30_000;
const MAX_TIMEOUT_MS: u64 = 3_600_000;
const MAX_WAIT_MS: u64 = 3_600_000;
const MAX_LINE_BYTES: usize = 256 * 1024;
const MAX_EVENTS: usize = 20_000;
const MAX_RAW_BYTES: u64 = 16 * 1024 * 1024;
const MAX_TAIL_LINES: usize = 40;
const MAX_TAIL_CHARS: usize = 512;
const MAX_NOTES: usize = 128;
const MAX_OBSERVATIONS: usize = 256;
const MAX_SCRIPT_ERRORS: usize = 256;
const MAX_ENGINE_ERRORS: usize = 64;
const MAX_ACTION_EVENTS: usize = 256;
const MAX_BALL_SAMPLES: usize = 20_000;
const MAX_FINAL_ARRAY: usize = 64;
const MAX_SCRIPT_KEYS: usize = 64;
const MAX_UNKNOWN_EVENT_TYPES: usize = 16;
const POLL_MS: u64 = 25;
const MOVEMENT_EPSILON: f64 = 0.5;

const VPX_ACTIONS: &[&str] = &[
    "LeftFlipper",
    "RightFlipper",
    "StagedLeftFlipper",
    "StagedRightFlipper",
    "LeftMagnaSave",
    "RightMagnaSave",
    "LaunchBall",
    "LeftNudge",
    "CenterNudge",
    "RightNudge",
    "Tilt",
    "AddCredit",
    "AddCredit2",
    "StartGame",
    "Lockbar",
    "PerfOverlay",
    "OpenInGameUI",
    "ExitGame",
    "VolumeDown",
    "VolumeUp",
];

const SAMPLING_CATEGORIES: &[&str] = &["balls", "flippers", "lights", "script"];

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub schema_version: u32,
    #[serde(default)]
    pub id: Option<String>,
    pub table: String,
    /// Named key action aliases to canonical VPXAction names.
    #[serde(default)]
    pub keys: BTreeMap<String, String>,
    #[serde(default)]
    pub self_driver: Option<String>,
    #[serde(default)]
    pub self_driver_file: Option<String>,
    #[serde(default)]
    pub simulation: SimulationRequest,
    /// Wall-clock cap for the engine process.
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    #[serde(default)]
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct SimulationRequest {
    pub duration_ms: Option<u64>,
    pub frame_ms: Option<f64>,
    pub physics_step_ms: Option<f64>,
    pub seed: Option<u64>,
    pub script_timeout_ms: Option<u64>,
    pub stop_on_script_error: Option<bool>,
    pub sampling_every_ms: Option<u64>,
    pub sampling_include: Option<Vec<String>>,
    pub plugins: Option<Vec<String>>,
}

#[allow(dead_code)] // player-session-compatible fields are parsed for clear rejection/validation
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub id: String,
    pub kind: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub ms: Option<u64>,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    #[serde(default, alias = "n")]
    pub number: Option<i64>,
    #[serde(default)]
    pub state: Option<bool>,
    #[serde(default)]
    pub pattern: Option<String>,
    #[serde(default)]
    pub x: Option<f64>,
    #[serde(default)]
    pub y: Option<f64>,
    #[serde(default)]
    pub z: Option<f64>,
    #[serde(default)]
    pub vx: Option<f64>,
    #[serde(default)]
    pub vy: Option<f64>,
    #[serde(default)]
    pub vz: Option<f64>,
    #[serde(default)]
    pub radius: Option<f64>,
    #[serde(default)]
    pub mass: Option<f64>,
    #[serde(default)]
    pub min_hits: Option<u32>,
    #[serde(default)]
    pub region: Option<BallRegion>,
    #[serde(default)]
    pub drained: Option<bool>,
    #[serde(default)]
    pub not_stuck: Option<bool>,
    #[serde(default)]
    pub window: Option<String>,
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
    pub delivery: Option<String>,
    #[serde(default)]
    pub hold_ms: Option<u64>,
    #[serde(default)]
    pub capture: Option<Value>,
    /// Optional explicit schedule time; cannot move backwards.
    #[serde(default)]
    pub at_ms: Option<u64>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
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

#[derive(Debug, Serialize)]
pub struct HeadlessSimReport {
    pub schema_version: u32,
    pub platform: &'static str,
    pub id: String,
    pub table: String,
    pub resolved_table: String,
    pub hashes: TableHashes,
    pub engine: EngineInfo,
    pub command_line: String,
    pub working_directory: Option<String>,
    pub work_dir: Option<String>,
    pub spec_path: Option<String>,
    pub sim_jsonl: Option<String>,
    /// `completed`, `timeout`, `failed`, `crash` or `protocol_error`.
    pub result: String,
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
    pub protocol: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done: Option<DoneEvent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol_error: Option<String>,
    pub steps: Vec<StepResult>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub script_errors: Vec<ScriptErrorEvent>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub engine_errors: Vec<EngineErrorEvent>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub action_events: Vec<ActionEvent>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub observations: Vec<MarkerObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_state: Option<FinalState>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub timeline: Vec<TraceEvent>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub timeline_truncated: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<AssertionFinding>,
    pub receipt: Receipt,
    pub notes: Vec<String>,
    pub events_seen: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unknown_event_types: Vec<String>,
    /// Always false: headless evidence is not player/render certification.
    pub runtime_tested: bool,
}

#[derive(Debug, Serialize)]
pub struct TableHashes {
    pub source_table_sha256: String,
    pub working_copy_sha256: Option<String>,
    pub effective_script_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub self_driver_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub self_driver_bytes: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct EngineInfo {
    pub exe: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<u64>,
    pub source: &'static str,
}

#[derive(Debug, Serialize)]
pub struct StepResult {
    pub id: String,
    pub kind: String,
    pub ok: bool,
    pub t_ms: u64,
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_index: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScriptErrorEvent {
    pub seq: u64,
    pub t_ms: u64,
    #[serde(rename = "type")]
    pub error_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<u64>,
    pub description: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct EngineErrorEvent {
    pub seq: u64,
    pub t_ms: u64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MarkerObservation {
    pub seq: u64,
    pub t_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ActionEvent {
    pub seq: u64,
    pub t_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DoneEvent {
    pub seq: u64,
    pub t_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ball_count: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script_errors: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BallState {
    pub id: String,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vx: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vy: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vz: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FinalState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub t_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<u64>,
    pub full: bool,
    pub ball_count: usize,
    pub balls: Vec<BallState>,
    pub flippers: Vec<Value>,
    pub lights: Vec<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script: Option<Value>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub truncated: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn platform() -> &'static str {
    if cfg!(windows) { "windows" } else { "other" }
}

fn finite_in(value: f64, limit: f64) -> bool {
    value.is_finite() && value.abs() <= limit
}

fn valid_plain_segment(input: &str, max_chars: usize) -> bool {
    if input.is_empty()
        || input.chars().count() > max_chars
        || input.contains(['/', '\\', ':', '\0'])
        || input == "."
        || input == ".."
        || input.contains("..")
        || input.chars().any(char::is_control)
    {
        return false;
    }
    true
}

fn valid_self_driver_path(input: &str) -> bool {
    if input.is_empty()
        || input.chars().count() > MAX_SELF_DRIVER_PATH_CHARS
        || input.contains('\0')
        || input.starts_with(['/', '\\'])
        || input.contains(':')
    {
        return false;
    }
    let parts: Vec<&str> = input.split(['/', '\\']).collect();
    !parts
        .iter()
        .any(|part| part.is_empty() || matches!(*part, "." | "..") || part.contains('\0'))
}

fn canonical_vpx_action(value: &str) -> Option<&'static str> {
    if value.eq_ignore_ascii_case("start") {
        return Some("StartGame");
    }
    if value.eq_ignore_ascii_case("leftmagna") {
        return Some("LeftMagnaSave");
    }
    if value.eq_ignore_ascii_case("rightmagna") {
        return Some("RightMagnaSave");
    }
    VPX_ACTIONS
        .iter()
        .copied()
        .find(|action| action.eq_ignore_ascii_case(value))
}

fn resolve_step_action(request: &Request, name: &str) -> Result<&'static str> {
    if let Some(alias) = request.keys.get(name) {
        if let Some(action) = canonical_vpx_action(alias) {
            return Ok(action);
        }
        bail!(
            "key alias '{name}' maps to '{}', which is not a known VPXAction name",
            alias
        );
    }
    if let Some(action) = canonical_vpx_action(name) {
        return Ok(action);
    }
    bail!(
        "key step names '{name}', which is neither a known VPXAction name nor an alias in the request's keys map"
    );
}

fn validate(request: &Request) -> Result<()> {
    if request.schema_version != SCHEMA_VERSION {
        bail!("schema_version must be {SCHEMA_VERSION}");
    }
    if request.table.trim().is_empty() {
        bail!("table must name a .vpx table");
    }
    if let Some(id) = &request.id
        && (id.trim().is_empty()
            || id.chars().count() > 128
            || id.contains('\0')
            || id.chars().any(char::is_control))
    {
        bail!("id must be 1-128 printable characters");
    }
    if request.steps.len() > MAX_STEPS {
        bail!("request exceeds the {MAX_STEPS}-step limit");
    }
    for (alias, action) in &request.keys {
        if alias.trim().is_empty()
            || alias.chars().count() > 128
            || alias.contains('\0')
            || alias.chars().any(char::is_control)
        {
            bail!("key alias '{alias}' must be 1-128 printable characters");
        }
        if canonical_vpx_action(action).is_none() {
            bail!(
                "key alias '{alias}' names unknown VPXAction '{}'; expected one of {}",
                action,
                VPX_ACTIONS.join(", ")
            );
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
    validate_simulation(&request.simulation)?;
    if let Some(timeout) = request.timeout_ms
        && (timeout == 0 || timeout > MAX_TIMEOUT_MS)
    {
        bail!("timeout_ms must be between 1 and {MAX_TIMEOUT_MS}");
    }
    let mut seen = BTreeSet::new();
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
        if step.capture.is_some() {
            bail!(
                "step '{}' attaches a capture, which is not supported by headless simulation v1 (no renderer); use `vpx-mcp capture` or --player-session",
                step.id
            );
        }
        match step.kind.as_str() {
            "capture" => {
                bail!(
                    "capture step '{}' is not supported by headless simulation v1 because the headless engine has no renderer; use `vpx-mcp capture` or --player-session for screenshots",
                    step.id
                );
            }
            "switch" | "switch_pulse" | "expect_switch" | "expect_coil" => {
                bail!(
                    "controller-dependent step kind '{}' on step '{}' is not supported by headless simulation v1 without an explicit controller driver; use --player-session for controller/switch/coil checks",
                    step.kind,
                    step.id
                );
            }
            "key" => {
                bail!(
                    "step '{}' uses kind 'key'; headless simulation v1 uses explicit key_down/key_up input actions",
                    step.id
                );
            }
            "wait_window" => {
                bail!(
                    "wait_window step '{}' is not supported by headless simulation v1 because there is no player window",
                    step.id
                );
            }
            "key_down" | "key_up" => {
                let name = step
                    .name
                    .as_deref()
                    .with_context(|| format!("key step '{}' needs a name", step.id))?;
                let _ = resolve_step_action(request, name)
                    .with_context(|| format!("key step '{}'", step.id))?;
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
                if let Some(timeout) = step.timeout_ms
                    && (timeout == 0 || timeout > MAX_WAIT_MS)
                {
                    bail!(
                        "wait_log step '{}' timeout_ms must be between 1 and {MAX_WAIT_MS}",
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
                let z = step.z.unwrap_or(25.0);
                if !finite_in(z, MAX_COORD) {
                    bail!(
                        "ball_inject step '{}' z must be finite and within +/-{MAX_COORD}",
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
                let radius = step.radius.unwrap_or(25.0);
                if !radius.is_finite() || radius <= 0.0 || radius > MAX_BALL_RADIUS {
                    bail!(
                        "ball_inject step '{}' radius must be greater than 0 and at most {MAX_BALL_RADIUS}",
                        step.id
                    );
                }
                let mass = step.mass.unwrap_or(1.0);
                if !mass.is_finite() || mass <= 0.0 || mass > MAX_BALL_MASS {
                    bail!(
                        "ball_inject step '{}' mass must be greater than 0 and at most {MAX_BALL_MASS}",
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
        if let Some(at_ms) = step.at_ms
            && at_ms > MAX_DURATION_MS
        {
            bail!(
                "step '{}' at_ms must be between 0 and {MAX_DURATION_MS}",
                step.id
            );
        }
    }
    Ok(())
}

fn validate_simulation(simulation: &SimulationRequest) -> Result<()> {
    if let Some(duration) = simulation.duration_ms
        && (duration == 0 || duration > MAX_DURATION_MS)
    {
        bail!("simulation.duration_ms must be between 1 and {MAX_DURATION_MS}");
    }
    if let Some(frame) = simulation.frame_ms
        && (!frame.is_finite() || frame <= 0.0 || frame > 1000.0)
    {
        bail!("simulation.frame_ms must be greater than 0 and at most 1000");
    }
    if let Some(step) = simulation.physics_step_ms
        && (!step.is_finite() || (step - 1.0).abs() > 1e-9)
    {
        bail!(
            "simulation.physics_step_ms must be 1 (the only step size supported by HeadlessSim v1)"
        );
    }
    if let Some(seed) = simulation.seed
        && seed > u64::from(u32::MAX)
    {
        bail!("simulation.seed must be between 0 and 4294967295");
    }
    if let Some(timeout) = simulation.script_timeout_ms
        && (timeout == 0 || timeout > MAX_DURATION_MS)
    {
        bail!("simulation.script_timeout_ms must be between 1 and {MAX_DURATION_MS}");
    }
    if let Some(every) = simulation.sampling_every_ms
        && (every == 0 || every > MAX_DURATION_MS)
    {
        bail!("simulation.sampling_every_ms must be between 1 and {MAX_DURATION_MS}");
    }
    if let Some(include) = &simulation.sampling_include {
        let mut unique = BTreeSet::new();
        for category in include {
            if !SAMPLING_CATEGORIES.contains(&category.as_str()) {
                bail!(
                    "simulation.sampling_include category '{category}' must be one of {}",
                    SAMPLING_CATEGORIES.join(", ")
                );
            }
            if !unique.insert(category.as_str()) {
                bail!("simulation.sampling_include has duplicate category '{category}'");
            }
        }
    }
    if let Some(plugins) = &simulation.plugins
        && !plugins.is_empty()
    {
        bail!(
            "simulation.plugins must be empty in headless simulation v1 (v1 policy loads no plugins; controller/plugin-dependent tables stay on --player-session)"
        );
    }
    Ok(())
}

struct Options {
    request: PathBuf,
    json: Option<PathBuf>,
    runtime_request: Option<PathBuf>,
    out_root: Option<PathBuf>,
}

fn parse(args: Vec<OsString>) -> Result<Options> {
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

pub fn help_text() -> &'static str {
    "--headless-sim options:\n  --request <session.json>       headless simulation request (schema_version 1)\n  --json <fresh report.json>     write the bounded report\n  --runtime-request <fresh.json> write the runtime receipt-shaped document\n  --out-root <folder>            output root for the disposable working copy\n  --help                         show this help\n\nRequires VPX_ENABLE_HEADLESS_SIM=1 (separate from VPX_ENABLE_PLAYER_SESSION=1) and resolves the engine executable only from VPX_PLAYER_EXE. Relative table paths use the shared VPX_TABLES_ROOT rule. The source table is never modified: the table and .vbs/.ini/.nix/.directb2s sidecars are copied into a fresh working directory under the output root.\n\nRequest fields: schema_version, optional id, table, optional keys (alias -> VPXAction name), optional self_driver or self_driver_file, optional simulation {duration_ms, frame_ms, physics_step_ms (must be 1), seed, script_timeout_ms, stop_on_script_error, sampling_every_ms, sampling_include, plugins (must be empty)}, optional timeout_ms, and steps. Supported step kinds: key_down/key_up (engine input actions), ball_inject (ball.create), wait (timing), wait_log (marker match), expect_ball and stuck_ball (evaluated in vpx-mcp from state/ball streams). `capture` is rejected in v1 (headless has no renderer); controller/switch/coil steps fail closed without a controller driver.\n\nEngine M1 currently reports start/ready/state/done events with balls-only state and may not execute generated actions or the VPXSim script bridge; the report records generated actions, observed action events and M1 notes honestly. A headless report is engine/script/physics evidence only, never render, capture, controller or full player compatibility certification.\n\n`--runtime-request` writes a runtime-receipt-shaped document with source `headless_sim`; `--runtime-receipt` validates it separately as engine/simulation evidence (`simulation_verified`/`simulation_diagnostic`/`rejected`, `runtime_tested=false`) and never as a player receipt."
}

pub fn cli(args: Vec<OsString>) -> u8 {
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
            "VPX_HEADLESS_SIM_INVALID_INPUT: set {OPT_IN_ENV}=1 to allow the headless simulation runner to launch the engine"
        );
        return 2;
    }
    let options = match parse(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_HEADLESS_SIM_INVALID_INPUT: {error:#}");
            return 2;
        }
    };
    let bytes = match std::fs::read(&options.request) {
        Ok(bytes) if bytes.len() <= MAX_REQUEST_BYTES => bytes,
        Ok(_) => {
            eprintln!(
                "VPX_HEADLESS_SIM_INVALID_INPUT: request exceeds the {MAX_REQUEST_BYTES}-byte limit"
            );
            return 2;
        }
        Err(error) => {
            eprintln!(
                "VPX_HEADLESS_SIM_INVALID_INPUT: cannot read {}: {error}",
                options.request.display()
            );
            return 2;
        }
    };
    let request: Request = match serde_json::from_slice(&bytes) {
        Ok(request) => request,
        Err(error) => {
            eprintln!("VPX_HEADLESS_SIM_INVALID_INPUT: invalid request JSON: {error}");
            return 2;
        }
    };
    if let Err(error) = validate(&request) {
        eprintln!("VPX_HEADLESS_SIM_INVALID_INPUT: {error:#}");
        return 2;
    }
    if let Err(error) = crate::cli_path::resolve_table_file(Path::new(&request.table)) {
        eprintln!("VPX_HEADLESS_SIM_INVALID_INPUT: {error:#}");
        return 2;
    }
    let exe_raw = match std::env::var_os(ENGINE_ENV) {
        Some(value) if !value.is_empty() => PathBuf::from(value),
        _ => {
            eprintln!(
                "VPX_HEADLESS_SIM_INVALID_INPUT: {ENGINE_ENV} is not set; point {ENGINE_ENV} at the vpinball executable"
            );
            return 2;
        }
    };
    if !exe_raw.is_file() {
        eprintln!(
            "VPX_HEADLESS_SIM_INVALID_INPUT: engine executable {} does not exist or is not a regular file",
            exe_raw.display()
        );
        return 2;
    }
    if let Some(path) = &options.json
        && path.exists()
    {
        eprintln!(
            "VPX_HEADLESS_SIM_OUTPUT_ERROR: {} already exists",
            path.display()
        );
        return 4;
    }
    if let Some(path) = &options.runtime_request
        && path.exists()
    {
        eprintln!(
            "VPX_HEADLESS_SIM_OUTPUT_ERROR: {} already exists",
            path.display()
        );
        return 4;
    }
    if let (Some(a), Some(b)) = (&options.json, &options.runtime_request)
        && a == b
    {
        eprintln!(
            "VPX_HEADLESS_SIM_INVALID_INPUT: --json and --runtime-request must name different files"
        );
        return 2;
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
                eprintln!("VPX_HEADLESS_SIM_INVALID_INPUT: {message}");
                return 2;
            }
            eprintln!("VPX_HEADLESS_SIM_EXECUTION_ERROR: {message}");
            return 4;
        }
    };
    let text = match serde_json::to_string_pretty(&report) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("VPX_HEADLESS_SIM_OUTPUT_ERROR: {error}");
            return 4;
        }
    };
    if let Some(path) = &options.json
        && let Err(error) = write_fresh_output(path, &format!("{text}\n"))
    {
        eprintln!("VPX_HEADLESS_SIM_OUTPUT_ERROR: {error}");
        return 4;
    }
    if let Some(path) = &options.runtime_request {
        let runtime = match runtime_request_document(&request, &report) {
            Ok(runtime) => runtime,
            Err(error) => {
                eprintln!("VPX_HEADLESS_SIM_INVALID_INPUT: {error:#}");
                return 2;
            }
        };
        match serde_json::to_string_pretty(&runtime) {
            Ok(text) => {
                if let Err(error) = write_fresh_output(path, &format!("{text}\n")) {
                    eprintln!("VPX_HEADLESS_SIM_OUTPUT_ERROR: {error}");
                    return 4;
                }
            }
            Err(error) => {
                eprintln!("VPX_HEADLESS_SIM_OUTPUT_ERROR: {error}");
                return 4;
            }
        }
    }
    println!("{text}");
    let all_steps_ok = report.steps.iter().all(|step| step.ok);
    let all_findings_ok = report.findings.iter().all(|finding| finding.passed);
    if report.result == "completed"
        && all_steps_ok
        && all_findings_ok
        && report.script_errors.is_empty()
    {
        0
    } else {
        3
    }
}

#[derive(Debug)]
enum PlanKind {
    Action {
        action_index: usize,
        action: String,
        action_type: String,
        state: Option<bool>,
    },
    Wait {
        until_ms: u64,
    },
    WaitLog {
        pattern: String,
        timeout_ms: Option<u64>,
    },
    ExpectBall {
        timeout_ms: Option<u64>,
        region: Option<BallRegion>,
        drained: Option<bool>,
        not_stuck: Option<bool>,
    },
    StuckBall {
        ms: u64,
    },
}

#[allow(dead_code)]
struct StepPlan {
    id: String,
    kind: String,
    at_ms: u64,
    deadline_ms: u64,
    plan: PlanKind,
}

struct PreparedSimulation {
    duration_ms: u64,
    frame_ms: f64,
    physics_step_ms: f64,
    seed: u64,
    script_timeout_ms: u64,
    stop_on_script_error: bool,
    sampling_every_ms: u64,
    sampling_include: Vec<String>,
    timeout_ms: u64,
    actions: Vec<Value>,
    steps: Vec<StepPlan>,
    spec: Value,
}

struct PreparedDriver {
    mode: &'static str,
    snippet: String,
    sha256: String,
    bytes: u64,
}

fn prepare_driver(request: &Request, out_root: &Path) -> Result<Option<PreparedDriver>> {
    let (mode, snippet) = match (&request.self_driver, &request.self_driver_file) {
        (None, None) => return Ok(None),
        (Some(text), None) => ("inline", text.clone()),
        (None, Some(relative)) => {
            let root = dunce::canonicalize(out_root).map_err(|error| {
                invalid_error(format!(
                    "Cannot resolve output root {} for self_driver_file: {error:#}",
                    out_root.display()
                ))
            })?;
            let path = dunce::canonicalize(root.join(relative)).map_err(|error| {
                invalid_error(format!(
                    "self_driver_file '{}' does not exist under {}: {error:#}",
                    relative,
                    root.display()
                ))
            })?;
            if !path.starts_with(&root) {
                return Err(invalid_error(format!(
                    "self_driver_file '{relative}' escapes the output root"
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
    if snippet.trim().is_empty() {
        bail!("self_driver must contain a VBScript snippet");
    }
    if snippet.len() > MAX_DRIVER_BYTES {
        bail!("self_driver exceeds the {MAX_DRIVER_BYTES}-byte limit");
    }
    Ok(Some(PreparedDriver {
        mode,
        sha256: sha256_bytes(snippet.as_bytes()),
        bytes: snippet.len() as u64,
        snippet,
    }))
}

fn build_plan(
    request: &Request,
    working_table: &Path,
    private_ini: &Path,
    table_ini: Option<&Path>,
    script_paths: &[String],
) -> Result<PreparedSimulation> {
    let simulation = &request.simulation;
    let frame_ms = simulation.frame_ms.unwrap_or(DEFAULT_FRAME_MS);
    let physics_step_ms = simulation.physics_step_ms.unwrap_or(1.0);
    let seed = simulation.seed.unwrap_or(1);
    let script_timeout_ms = simulation
        .script_timeout_ms
        .unwrap_or(DEFAULT_SIM_TIMEOUT_MS);
    let stop_on_script_error = simulation.stop_on_script_error.unwrap_or(true);
    let sampling_every_ms = simulation
        .sampling_every_ms
        .unwrap_or(DEFAULT_SAMPLING_EVERY_MS);
    let sampling_include = simulation.sampling_include.clone().unwrap_or_else(|| {
        vec![
            "balls".to_string(),
            "flippers".to_string(),
            "lights".to_string(),
            "script".to_string(),
        ]
    });
    let mut actions: Vec<Value> = Vec::new();
    let mut steps: Vec<StepPlan> = Vec::new();
    let mut cursor = 0u64;
    let mut scheduled_end = 0u64;
    for step in &request.steps {
        if let Some(at_ms) = step.at_ms {
            if at_ms < cursor {
                return Err(invalid_error(format!(
                    "step '{}' at_ms {at_ms} precedes the current schedule time {cursor}",
                    step.id
                )));
            }
            cursor = at_ms;
        }
        match step.kind.as_str() {
            "key_down" | "key_up" => {
                let name = step.name.as_deref().unwrap_or_default();
                let action = invalid_input(resolve_step_action(request, name))?;
                let state = step.kind == "key_down";
                let action_index = actions.len();
                actions.push(json!({
                    "atMs": cursor,
                    "type": "input",
                    "action": action,
                    "state": state,
                }));
                scheduled_end = scheduled_end.max(cursor);
                steps.push(StepPlan {
                    id: step.id.clone(),
                    kind: step.kind.clone(),
                    at_ms: cursor,
                    deadline_ms: cursor,
                    plan: PlanKind::Action {
                        action_index,
                        action: action.to_string(),
                        action_type: "input".to_string(),
                        state: Some(state),
                    },
                });
            }
            "ball_inject" => {
                let action_index = actions.len();
                actions.push(json!({
                    "atMs": cursor,
                    "type": "ball.create",
                    "x": step.x.unwrap_or(0.0),
                    "y": step.y.unwrap_or(0.0),
                    "z": step.z.unwrap_or(25.0),
                    "vx": step.vx.unwrap_or(0.0),
                    "vy": step.vy.unwrap_or(0.0),
                    "vz": step.vz.unwrap_or(0.0),
                    "radius": step.radius.unwrap_or(25.0),
                    "mass": step.mass.unwrap_or(1.0),
                }));
                scheduled_end = scheduled_end.max(cursor);
                steps.push(StepPlan {
                    id: step.id.clone(),
                    kind: step.kind.clone(),
                    at_ms: cursor,
                    deadline_ms: cursor,
                    plan: PlanKind::Action {
                        action_index,
                        action: "ball.create".to_string(),
                        action_type: "ball.create".to_string(),
                        state: None,
                    },
                });
            }
            "wait" => {
                let ms = step.ms.unwrap_or(0);
                let until = cursor.saturating_add(ms);
                if until > MAX_DURATION_MS {
                    return Err(invalid_error(format!(
                        "step '{}' schedules past the {MAX_DURATION_MS} ms duration limit",
                        step.id
                    )));
                }
                scheduled_end = scheduled_end.max(until);
                steps.push(StepPlan {
                    id: step.id.clone(),
                    kind: step.kind.clone(),
                    at_ms: cursor,
                    deadline_ms: until,
                    plan: PlanKind::Wait { until_ms: until },
                });
                cursor = until;
            }
            "wait_log" => {
                let pattern = step.pattern.clone().unwrap_or_default();
                if let Some(timeout) = step.timeout_ms {
                    let deadline = cursor.saturating_add(timeout);
                    if deadline <= MAX_DURATION_MS + MAX_WAIT_MS {
                        scheduled_end = scheduled_end.max(deadline.min(MAX_DURATION_MS));
                    }
                }
                let deadline_ms = step
                    .timeout_ms
                    .map(|timeout| cursor.saturating_add(timeout))
                    .unwrap_or(cursor);
                steps.push(StepPlan {
                    id: step.id.clone(),
                    kind: step.kind.clone(),
                    at_ms: cursor,
                    deadline_ms,
                    plan: PlanKind::WaitLog {
                        pattern,
                        timeout_ms: step.timeout_ms,
                    },
                });
            }
            "expect_ball" => {
                if let Some(timeout) = step.timeout_ms {
                    scheduled_end = scheduled_end.max(cursor.saturating_add(timeout));
                }
                steps.push(StepPlan {
                    id: step.id.clone(),
                    kind: step.kind.clone(),
                    at_ms: cursor,
                    deadline_ms: step
                        .timeout_ms
                        .map(|timeout| cursor.saturating_add(timeout))
                        .unwrap_or(cursor),
                    plan: PlanKind::ExpectBall {
                        timeout_ms: step.timeout_ms,
                        region: step.region.clone(),
                        drained: step.drained,
                        not_stuck: step.not_stuck,
                    },
                });
            }
            "stuck_ball" => {
                let ms = step.ms.unwrap_or(DEFAULT_STUCK_BALL_MS);
                let deadline = cursor.saturating_add(ms);
                scheduled_end = scheduled_end.max(deadline);
                steps.push(StepPlan {
                    id: step.id.clone(),
                    kind: step.kind.clone(),
                    at_ms: cursor,
                    deadline_ms: deadline,
                    plan: PlanKind::StuckBall { ms },
                });
            }
            other => bail!("unsupported step kind '{other}'"),
        }
    }
    if scheduled_end > MAX_DURATION_MS {
        return Err(invalid_error(format!(
            "steps schedule to {scheduled_end} ms, past the {MAX_DURATION_MS} ms duration limit"
        )));
    }
    let duration_ms = match simulation.duration_ms {
        Some(duration) => {
            if duration < scheduled_end {
                return Err(invalid_error(format!(
                    "steps schedule to {scheduled_end} ms but simulation.duration_ms is {duration}"
                )));
            }
            duration
        }
        None => DEFAULT_DURATION_MS.max(scheduled_end),
    };
    let timeout_ms = request.timeout_ms.unwrap_or_else(|| {
        duration_ms
            .saturating_add(DEFAULT_TIMEOUT_GRACE_MS)
            .min(MAX_TIMEOUT_MS)
    });
    let mut simulation_json = json!({
        "durationMs": duration_ms,
        "frameMs": frame_ms,
        "physicsStepMs": physics_step_ms,
        "seed": seed,
        "scriptTimeoutMs": script_timeout_ms,
        "stopOnScriptError": stop_on_script_error,
        "plugins": [],
    });
    if let Some(object) = simulation_json.as_object_mut() {
        object.insert("physicsStepMs".into(), json!(1.0));
    }
    let mut spec = json!({
        "version": 1,
        "table": working_table.display().to_string(),
        "ini": private_ini.display().to_string(),
        "scripts": script_paths,
        "simulation": simulation_json,
        "actions": actions,
        "sampling": {
            "everyMs": sampling_every_ms,
            "include": sampling_include,
        },
    });
    if let Some(path) = table_ini
        && let Some(object) = spec.as_object_mut()
    {
        object.insert("tableIni".into(), Value::String(path.display().to_string()));
    }
    Ok(PreparedSimulation {
        duration_ms,
        frame_ms,
        physics_step_ms,
        seed,
        script_timeout_ms,
        stop_on_script_error,
        sampling_every_ms,
        sampling_include,
        timeout_ms,
        actions,
        steps,
        spec,
    })
}

pub fn run(request: &Request, out_root: &Path) -> Result<HeadlessSimReport> {
    invalid_input(validate(request))?;
    let table = invalid_input(
        crate::cli_path::resolve_table_file(Path::new(&request.table))
            .with_context(|| format!("Cannot resolve table '{}'", request.table)),
    )?;
    let exe = match std::env::var_os(ENGINE_ENV) {
        Some(value) if !value.is_empty() => PathBuf::from(value),
        _ => {
            return Err(invalid_error(format!(
                "{ENGINE_ENV} is not set; point {ENGINE_ENV} at the vpinball executable"
            )));
        }
    };
    if !exe.is_file() {
        return Err(invalid_error(format!(
            "engine executable {} does not exist or is not a regular file",
            exe.display()
        )));
    }
    let exe = dunce::canonicalize(&exe)
        .with_context(|| format!("Cannot resolve engine executable {}", exe.display()))?;
    let start = Instant::now();
    let source_table_sha256 = sha256_file(&table)
        .with_context(|| format!("Cannot hash source table {}", table.display()))?;
    std::fs::create_dir_all(out_root)
        .with_context(|| format!("Cannot create output root {}", out_root.display()))?;
    let out_root = dunce::canonicalize(out_root)
        .with_context(|| format!("Cannot resolve output root {}", out_root.display()))?;
    let mut notes: Vec<String> = Vec::new();
    let stem = table
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("table")
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-') {
                ch
            } else {
                '_'
            }
        })
        .take(48)
        .collect::<String>();
    let stem = if stem.is_empty() {
        "table".to_string()
    } else {
        stem
    };
    let work_dir = allocate_fresh_dir(
        &out_root.join("headless-sim"),
        &format!("{stem}-{}", std::process::id()),
    )
    .with_context(|| "Cannot allocate fresh headless simulation working directory")?;
    let copied: CopiedTable = copy_table_with_sidecars(&table, &work_dir, &mut notes)
        .with_context(|| "Cannot prepare disposable table copy")?;
    for (extension, path) in &copied.sidecars {
        notes.push(format!(
            "copied table-local .{extension} sidecar {} into the disposable working directory",
            path.display()
        ));
    }
    let working_table = copied.table.clone();
    let working_copy_sha256 = sha256_file(&working_table).ok();
    let sidecar_vbs = copied
        .sidecars
        .iter()
        .find(|(extension, _)| extension == "vbs")
        .map(|(_, path)| path.clone());
    let (effective_script_sha256, script_source) = if let Some(sidecar) = &sidecar_vbs {
        match std::fs::read(sidecar) {
            Ok(bytes) => (Some(sha256_bytes(&bytes)), Some("sidecar".to_string())),
            Err(error) => {
                notes.push(format!(
                    "effective script hash unavailable (cannot read {}): {error}",
                    sidecar.display()
                ));
                (None, None)
            }
        }
    } else {
        match crate::gamedata_resilience::read_script(&working_table) {
            Ok((script, _)) => (
                Some(sha256_bytes(script.as_bytes())),
                Some("embedded".to_string()),
            ),
            Err(error) => {
                notes.push(format!(
                    "effective script hash unavailable (cannot read embedded script): {error:#}"
                ));
                (None, None)
            }
        }
    };
    let table_ini = copied
        .sidecars
        .iter()
        .find(|(extension, _)| extension == "ini")
        .or_else(|| {
            copied
                .sidecars
                .iter()
                .find(|(extension, _)| extension == "nix")
        })
        .map(|(_, path)| path.clone());
    let prefs = work_dir.join("prefs");
    std::fs::create_dir_all(&prefs)
        .with_context(|| format!("Cannot create private prefs {}", prefs.display()))?;
    let pinmame = work_dir.join("pinmame");
    std::fs::create_dir_all(pinmame.join("nvram"))
        .with_context(|| format!("Cannot create private PinMAME folder {}", pinmame.display()))?;
    let appdata = work_dir.join("appdata");
    std::fs::create_dir_all(&appdata)
        .with_context(|| format!("Cannot create isolated APPDATA {}", appdata.display()))?;
    let private_ini = work_dir.join("vpx-mcp-headless.ini");
    write_private_ini(&private_ini, &pinmame)
        .with_context(|| "Cannot write isolated headless settings file")?;
    let harness = work_dir.join("harness");
    std::fs::create_dir_all(&harness)
        .with_context(|| format!("Cannot create harness folder {}", harness.display()))?;
    let spec_path = harness.join("spec.json");
    let sim_jsonl_path = harness.join("sim.jsonl");
    let prepared_driver = prepare_driver(request, &out_root)?;
    let mut script_paths = Vec::new();
    let driver_sha256 = prepared_driver.as_ref().map(|driver| driver.sha256.clone());
    let driver_bytes = prepared_driver.as_ref().map(|driver| driver.bytes);
    if let Some(driver) = &prepared_driver {
        let driver_path = harness.join("driver.vbs");
        write_fresh_bytes(&driver_path, driver.snippet.as_bytes())
            .with_context(|| format!("Cannot write driver script {}", driver_path.display()))?;
        script_paths.push(driver_path.display().to_string());
        notes.push(format!(
            "attached {} self-driver snippet via engine spec scripts ({}, {} bytes, driver_sha256={}); source table was not modified",
            driver.mode, driver.mode, driver.bytes, driver.sha256
        ));
    }
    let plan = build_plan(
        request,
        &working_table,
        &private_ini,
        table_ini.as_deref(),
        &script_paths,
    )?;
    let spec_text = serde_json::to_string_pretty(&plan.spec)
        .context("Cannot serialize headless simulation specification")?;
    write_fresh_bytes(&spec_path, format!("{spec_text}\n").as_bytes()).with_context(|| {
        format!(
            "Cannot write headless simulation specification {}",
            spec_path.display()
        )
    })?;
    let args = vec![
        "-Ini".to_string(),
        private_ini.display().to_string(),
        "-PrefPath".to_string(),
        prefs.display().to_string(),
        "-HeadlessSim".to_string(),
        spec_path.display().to_string(),
    ];
    let launch_line = command_line(&exe, &args);
    let working_directory_text = Some(work_dir.display().to_string());
    let sim_file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&sim_jsonl_path)
        .with_context(|| {
            format!(
                "Cannot create raw simulation log {}",
                sim_jsonl_path.display()
            )
        })?;
    let mut command = Command::new(&exe);
    command
        .args(&args)
        .current_dir(&work_dir)
        .env("APPDATA", &appdata)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command
        .spawn()
        .with_context(|| format!("Cannot launch headless engine {}", exe.display()))?;
    let pid = child.id();
    let mut collector = StreamCollector::default();
    let mut raw_writer = BufWriter::new(sim_file);
    let mut raw_bytes = 0u64;
    let (tx, rx) = mpsc::channel::<StreamMsg>();
    let stdout_handle = spawn_stream_reader(child.stdout.take(), false, tx.clone());
    let stderr_handle = spawn_stream_reader(child.stderr.take(), true, tx.clone());
    drop(tx);
    let deadline = Instant::now() + Duration::from_millis(plan.timeout_ms);
    let mut exit_code: Option<i32> = None;
    let mut child_done = false;
    let mut stdout_eof = false;
    let mut stderr_eof = false;
    let mut timed_out = false;
    let mut protocol_error: Option<String> = None;
    loop {
        if timed_out || protocol_error.is_some() {
            break;
        }
        if child_done && stdout_eof && stderr_eof {
            break;
        }
        let now = Instant::now();
        if now >= deadline {
            timed_out = true;
            break;
        }
        let wait = deadline
            .saturating_duration_since(now)
            .min(Duration::from_millis(POLL_MS));
        match rx.recv_timeout(wait) {
            Ok(StreamMsg::Line {
                is_stderr,
                bytes,
                oversized,
            }) => {
                if is_stderr {
                    if oversized {
                        push_tail(
                            &mut collector.stderr_tail,
                            "<oversized stderr line>".to_string(),
                        );
                    } else {
                        let text = String::from_utf8_lossy(&bytes);
                        push_tail(
                            &mut collector.stderr_tail,
                            text.trim_end_matches(['\r', '\n']).to_string(),
                        );
                    }
                } else if oversized {
                    protocol_error = Some(format!(
                        "engine stdout line exceeded the {MAX_LINE_BYTES}-byte limit"
                    ));
                    break;
                } else {
                    if raw_bytes < MAX_RAW_BYTES {
                        let remaining = (MAX_RAW_BYTES - raw_bytes) as usize;
                        let write_len = bytes.len().min(remaining);
                        let _ = raw_writer.write_all(&bytes[..write_len]);
                        if bytes.last().is_some_and(|byte| *byte != b'\n') {
                            let _ = raw_writer.write_all(b"\n");
                        }
                        raw_bytes += bytes.len() as u64;
                    } else {
                        collector.raw_truncated = true;
                    }
                    match std::str::from_utf8(&bytes) {
                        Ok(text) => {
                            let trimmed = text.trim_end_matches(['\r', '\n']);
                            if let Some(rest) = trimmed.strip_prefix("VPXSIM ") {
                                let protocol_line = format!("VPXSIM {rest}");
                                if let Err(message) =
                                    collector.process_protocol_line(&protocol_line)
                                {
                                    protocol_error = Some(message);
                                    break;
                                }
                            } else if trimmed.starts_with("VPXSIM") {
                                protocol_error = Some(format!(
                                    "malformed VPXSIM line prefix: {}",
                                    truncate_chars(trimmed, 160)
                                ));
                                break;
                            } else if !trimmed.is_empty() {
                                push_tail(&mut collector.stdout_tail, trimmed.to_string());
                            }
                        }
                        Err(_) => {
                            let lossy = String::from_utf8_lossy(&bytes);
                            let trimmed = lossy.trim_end_matches(['\r', '\n']);
                            if trimmed.starts_with("VPXSIM") {
                                protocol_error =
                                    Some("engine VPXSIM line is not valid UTF-8".to_string());
                                break;
                            } else if !trimmed.is_empty() {
                                push_tail(&mut collector.stdout_tail, trimmed.to_string());
                            }
                        }
                    }
                }
            }
            Ok(StreamMsg::Eof { is_stderr }) => {
                if is_stderr {
                    stderr_eof = true;
                } else {
                    stdout_eof = true;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                stdout_eof = true;
                stderr_eof = true;
            }
        }
        if !child_done {
            match child.try_wait() {
                Ok(Some(status)) => {
                    exit_code = status.code();
                    child_done = true;
                }
                Ok(None) => {}
                Err(_) => {}
            }
        }
    }
    let _ = raw_writer.flush();
    drop(raw_writer);
    drop(rx);
    if !child_done {
        let outcome = terminate_child(&mut child, pid);
        if exit_code.is_none() {
            exit_code = outcome.exit_code;
        }
    }
    // A descendant can retain a pipe after the engine exits. Only join
    // readers that have finished reading, even on protocol errors.
    if stdout_eof {
        let _ = stdout_handle.join();
    }
    if stderr_eof {
        let _ = stderr_handle.join();
    }
    if collector.raw_truncated {
        push_note(
            &mut notes,
            format!(
                "raw sim.jsonl was capped at {MAX_RAW_BYTES} bytes; later engine output is not in the raw file"
            ),
        );
    }
    if timed_out {
        push_note(
            &mut notes,
            format!(
                "engine execution or output collection exceeded the {} ms timeout",
                plan.timeout_ms
            ),
        );
    }
    if let Some(message) = &protocol_error {
        push_note(&mut notes, format!("VPXSIM protocol error: {message}"));
    }
    collector.finish_notes(&mut notes);

    let observed_script_errors = collector.script_errors.len() as u64;
    let done_script_errors = collector
        .done
        .as_ref()
        .and_then(|done| done.script_errors)
        .unwrap_or(0);
    let has_script_errors = observed_script_errors > 0 || done_script_errors > 0;
    let script_error_count = observed_script_errors.max(done_script_errors.min(MAX_EVENTS as u64));

    let mut result = classify_result(
        timed_out,
        protocol_error.as_deref(),
        exit_code,
        collector.saw_done,
        collector.saw_error,
        has_script_errors,
    );
    let mut steps_results = Vec::new();
    let mut findings = Vec::new();
    evaluate_steps(
        &plan,
        &collector,
        &mut steps_results,
        &mut findings,
        &mut notes,
    );
    for step in &steps_results {
        if !step.ok {
            push_note(
                &mut notes,
                format!("step '{}' ({}) failed: {}", step.id, step.kind, step.detail),
            );
        }
    }
    for finding in findings.iter().filter(|finding| !finding.passed) {
        push_note(
            &mut notes,
            format!(
                "assertion {} ({}) failed: {}",
                finding.step_id, finding.kind, finding.detail
            ),
        );
    }
    if collector.action_events.is_empty() && !plan.actions.is_empty() {
        push_note(
            &mut notes,
            format!(
                "{} action(s) were written to the engine spec, but the engine emitted no action events; action/ball-inject execution may be unavailable in this engine build (M1)",
                plan.actions.len()
            ),
        );
    }
    if let Some(state) = &collector.final_state
        && state.flippers.is_empty()
        && state.lights.is_empty()
        && state.script.is_none()
    {
        push_note(
            &mut notes,
            "final state contains balls only; this engine build may not report flippers/lights/script values yet (engine M1 state is balls-only)",
        );
    }
    if collector.final_state.is_none() && !timed_out && protocol_error.is_none() {
        push_note(&mut notes, "no VPXSIM state event was received");
    }
    if !collector.script_errors.is_empty() {
        push_note(
            &mut notes,
            format!(
                "{} script_error event(s) received; first: {}",
                collector.script_errors.len(),
                collector.script_errors[0].description
            ),
        );
    }
    if done_script_errors > observed_script_errors {
        push_note(
            &mut notes,
            format!(
                "engine done event reported {done_script_errors} script error(s); {observed_script_errors} script_error event(s) were received"
            ),
        );
    }

    if result == "completed" && (has_script_errors || collector.saw_error) {
        result = "failed".to_string();
    }
    let id = request
        .id
        .clone()
        .unwrap_or_else(|| format!("headless:{stem}"));
    let duration_ms = start.elapsed().as_millis() as u64;
    let effective_hash = effective_script_sha256
        .clone()
        .unwrap_or_else(|| source_table_sha256.clone());
    let injected_diagnostics =
        prepared_driver.is_some() || !plan.actions.is_empty() || !collector.observations.is_empty();
    let frames = collector
        .final_state
        .as_ref()
        .and_then(|state| state.frame)
        .filter(|frame| *frame > 0);
    let physics_steps = collector
        .final_state
        .as_ref()
        .and_then(|state| state.t_ms)
        .filter(|steps| *steps > 0);
    let engine_build = collector.engine_build.filter(|build| *build > 0);
    let engine_version = collector.engine_version.clone();
    let simulation_evidence = SimulationEvidence {
        protocol: VPXSIM_PROTOCOL.to_string(),
        duration_ms: plan.duration_ms,
        frame_ms: plan.frame_ms,
        physics_step_ms: plan.physics_step_ms,
        seed: plan.seed,
        script_timeout_ms: plan.script_timeout_ms,
        stop_on_script_error: plan.stop_on_script_error,
        sampling_every_ms: plan.sampling_every_ms,
        sampling_include: plan.sampling_include.clone(),
        actions_generated: plan.actions.len() as u64,
        state_events: collector.state_events,
        marker_events: collector.marker_events,
        action_events: collector.action_event_count,
        script_error_count,

        unknown_event_count: collector.unknown_event_count,
        frames,
        physics_steps,
        engine_version: engine_version.clone(),
        engine_build,
    };
    let mut receipt_events: Vec<Event> = Vec::new();
    for step in &steps_results {
        match step.kind.as_str() {
            "key_down" | "key_up" => {
                if let Some(action) = &step.action {
                    receipt_events.push(Event {
                        t_ms: step.t_ms,
                        kind: "input".into(),
                        name: action.clone(),
                        value: step.state.map(|state| if state { 1 } else { 0 }),
                        planned: Some(true),
                    });
                }
            }
            "ball_inject" => receipt_events.push(Event {
                t_ms: step.t_ms,
                kind: "input".into(),
                name: "ball_inject".into(),
                value: None,
                planned: Some(true),
            }),
            "wait" => receipt_events.push(Event {
                t_ms: step.t_ms,
                kind: "observation".into(),
                name: step.id.clone(),
                value: Some(1),
                planned: None,
            }),
            _ if step.ok => receipt_events.push(Event {
                t_ms: step.t_ms,
                kind: "observation".into(),
                name: step.id.clone(),
                value: Some(1),
                planned: None,
            }),
            _ => {}
        }
    }
    let receipt = Receipt {
        source: HEADLESS_SIM_SOURCE.to_string(),
        candidate_sha256: source_table_sha256.clone(),
        effective_script_sha256: effective_hash,
        player_build: 0,
        platform: platform().to_string(),
        result: result.clone(),
        injected_diagnostics,
        includes: vec![sim_jsonl_path.display().to_string()],
        events: receipt_events,
        captures: Vec::new(),
        stop: None,
        nvram: None,
        runtime_errors: Vec::new(),
        state_observations: Vec::new(),
        self_driver: None,
        nvram_fixture: None,
        observation_summary: None,
        background: None,
        timeline: collector.timeline.clone(),
        findings: findings.clone(),
        timeline_truncated: collector.timeline_truncated,
        engine_build,
        engine_version,
        protocol: Some(VPXSIM_PROTOCOL.to_string()),
        simulation: Some(simulation_evidence),
        note: Some(
            "Headless simulation evidence only (engine/script/physics): not rendering, capture, controller/NVRAM or full player compatibility certification."
                .to_string(),
        ),
    };
    push_note(
        &mut notes,
        "headless simulation evidence only: not rendering, capture, controller/NVRAM or full player compatibility certification; runtime_tested=false",
    );
    push_note(
        &mut notes,
        "runtime-request documents use source 'headless_sim' and are validated separately by --runtime-receipt as engine/simulation evidence only, never as player receipts",
    );
    Ok(HeadlessSimReport {
        schema_version: SCHEMA_VERSION,
        platform: platform(),
        id,
        table: request.table.clone(),
        resolved_table: table.display().to_string(),
        hashes: TableHashes {
            source_table_sha256,
            working_copy_sha256,
            effective_script_sha256,
            script_source,
            self_driver_sha256: driver_sha256,
            self_driver_bytes: driver_bytes,
        },
        engine: EngineInfo {
            exe: exe.display().to_string(),
            version: collector.engine_version.clone(),
            build: collector.engine_build,
            source: ENGINE_ENV,
        },
        command_line: launch_line,
        working_directory: working_directory_text,
        work_dir: Some(work_dir.display().to_string()),
        spec_path: Some(spec_path.display().to_string()),
        sim_jsonl: Some(sim_jsonl_path.display().to_string()),
        result,
        exit_code,
        duration_ms,
        protocol: PROTOCOL.to_string(),
        done: collector.done.clone(),
        protocol_error,
        steps: steps_results,
        script_errors: collector.script_errors.clone(),
        engine_errors: collector.engine_errors.clone(),
        action_events: collector.action_events.clone(),
        observations: collector.observations.clone(),
        final_state: collector.final_state.clone(),
        timeline: collector.timeline.clone(),
        timeline_truncated: collector.timeline_truncated,
        findings,
        receipt,
        notes,
        events_seen: collector.events_seen,
        unknown_event_types: collector.unknown_event_types.iter().cloned().collect(),
        runtime_tested: false,
    })
}

fn classify_result(
    timed_out: bool,
    protocol_error: Option<&str>,
    exit_code: Option<i32>,
    saw_done: bool,
    saw_error: bool,
    has_script_errors: bool,
) -> String {
    if timed_out {
        return "timeout".to_string();
    }
    if protocol_error.is_some() {
        return "protocol_error".to_string();
    }
    if exit_code == Some(0) && !saw_done {
        return "protocol_error".to_string();
    }
    match exit_code {
        Some(0) => {
            if saw_error || has_script_errors {
                "failed".to_string()
            } else {
                "completed".to_string()
            }
        }
        Some(3) => "timeout".to_string(),
        Some(1) | Some(2) => "failed".to_string(),
        Some(_) | None => "crash".to_string(),
    }
}

#[allow(clippy::too_many_arguments)]
fn evaluate_steps(
    plan: &PreparedSimulation,
    collector: &StreamCollector,
    steps: &mut Vec<StepResult>,
    findings: &mut Vec<AssertionFinding>,
    notes: &mut Vec<String>,
) {
    for step_plan in &plan.steps {
        let mut result = StepResult {
            id: step_plan.id.clone(),
            kind: step_plan.kind.clone(),
            ok: true,
            t_ms: step_plan.at_ms,
            detail: String::new(),
            action: None,
            state: None,
            action_index: None,
            executed: None,
            wait_ms: None,
        };
        match &step_plan.plan {
            PlanKind::Action {
                action_index,
                action,
                action_type,
                state,
            } => {
                result.action = Some(action.clone());
                result.state = *state;
                result.action_index = Some(*action_index);
                let matched = collector.action_events.iter().any(|event| {
                    action_event_matches(event, *action_index, action_type, action, *state)
                });
                if matched {
                    result.ok = true;
                    result.executed = Some(true);
                    result.detail = format!(
                        "action '{}' (index {}) observed in VPXSIM action events",
                        action, action_index
                    );
                    result.t_ms = collector
                        .action_events
                        .iter()
                        .find(|event| {
                            action_event_matches(event, *action_index, action_type, action, *state)
                        })
                        .map(|event| event.t_ms)
                        .unwrap_or(step_plan.at_ms);
                } else if collector.action_events.is_empty() {
                    result.ok = true;
                    result.executed = Some(false);
                    result.detail = format!(
                        "action '{}' scheduled at {} ms in the engine spec; engine emitted no action events (action execution may be unavailable in this engine build, M1)",
                        action, step_plan.at_ms
                    );
                } else {
                    result.ok = false;
                    result.executed = Some(false);
                    result.detail = format!(
                        "engine emitted {} action event(s) but none matched planned action '{}' (index {})",
                        collector.action_events.len(),
                        action,
                        action_index
                    );
                }
            }
            PlanKind::Wait { until_ms } => {
                let wait_ms = step_plan.at_ms.abs_diff(*until_ms);
                result.wait_ms = Some(wait_ms);
                result.t_ms = *until_ms;
                result.detail = format!(
                    "scheduled wait {wait_ms} ms ({} ms -> {} ms)",
                    step_plan.at_ms, until_ms
                );
            }
            PlanKind::WaitLog {
                pattern,
                timeout_ms,
            } => {
                let end = timeout_ms
                    .map(|timeout| step_plan.at_ms.saturating_add(timeout))
                    .unwrap_or(u64::MAX);
                let matched = collector.observations.iter().find(|observation| {
                    observation.t_ms >= step_plan.at_ms
                        && observation.t_ms <= end
                        && marker_matches(observation, pattern)
                });
                if let Some(observation) = matched {
                    result.ok = true;
                    result.t_ms = observation.t_ms;
                    result.detail = format!(
                        "matched marker {} at {} ms (pattern '{}')",
                        marker_label(observation),
                        observation.t_ms,
                        pattern
                    );
                } else {
                    result.ok = false;
                    result.detail = format!(
                        "no marker/script_state event matched pattern '{}' in the {} ms window",
                        pattern,
                        timeout_ms.unwrap_or(plan.duration_ms)
                    );
                }
            }
            PlanKind::ExpectBall {
                timeout_ms,
                region,
                drained,
                not_stuck,
            } => {
                let end = timeout_ms
                    .map(|timeout| step_plan.at_ms.saturating_add(timeout))
                    .unwrap_or(u64::MAX);
                let finding = evaluate_expect_ball(
                    &step_plan.id,
                    step_plan.at_ms,
                    end,
                    region.as_ref(),
                    *drained,
                    *not_stuck,
                    collector,
                );
                result.ok = finding.passed;
                result.detail =
                    truncate_chars(&format!("{}: {}", step_plan.kind, finding.detail), 512);
                result.t_ms = step_plan.at_ms;
                if findings.len() < MAX_FINDINGS {
                    findings.push(finding);
                } else {
                    push_note(
                        notes,
                        format!("assertion findings truncated at the {MAX_FINDINGS}-finding limit"),
                    );
                }
            }
            PlanKind::StuckBall { ms } => {
                let finding = evaluate_stuck_ball(
                    &step_plan.id,
                    step_plan.at_ms,
                    *ms,
                    collector,
                    plan.duration_ms,
                );
                result.ok = finding.passed;
                result.detail =
                    truncate_chars(&format!("{}: {}", step_plan.kind, finding.detail), 512);
                result.t_ms = step_plan.at_ms;
                if findings.len() < MAX_FINDINGS {
                    findings.push(finding);
                } else {
                    push_note(
                        notes,
                        format!("assertion findings truncated at the {MAX_FINDINGS}-finding limit"),
                    );
                }
            }
        }
        steps.push(result);
    }
}

fn action_event_matches(
    event: &ActionEvent,
    action_index: usize,
    action_type: &str,
    action: &str,
    state: Option<bool>,
) -> bool {
    if let Some(index) = event.index {
        return index == action_index as u64;
    }
    if action_type == "input" {
        let type_matches = event
            .action_type
            .as_deref()
            .is_none_or(|value| value.eq_ignore_ascii_case("input"));
        let action_matches = event
            .action
            .as_deref()
            .is_some_and(|value| value.eq_ignore_ascii_case(action));
        let state_matches = match (event.state, state) {
            (Some(observed), Some(expected)) => observed == expected,
            _ => true,
        };
        type_matches && action_matches && state_matches
    } else if action_type == "ball.create" {
        event.action_type.as_deref().is_some_and(|value| {
            value.eq_ignore_ascii_case("ball.create")
                || value.eq_ignore_ascii_case("ball_create")
                || value.eq_ignore_ascii_case("ballcreate")
        }) || event
            .action
            .as_deref()
            .is_some_and(|value| value.eq_ignore_ascii_case("ball.create"))
    } else {
        false
    }
}

#[derive(Debug, Clone)]
struct BallSample {
    id: String,
    t_ms: u64,
    x: f64,
    y: f64,
    z: f64,
}

#[derive(Debug, Clone, Copy)]
struct BallCountSample {
    t_ms: u64,
    count: usize,
}

fn triples_in_window<'a>(samples: &'a [BallSample], start: u64, end: u64) -> Vec<&'a BallSample> {
    samples
        .iter()
        .filter(|sample| sample.t_ms >= start && sample.t_ms <= end)
        .collect()
}

fn stuck_analysis(samples: &[&BallSample], threshold_ms: u64) -> (bool, Option<u64>, usize) {
    let mut by_ball: BTreeMap<&str, Vec<&BallSample>> = BTreeMap::new();
    for sample in samples {
        by_ball.entry(sample.id.as_str()).or_default().push(*sample);
    }
    let mut detected = false;
    let mut max_span: Option<u64> = None;
    for mut ball_samples in by_ball.into_values() {
        ball_samples.sort_by_key(|sample| sample.t_ms);
        let Some(first) = ball_samples.first() else {
            continue;
        };
        let mut anchor = *first;
        for sample in ball_samples.iter().skip(1) {
            let dx = sample.x - anchor.x;
            let dy = sample.y - anchor.y;
            let dz = sample.z - anchor.z;
            if dx * dx + dy * dy + dz * dz > MOVEMENT_EPSILON * MOVEMENT_EPSILON {
                anchor = *sample;
            } else {
                let span = sample.t_ms.saturating_sub(anchor.t_ms);
                max_span = Some(max_span.map_or(span, |current| current.max(span)));
                if span >= threshold_ms {
                    detected = true;
                }
            }
        }
    }
    (detected, max_span, samples.len())
}

fn latest_ball_count_in_window(counts: &[BallCountSample], start: u64, end: u64) -> Option<usize> {
    counts
        .iter()
        .filter(|sample| sample.t_ms >= start && sample.t_ms <= end)
        .max_by_key(|sample| sample.t_ms)
        .map(|sample| sample.count)
}

fn evaluate_expect_ball(
    step_id: &str,
    start: u64,
    end: u64,
    region: Option<&BallRegion>,
    drained: Option<bool>,
    not_stuck: Option<bool>,
    collector: &StreamCollector,
) -> AssertionFinding {
    let samples = triples_in_window(&collector.ball_samples, start, end);
    let latest_count = latest_ball_count_in_window(&collector.ball_counts, start, end);
    let mut conditions = Vec::new();
    let mut details = Vec::new();
    let mut expected = Map::new();
    let mut observed = Map::new();
    if let Some(region) = region {
        let matching = samples.iter().find(|sample| {
            sample.x >= region.min_x
                && sample.x <= region.max_x
                && sample.y >= region.min_y
                && sample.y <= region.max_y
                && region.min_z.is_none_or(|min| sample.z >= min)
                && region.max_z.is_none_or(|max| sample.z <= max)
        });
        let position = matching.copied().or_else(|| samples.last().copied());
        let inside = matching.is_some();
        conditions.push(inside);
        details.push(format!(
            "ball position {} inside region {}",
            position
                .map(|sample| format!("({},{},{})", sample.x, sample.y, sample.z))
                .unwrap_or_else(|| "unobserved".into()),
            if inside { "matched" } else { "not matched" }
        ));
        expected.insert(
            "region".into(),
            json!({
                "min_x": region.min_x,
                "max_x": region.max_x,
                "min_y": region.min_y,
                "max_y": region.max_y,
                "min_z": region.min_z,
                "max_z": region.max_z,
            }),
        );
        observed.insert(
            "position".into(),
            position.map_or(
                Value::Null,
                |sample| json!({"x": sample.x, "y": sample.y, "z": sample.z}),
            ),
        );
    }
    if let Some(expected_drained) = drained {
        let passed = if expected_drained {
            latest_count == Some(0)
        } else {
            latest_count.is_some_and(|count| count > 0) || !samples.is_empty()
        };
        conditions.push(passed);
        details.push(format!(
            "drained={expected_drained} observed ball_count={:?}",
            latest_count
        ));
        expected.insert("drained".into(), json!(expected_drained));
        observed.insert("drained".into(), json!(passed));
    }
    if let Some(expected_not_stuck) = not_stuck {
        let (detected, stationary_ms, sample_count) =
            stuck_analysis(&samples, DEFAULT_STUCK_BALL_MS);
        let ball_evidence = !samples.is_empty();
        let passed = if expected_not_stuck {
            ball_evidence && !detected
        } else {
            detected
        };
        conditions.push(passed);
        details.push(format!(
            "not_stuck={expected_not_stuck} detected={detected} stationary_ms={:?} samples={sample_count}",
            stationary_ms
        ));
        expected.insert("not_stuck".into(), json!(expected_not_stuck));
        observed.insert("stuck_ball_detected".into(), json!(detected));
    }
    let ball_count_value = latest_count.map_or(Value::Null, |count| json!(count));
    observed.insert("ball_count".into(), ball_count_value);
    let passed = !conditions.is_empty() && conditions.iter().all(|condition| *condition);
    AssertionFinding {
        step_id: step_id.to_string(),
        kind: "expect_ball".to_string(),
        passed,
        detail: truncate_chars(&details.join("; "), 512),
        expected: Some(Value::Object(expected)),
        observed: Some(Value::Object(observed)),
    }
}

fn evaluate_stuck_ball(
    step_id: &str,
    start: u64,
    threshold_ms: u64,
    collector: &StreamCollector,
    _duration_ms: u64,
) -> AssertionFinding {
    let samples = triples_in_window(&collector.ball_samples, start, u64::MAX);
    let (detected, stationary_ms, sample_count) = stuck_analysis(&samples, threshold_ms);
    let ball_evidence = !samples.is_empty();
    let passed = ball_evidence && !detected;
    let detail = if ball_evidence {
        format!(
            "stuck ball detected={} stationary_ms={} threshold_ms={}",
            detected,
            stationary_ms
                .map(|value| value.to_string())
                .unwrap_or_else(|| "null".to_string()),
            threshold_ms
        )
    } else {
        format!(
            "no ball position evidence for stuck_ball (need state events with balls); threshold_ms={threshold_ms}"
        )
    };
    AssertionFinding {
        step_id: step_id.to_string(),
        kind: "stuck_ball".to_string(),
        passed,
        detail: truncate_chars(&detail, 512),
        expected: Some(json!({"stuck": false, "threshold_ms": threshold_ms})),
        observed: Some(json!({
            "detected": detected,
            "ball_evidence": ball_evidence,
            "samples": sample_count,
            "stationary_ms": stationary_ms,
        })),
    }
}

fn marker_label(observation: &MarkerObservation) -> String {
    match (&observation.name, &observation.value) {
        (Some(name), Some(value)) => format!("'{name}'={}", bound_json(value)),
        (Some(name), None) => format!("'{name}'"),
        (None, Some(value)) => bound_json(value).to_string(),
        (None, None) => "<unnamed marker>".to_string(),
    }
}

fn marker_matches(observation: &MarkerObservation, pattern: &str) -> bool {
    let needle = pattern.to_lowercase();
    let name = observation
        .name
        .as_deref()
        .unwrap_or_default()
        .to_lowercase();
    let value = observation
        .value
        .as_ref()
        .map(|value| value.to_string().to_lowercase())
        .unwrap_or_default();
    name.contains(&needle) || value.contains(&needle)
}

fn bound_json(value: &Value) -> Value {
    let text = value.to_string();
    if text.len() <= 512 {
        value.clone()
    } else {
        Value::String(format!(
            "{}… ({} bytes)",
            truncate_chars(&text, 440),
            text.len()
        ))
    }
}

fn bounded_scalar(value: &Value) -> Option<Value> {
    match value {
        Value::Null | Value::Bool(_) | Value::Number(_) => Some(value.clone()),
        Value::String(text) => Some(Value::String(truncate_chars(text, 256))),
        _ => None,
    }
}

fn truncate_chars(value: &str, max_chars: usize) -> String {
    if value.chars().count() <= max_chars {
        value.to_string()
    } else {
        let mut text: String = value.chars().take(max_chars.saturating_sub(1)).collect();
        text.push('…');
        text
    }
}

fn push_tail(tail: &mut Vec<String>, line: String) {
    let line = truncate_chars(&line, MAX_TAIL_CHARS);
    tail.push(line);
    if tail.len() > MAX_TAIL_LINES {
        tail.remove(0);
    }
}

fn push_note(notes: &mut Vec<String>, note: impl Into<String>) {
    if notes.len() >= MAX_NOTES {
        return;
    }
    let note = truncate_chars(&note.into(), 512);
    if !notes.contains(&note) {
        notes.push(note);
    }
}

fn parse_ms(value: &Value) -> Option<u64> {
    if let Some(value) = value.as_u64() {
        return Some(value);
    }
    let value = value.as_f64()?;
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    Some(value.round() as u64)
}

fn parse_u64_value(value: Option<&Value>) -> Option<u64> {
    let value = value?;
    if let Some(value) = value.as_u64() {
        return Some(value);
    }
    let value = value.as_f64()?;
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    Some(value.round() as u64)
}

fn parse_i64_value(value: Option<&Value>) -> Option<i64> {
    value.and_then(|value| {
        value.as_i64().or_else(|| {
            value
                .as_f64()
                .filter(|v| v.is_finite())
                .map(|v| v.round() as i64)
        })
    })
}

fn parse_finite(value: Option<&Value>) -> Option<f64> {
    value
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
}

fn parse_ball_state(value: &Value, index: usize) -> Option<BallState> {
    let object = value.as_object()?;
    let x = parse_finite(object.get("x"))?;
    let y = parse_finite(object.get("y"))?;
    let z = parse_finite(object.get("z")).unwrap_or(0.0);
    let id = match object.get("id") {
        Some(Value::String(text)) => truncate_chars(text, 64),
        Some(Value::Number(number)) => number.to_string(),
        _ => index.to_string(),
    };
    Some(BallState {
        id,
        x,
        y,
        z,
        vx: parse_finite(object.get("vx")),
        vy: parse_finite(object.get("vy")),
        vz: parse_finite(object.get("vz")),
        radius: parse_finite(object.get("radius")),
    })
}

#[derive(Default)]
struct StreamCollector {
    events_seen: usize,
    unknown_event_count: u64,
    unknown_event_types: BTreeSet<String>,
    saw_done: bool,
    saw_error: bool,
    done: Option<DoneEvent>,
    engine_version: Option<String>,
    engine_build: Option<u64>,
    state_events: u64,
    marker_events: u64,
    action_event_count: u64,
    final_state: Option<FinalState>,
    ball_samples: Vec<BallSample>,
    ball_counts: Vec<BallCountSample>,
    observations: Vec<MarkerObservation>,
    observations_truncated: bool,
    script_errors: Vec<ScriptErrorEvent>,
    script_errors_truncated: bool,
    engine_errors: Vec<EngineErrorEvent>,
    engine_errors_truncated: bool,
    action_events: Vec<ActionEvent>,
    action_events_truncated: bool,
    timeline: Vec<TraceEvent>,
    timeline_truncated: bool,
    samples_truncated: bool,
    raw_truncated: bool,
    stdout_tail: Vec<String>,
    stderr_tail: Vec<String>,
}

impl StreamCollector {
    fn finish_notes(&mut self, notes: &mut Vec<String>) {
        if self.observations_truncated {
            push_note(
                notes,
                format!("marker observations truncated at {MAX_OBSERVATIONS} entries"),
            );
        }
        if self.script_errors_truncated {
            push_note(
                notes,
                format!("script_error events truncated at {MAX_SCRIPT_ERRORS} entries"),
            );
        }
        if self.engine_errors_truncated {
            push_note(
                notes,
                format!("engine error events truncated at {MAX_ENGINE_ERRORS} entries"),
            );
        }
        if self.action_events_truncated {
            push_note(
                notes,
                format!("action events truncated at {MAX_ACTION_EVENTS} entries"),
            );
        }
        if self.samples_truncated {
            push_note(
                notes,
                format!("ball samples truncated at {MAX_BALL_SAMPLES} entries"),
            );
        }
        if self.timeline_truncated {
            push_note(
                notes,
                format!("timeline truncated at {MAX_TIMELINE_EVENTS} events"),
            );
        }
        if !self.unknown_event_types.is_empty() {
            push_note(
                notes,
                format!(
                    "ignored {} unknown VPXSIM event(s) of type(s): {}",
                    self.unknown_event_count,
                    self.unknown_event_types
                        .iter()
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            );
        }
        if !self.stdout_tail.is_empty() {
            push_note(
                notes,
                format!(
                    "engine stdout included {} non-VPXSIM line(s); last: {}",
                    self.stdout_tail.len(),
                    self.stdout_tail.last().cloned().unwrap_or_default()
                ),
            );
        }
        if !self.stderr_tail.is_empty() {
            push_note(
                notes,
                format!(
                    "engine stderr included {} line(s); last: {}",
                    self.stderr_tail.len(),
                    self.stderr_tail.last().cloned().unwrap_or_default()
                ),
            );
        }
    }

    fn push_timeline(&mut self, event: TraceEvent) {
        if self.timeline.len() >= MAX_TIMELINE_EVENTS {
            self.timeline_truncated = true;
            return;
        }
        self.timeline.push(event);
    }

    fn process_protocol_line(&mut self, line: &str) -> std::result::Result<(), String> {
        if self.events_seen >= MAX_EVENTS {
            return Err(format!(
                "engine emitted more than the {MAX_EVENTS}-event protocol limit"
            ));
        }
        let body = line
            .strip_prefix("VPXSIM ")
            .ok_or_else(|| "malformed VPXSIM line".to_string())?;
        if body.trim().is_empty() {
            return Err("empty VPXSIM event payload".to_string());
        }
        let value: Value =
            serde_json::from_str(body).map_err(|error| format!("invalid VPXSIM JSON: {error}"))?;
        let object = value
            .as_object()
            .ok_or_else(|| "VPXSIM event must be a JSON object".to_string())?;
        let protocol = object.get("protocol").and_then(Value::as_str);
        if protocol != Some(PROTOCOL) {
            return Err(format!(
                "unsupported VPXSIM protocol {:?}; expected {PROTOCOL}",
                protocol.unwrap_or("<missing>")
            ));
        }
        let event = object
            .get("event")
            .and_then(Value::as_str)
            .filter(|event| !event.is_empty())
            .ok_or_else(|| "VPXSIM line is missing a non-empty string 'event'".to_string())?;
        let seq = object
            .get("seq")
            .and_then(Value::as_u64)
            .ok_or_else(|| "VPXSIM line is missing an unsigned integer 'seq'".to_string())?;
        let t_ms = object
            .get("tMs")
            .and_then(parse_ms)
            .ok_or_else(|| "VPXSIM line is missing a non-negative finite 'tMs'".to_string())?;
        self.events_seen += 1;
        match event {
            "start" | "ready" => {
                if self.engine_version.is_none() {
                    self.engine_version = object
                        .get("version")
                        .or_else(|| object.get("engineVersion"))
                        .and_then(Value::as_str)
                        .map(|value| truncate_chars(value, 64));
                }
                if self.engine_build.is_none() {
                    self.engine_build = parse_u64_value(
                        object
                            .get("build")
                            .or_else(|| object.get("engineBuild"))
                            .or_else(|| object.get("playerBuild")),
                    );
                }
            }
            "state" => self.process_state(object, seq, t_ms),
            "marker" => self.process_marker(object, seq, t_ms),
            "script_error" => self.process_script_error(object, seq, t_ms),
            "action" => self.process_action(object, seq, t_ms),
            "done" => self.process_done(object, seq, t_ms),
            "error" => self.process_error(object, seq, t_ms),
            other => {
                self.unknown_event_count += 1;
                if self.unknown_event_types.len() < MAX_UNKNOWN_EVENT_TYPES {
                    self.unknown_event_types.insert(truncate_chars(other, 64));
                }
            }
        }
        Ok(())
    }

    fn process_state(&mut self, object: &Map<String, Value>, _seq: u64, t_ms: u64) {
        self.state_events += 1;
        let frame = parse_u64_value(object.get("frame"));
        let full = object.get("full").and_then(Value::as_bool).unwrap_or(false);
        let changed = object.get("changed").and_then(Value::as_object);
        let balls_source = object
            .get("balls")
            .or_else(|| changed.and_then(|changed| changed.get("balls")));
        let mut ball_count = self
            .final_state
            .as_ref()
            .map_or(0, |state| state.ball_count);
        let mut balls_changed = false;
        if let Some(Value::Array(array)) = balls_source {
            balls_changed = true;
            ball_count = array.len();
            if self.ball_counts.len() < MAX_BALL_SAMPLES {
                self.ball_counts.push(BallCountSample {
                    t_ms,
                    count: array.len(),
                });
            } else {
                self.samples_truncated = true;
            }
            for (index, item) in array.iter().enumerate() {
                if index >= MAX_FINAL_ARRAY {
                    break;
                }
                let Some(ball) = parse_ball_state(item, index) else {
                    continue;
                };
                if self.ball_samples.len() < MAX_BALL_SAMPLES {
                    self.ball_samples.push(BallSample {
                        id: ball.id.clone(),
                        t_ms,
                        x: ball.x,
                        y: ball.y,
                        z: ball.z,
                    });
                } else {
                    self.samples_truncated = true;
                }
                self.push_timeline(TraceEvent {
                    t_ms,
                    kind: "ball".into(),
                    name: Some(ball.id.clone()),
                    state: Some(Value::String("position".into())),
                    x: Some(ball.x),
                    y: Some(ball.y),
                    z: Some(ball.z),
                    detail: None,
                });
            }
        }
        let state = self.final_state.get_or_insert_with(|| FinalState {
            t_ms: None,
            frame: None,
            full: false,
            ball_count: 0,
            balls: Vec::new(),
            flippers: Vec::new(),
            lights: Vec::new(),
            script: None,
            truncated: false,
        });
        state.t_ms = Some(t_ms);
        if let Some(frame) = frame {
            state.frame = Some(frame);
        }
        state.full = full || balls_changed;
        if let Some(Value::Array(array)) = balls_source {
            let mut balls = Vec::new();
            for (index, item) in array.iter().enumerate() {
                if index >= MAX_FINAL_ARRAY {
                    state.truncated = true;
                    break;
                }
                if let Some(ball) = parse_ball_state(item, index) {
                    balls.push(ball);
                }
            }
            state.balls = balls;
            state.ball_count = ball_count;
        } else if full {
            state.balls.clear();
            state.ball_count = 0;
        }
        let flippers_source = object
            .get("flippers")
            .or_else(|| changed.and_then(|changed| changed.get("flippers")));
        if let Some(Value::Array(array)) = flippers_source {
            let mut flippers = Vec::new();
            for (index, item) in array.iter().enumerate() {
                if index >= MAX_FINAL_ARRAY {
                    state.truncated = true;
                    break;
                }
                flippers.push(bound_json(item));
            }
            state.flippers = flippers;
        } else if full {
            state.flippers.clear();
        }
        let lights_source = object
            .get("lights")
            .or_else(|| changed.and_then(|changed| changed.get("lights")));
        if let Some(Value::Array(array)) = lights_source {
            let mut lights = Vec::new();
            for (index, item) in array.iter().enumerate() {
                if index >= MAX_FINAL_ARRAY {
                    state.truncated = true;
                    break;
                }
                lights.push(bound_json(item));
            }
            state.lights = lights;
        } else if full {
            state.lights.clear();
        }
        let script_source = object
            .get("script")
            .or_else(|| changed.and_then(|changed| changed.get("script")));
        if let Some(Value::Object(map)) = script_source {
            let mut merged = if full {
                Map::new()
            } else {
                state
                    .script
                    .as_ref()
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default()
            };
            for (key, value) in map {
                if merged.len() >= MAX_SCRIPT_KEYS {
                    state.truncated = true;
                    break;
                }
                merged.insert(truncate_chars(key, 64), bound_json(value));
            }
            state.script = Some(Value::Object(merged));
        } else if full {
            state.script = None;
        }
    }

    fn process_marker(&mut self, object: &Map<String, Value>, seq: u64, t_ms: u64) {
        self.marker_events += 1;
        let name = object
            .get("name")
            .and_then(Value::as_str)
            .map(|name| truncate_chars(name, 128));
        let value = object.get("value").map(bound_json);
        if self.observations.len() < MAX_OBSERVATIONS {
            self.observations.push(MarkerObservation {
                seq,
                t_ms,
                name: name.clone(),
                value: value.clone(),
            });
        } else {
            self.observations_truncated = true;
        }
        let detail = value
            .as_ref()
            .map(|value| truncate_chars(&value.to_string(), 512));
        self.push_timeline(TraceEvent {
            t_ms,
            kind: "note".into(),
            name: Some(name.unwrap_or_else(|| "marker".to_string())),
            state: value.as_ref().and_then(bounded_scalar),
            x: None,
            y: None,
            z: None,
            detail,
        });
    }

    fn process_script_error(&mut self, object: &Map<String, Value>, seq: u64, t_ms: u64) {
        let error_type = object
            .get("type")
            .or_else(|| object.get("errorType"))
            .and_then(Value::as_str)
            .map(|value| truncate_chars(value, 64))
            .unwrap_or_else(|| "Unknown".to_string());
        let line = parse_u64_value(object.get("line"));
        let column = parse_u64_value(object.get("column"));
        let description = object
            .get("description")
            .or_else(|| object.get("message"))
            .and_then(Value::as_str)
            .map(|value| truncate_chars(value, 512))
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "unspecified script error".to_string());
        if self.script_errors.len() < MAX_SCRIPT_ERRORS {
            self.script_errors.push(ScriptErrorEvent {
                seq,
                t_ms,
                error_type,
                line,
                column,
                description: description.clone(),
            });
        } else {
            self.script_errors_truncated = true;
        }
        self.push_timeline(TraceEvent {
            t_ms,
            kind: "note".into(),
            name: Some("script_error".into()),
            state: None,
            x: None,
            y: None,
            z: None,
            detail: Some(truncate_chars(
                &format!(
                    "script_error line={:?} column={:?}: {description}",
                    line, column
                ),
                512,
            )),
        });
    }

    fn process_action(&mut self, object: &Map<String, Value>, seq: u64, t_ms: u64) {
        self.action_event_count += 1;
        let index = parse_u64_value(object.get("index").or_else(|| object.get("actionIndex")));
        let action_type = object
            .get("type")
            .or_else(|| object.get("actionType"))
            .and_then(Value::as_str)
            .map(|value| truncate_chars(value, 64));
        let action = object
            .get("action")
            .or_else(|| object.get("name"))
            .and_then(Value::as_str)
            .map(|value| truncate_chars(value, 128));
        let state = object.get("state").and_then(Value::as_bool);
        if self.action_events.len() < MAX_ACTION_EVENTS {
            self.action_events.push(ActionEvent {
                seq,
                t_ms,
                index,
                action_type: action_type.clone(),
                action: action.clone(),
                state,
            });
        } else {
            self.action_events_truncated = true;
        }
        let label = action
            .clone()
            .or_else(|| action_type.clone())
            .unwrap_or_else(|| "action".to_string());
        self.push_timeline(TraceEvent {
            t_ms,
            kind: "input".into(),
            name: Some(label),
            state: state.map(Value::Bool),
            x: None,
            y: None,
            z: None,
            detail: Some(format!(
                "action event index={:?} type={:?} state={:?}",
                index, action_type, state
            )),
        });
    }

    fn process_done(&mut self, object: &Map<String, Value>, seq: u64, t_ms: u64) {
        self.saw_done = true;
        let done = DoneEvent {
            seq,
            t_ms,
            reason: object
                .get("reason")
                .and_then(Value::as_str)
                .map(|value| truncate_chars(value, 128)),
            exit_code: parse_i64_value(object.get("exitCode")),
            ball_count: parse_u64_value(object.get("ballCount")),
            script_errors: parse_u64_value(object.get("scriptErrors")),
        };
        self.done = Some(done);
    }

    fn process_error(&mut self, object: &Map<String, Value>, seq: u64, t_ms: u64) {
        self.saw_error = true;
        let message = object
            .get("message")
            .or_else(|| object.get("description"))
            .and_then(Value::as_str)
            .map(|value| truncate_chars(value, 1024))
            .unwrap_or_else(|| "engine reported an error event".to_string());
        let exit_code = parse_i64_value(object.get("exitCode"));
        if self.engine_errors.len() < MAX_ENGINE_ERRORS {
            self.engine_errors.push(EngineErrorEvent {
                seq,
                t_ms,
                message: message.clone(),
                exit_code,
            });
        } else {
            self.engine_errors_truncated = true;
        }
        self.push_timeline(TraceEvent {
            t_ms,
            kind: "note".into(),
            name: Some("error".into()),
            state: None,
            x: None,
            y: None,
            z: None,
            detail: Some(truncate_chars(&message, 512)),
        });
    }
}

enum StreamMsg {
    Line {
        is_stderr: bool,
        bytes: Vec<u8>,
        oversized: bool,
    },
    Eof {
        is_stderr: bool,
    },
}

struct BoundedLine {
    bytes: Vec<u8>,
    oversized: bool,
}

fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    max_bytes: usize,
) -> std::io::Result<Option<BoundedLine>> {
    let mut buffer = Vec::new();
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            if buffer.is_empty() {
                return Ok(None);
            }
            return Ok(Some(BoundedLine {
                bytes: buffer,
                oversized: false,
            }));
        }
        let newline = available.iter().position(|byte| *byte == b'\n');
        let take = newline.map_or(available.len(), |position| position + 1);
        if buffer.len() + take > max_bytes {
            reader.consume(take);
            loop {
                let available = reader.fill_buf()?;
                if available.is_empty() {
                    break;
                }
                let newline = available.iter().position(|byte| *byte == b'\n');
                let take = newline.map_or(available.len(), |position| position + 1);
                reader.consume(take);
                if newline.is_some() {
                    break;
                }
            }
            return Ok(Some(BoundedLine {
                bytes: Vec::new(),
                oversized: true,
            }));
        }
        buffer.extend_from_slice(&available[..take]);
        reader.consume(take);
        if newline.is_some() {
            return Ok(Some(BoundedLine {
                bytes: buffer,
                oversized: false,
            }));
        }
    }
}

fn spawn_stream_reader<R: Read + Send + 'static>(
    stream: Option<R>,
    is_stderr: bool,
    tx: mpsc::Sender<StreamMsg>,
) -> JoinHandle<()> {
    std::thread::spawn(move || {
        if let Some(stream) = stream {
            let mut reader = BufReader::new(stream);
            loop {
                match read_bounded_line(&mut reader, MAX_LINE_BYTES) {
                    Ok(Some(line)) => {
                        let message = StreamMsg::Line {
                            is_stderr,
                            bytes: line.bytes,
                            oversized: line.oversized,
                        };
                        if tx.send(message).is_err() {
                            break;
                        }
                    }
                    Ok(None) => break,
                    Err(_) => break,
                }
            }
        }
        let _ = tx.send(StreamMsg::Eof { is_stderr });
    })
}

fn runtime_scenario(request: &Request, report: &HeadlessSimReport) -> Result<Value> {
    let candidate = report.hashes.source_table_sha256.clone();
    let effective = report
        .hashes
        .effective_script_sha256
        .clone()
        .unwrap_or_else(|| candidate.clone());
    let mut steps = Vec::new();
    let mut cursor = 0u64;
    for step in &request.steps {
        if let Some(at_ms) = step.at_ms {
            if at_ms < cursor {
                return Err(invalid_error(format!(
                    "step '{}' at_ms {at_ms} precedes the current schedule time {cursor}",
                    step.id
                )));
            }
            cursor = at_ms;
        }
        let (kind, name, value, deadline) = match step.kind.as_str() {
            "key_down" | "key_up" => {
                let action = invalid_input(resolve_step_action(
                    request,
                    step.name.as_deref().unwrap_or_default(),
                ))?;
                let state = step.kind == "key_down";
                (
                    "input",
                    action.to_string(),
                    Some(if state { 1 } else { 0 }),
                    cursor,
                )
            }
            "ball_inject" => ("input", "ball_inject".to_string(), None, cursor),
            "wait" => {
                let ms = step.ms.unwrap_or(0);
                let deadline = cursor.saturating_add(ms);
                cursor = deadline;
                ("observation", step.id.clone(), Some(1), deadline)
            }
            "wait_log" => {
                let deadline = step
                    .timeout_ms
                    .map(|timeout| cursor.saturating_add(timeout))
                    .unwrap_or(cursor);
                ("observation", step.id.clone(), Some(1), deadline)
            }
            "expect_ball" => {
                let deadline = step
                    .timeout_ms
                    .map(|timeout| cursor.saturating_add(timeout))
                    .unwrap_or(cursor);
                ("observation", step.id.clone(), Some(1), deadline)
            }
            "stuck_ball" => {
                let deadline = cursor.saturating_add(step.ms.unwrap_or(0));
                ("observation", step.id.clone(), Some(1), deadline)
            }
            other => bail!("unsupported step kind '{other}'"),
        };
        steps.push(json!({
            "id": step.id,
            "kind": kind,
            "name": name,
            "value": value,
            "deadline_ms": deadline,
        }));
    }
    Ok(json!({
        "id": report.id,
        "candidate_sha256": candidate,
        "effective_script_sha256": effective,
        "player_build": report.engine.build.and_then(|build| u32::try_from(build).ok()).unwrap_or(0),
        "platform": report.platform,
        "steps": steps,
    }))
}

pub fn runtime_request_document(request: &Request, report: &HeadlessSimReport) -> Result<Value> {
    let scenario = runtime_scenario(request, report)?;
    Ok(json!({
        "schema_version": 1,
        "scenario": scenario,
        "receipt": report.receipt,
    }))
}

/// Builds the `--runtime-receipt` request document for one headless report.
pub fn runtime_receipt_request(
    request: &Request,
    report: &HeadlessSimReport,
) -> Result<crate::runtime_receipt::Request> {
    let document = runtime_request_document(request, report)?;
    serde_json::from_value(document)
        .context("Cannot build runtime receipt validation request from headless report")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_request() -> Request {
        serde_json::from_value(json!({
            "schema_version": 1,
            "table": "tables/Stub.vpx",
            "simulation": { "duration_ms": 1000 },
            "steps": []
        }))
        .unwrap()
    }

    #[test]
    fn validation_rejects_capture_and_controller_steps() {
        let mut request = base_request();
        request.steps.push(Step {
            id: "shot".into(),
            kind: "capture".into(),
            name: None,
            ms: None,
            timeout_ms: None,
            number: None,
            state: None,
            pattern: None,
            x: None,
            y: None,
            z: None,
            vx: None,
            vy: None,
            vz: None,
            radius: None,
            mass: None,
            min_hits: None,
            region: None,
            drained: None,
            not_stuck: None,
            window: None,
            out: None,
            frames: None,
            every_ms: None,
            format: None,
            max_width: None,
            delivery: None,
            hold_ms: None,
            capture: None,
            at_ms: None,
        });
        let error = validate(&request).unwrap_err().to_string();
        assert!(error.contains("capture step"), "{error}");
        request.steps[0].kind = "stuck_ball".into();
        request.steps[0].ms = Some(100);
        validate(&request).unwrap();
    }

    #[test]
    fn protocol_parser_ignores_unknown_events_and_rejects_wrong_protocol() {
        let mut collector = StreamCollector::default();
        collector
            .process_protocol_line(
                r#"VPXSIM {"protocol":"vpxsim/1","seq":0,"tMs":0,"event":"start"}"#,
            )
            .unwrap();
        collector
            .process_protocol_line(
                r#"VPXSIM {"protocol":"vpxsim/1","seq":1,"tMs":0,"event":"future_event","x":1}"#,
            )
            .unwrap();
        assert_eq!(collector.unknown_event_count, 1);
        let error = collector
            .process_protocol_line(
                r#"VPXSIM {"protocol":"vpxsim/2","seq":2,"tMs":0,"event":"done"}"#,
            )
            .unwrap_err();
        assert!(error.contains("unsupported VPXSIM protocol"), "{error}");
    }
}
