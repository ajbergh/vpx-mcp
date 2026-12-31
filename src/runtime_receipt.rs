//! Phase 05: scenario data and a read-only runtime receipt importer.
//!
//! A separate worker captures the player session; this command only reads the
//! receipt it produced and compares it with the scenario. Nothing here launches
//! Visual Pinball, and a replay is never certified from injected diagnostics.
use crate::player_log::{
    MAX_LINE_BYTES, MAX_RUNTIME_ERRORS, MAX_STATE_OBSERVATIONS, MAX_STUCK_BALL_MS,
    MIN_STUCK_BALL_MS, ObservationSummary, RuntimeErrorSummary, StateObservation,
    observation_summary_valid, state_fields_valid,
};
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{Read, Write};

const MAX_CLI_INPUT_BYTES: usize = 1024 * 1024;
const MAX_STEPS: usize = 512;
const MAX_EVENTS: usize = 20_000;
const MAX_CAPTURES: usize = 256;
const MAX_NVRAM_FIXTURE_BYTES: u64 = 64 * 1024 * 1024;
/// Bounds on the declarative timeline/trace and assertion findings.
pub const MAX_TIMELINE_EVENTS: usize = 512;
pub const MAX_FINDINGS: usize = 256;
/// Window regions a capture may name; the same names `--window-capture` takes.
pub const CAPTURE_WINDOWS: [&str; 5] = ["playfield", "scoreview", "lcd", "dmd", "desktop"];

/// One bounded timeline/trace event derived from explicit `VPX_MCP_STATE`
/// markers, declarative steps or assertions. Data only.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TraceEvent {
    pub t_ms: u64,
    /// `ball`, `switch`, `coil`, `lamp`, `input`, `step` or `note`.
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Pass/fail outcome of one declarative assertion step.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AssertionFinding {
    pub step_id: String,
    /// `expect_switch`, `expect_coil`, `expect_ball` or `stuck_ball`.
    pub kind: String,
    pub passed: bool,
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub schema_version: u32,
    pub scenario: Scenario,
    pub receipt: Receipt,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    pub id: String,
    pub candidate_sha256: String,
    pub effective_script_sha256: String,
    pub player_build: u32,
    pub platform: String,
    pub steps: Vec<Step>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    /// Unique step ID used in the report.
    pub id: String,
    /// `input` or `observation`.
    pub kind: String,
    /// Input name (`flipper_left_down`, ...) or observation name
    /// (`score_at_least`, `ball_in_play`, ...).
    pub name: String,
    /// Expected numeric value for an observation.
    #[serde(default)]
    pub value: Option<i64>,
    /// Deadline from the start of the session, in milliseconds.
    pub deadline_ms: u64,
}

/// How the session stopped the player. Data: the requested mode and the path
/// the worker actually took (`already_exited`, `closed`, `closed_then_killed`,
/// `killed`, `left_running` or `still_running`).
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct StopEvidence {
    /// `kill`, `close` or `leave`.
    pub requested: String,
    /// The stop path the session took.
    pub path: String,
    /// True when `WM_CLOSE` was posted to the resolved player window.
    pub close_sent: bool,
    /// True when the session terminated the player process.
    pub killed: bool,
    /// True when the player had already exited before the stop ran.
    pub exited_by_itself: bool,
    /// How long the close path waited for the player before fallback.
    pub close_wait_ms: u64,
}

/// Size and SHA-256 of one NVRAM file at one point in time. The digest is of
/// the raw bytes: no NVRAM format is parsed or claimed, so both PinMAME NVRAM
/// files and VPMU `.nv` files can be recorded read-only.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct NvramSnapshot {
    pub exists: bool,
    pub size: Option<u64>,
    pub sha256: Option<String>,
}

/// NVRAM evidence before and after a session, as data only.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct NvramEvidence {
    /// Resolved NVRAM file path, or null when none could be resolved.
    pub path: Option<String>,
    /// How the path was resolved (`request`, `VPX_NVRAM_DIR`, `player_pinmame`,
    /// `player_nvram`, `VPinballX.ini`, `appdata_pinmame` or `unresolved`).
    pub source: String,
    pub before: NvramSnapshot,
    pub after: NvramSnapshot,
    /// True when existence, size or SHA-256 changed between the two reads.
    pub changed: bool,
    /// `unresolved`, `missing`, `created`, `removed`, `unchanged`, `changed`
    /// or `unreadable`.
    pub state: String,
}

/// Deterministic NVRAM fixture restored or seeded before launch, as data.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct NvramFixtureEvidence {
    /// Named snapshot label, when the request supplied one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `restore` (replace target) or `seed` (create target only when absent).
    pub mode: String,
    /// `applied`, `skipped` (seed on an existing target) or `unavailable`.
    pub state: String,
    /// Resolved snapshot path, when one was resolved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<String>,
    /// SHA-256 of the snapshot bytes, when the snapshot was read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_sha256: Option<String>,
    /// Size of the snapshot in bytes, when the snapshot was read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_bytes: Option<u64>,
    /// Target NVRAM path the fixture would write, when resolved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// Credit state: `observed` when `observation_summary.credits` carries an
    /// explicit marker value, `unknown` for raw bytes that are not parsed, or
    /// `unavailable` when no NVRAM target/fixture could be resolved.
    pub credit_state: String,
    /// Start-button state: `observed` when `observation_summary.start` carries
    /// an explicit marker value, `unknown` or `unavailable`, never inferred
    /// from raw NVRAM bytes.
    pub start_state: String,
}

/// Background gameplay launch evidence. Data only: the worker sets isolated
/// preferences/ini and a hidden/offscreen environment, never foreground key
/// injection.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BackgroundEvidence {
    /// `hidden` or `offscreen`.
    pub mode: String,
    /// True when an isolated preferences directory/ini was created.
    pub isolated_preferences: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preference_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ini: Option<String>,
    /// True when the launch requested hidden-window behavior.
    pub window_hidden: bool,
    /// True when SDL offscreen environment variables were set.
    pub sdl_offscreen: bool,
    /// True when the request required an explicit self-driver.
    pub self_driver_required: bool,
    /// Always false for background launches; key steps are rejected.
    pub foreground_key_injection: bool,
    /// `unverified` when the host has not validated hidden/offscreen play.
    pub compatibility: String,
    /// Environment overrides applied to the player process.
    pub env: BTreeMap<String, String>,
}

/// Working table copy and sidecar script evidence when a request attached a
/// self-driver. The worker writes the copy and `<copy>.vbs` only under its
/// output root; the source table is never modified.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SelfDriverEvidence {
    /// `inline` (`request.self_driver`) or `file` (`request.self_driver_file`).
    pub mode: String,
    /// Working table copy the player was launched on.
    pub working_copy: String,
    /// `<copy>.vbs` sidecar holding the embedded script plus the driver snippet.
    pub sidecar: String,
    /// SHA-256 of the attached driver snippet bytes.
    pub driver_sha256: String,
    /// Size of the attached driver snippet in bytes (bounded by the worker).
    pub driver_bytes: u64,
    /// SHA-256 of the complete sidecar script bytes.
    pub sidecar_sha256: String,
    /// SHA-256 of the working table copy bytes.
    pub table_sha256: String,
    /// True when the working copy and sidecar remain under the output root.
    pub retained: bool,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    /// Origin of the receipt. Only `player` is a real session; a `mock` receipt
    /// from the controller adapter is rejected as evidence.
    #[serde(default = "default_source")]
    pub source: String,
    pub candidate_sha256: String,
    pub effective_script_sha256: String,
    pub player_build: u32,
    pub platform: String,
    /// `completed`, `timeout` or `crash`.
    pub result: String,
    /// True when the worker injected scripted balls or diagnostics.
    #[serde(default)]
    pub injected_diagnostics: bool,
    #[serde(default)]
    pub includes: Vec<String>,
    #[serde(default)]
    pub events: Vec<Event>,
    /// Captures the session took (`--player-session` `capture` steps). A
    /// capture is data: it names a file, the window region it covers, the step
    /// that took it, its SHA-256 and the metadata or null.
    #[serde(default)]
    pub captures: Vec<Capture>,
    /// Which stop path the session took, when recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop: Option<StopEvidence>,
    /// NVRAM size/SHA-256 before and after the session, when recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nvram: Option<NvramEvidence>,
    /// Bounded script/runtime error summaries parsed from the session log
    /// window (script/compile errors with line/column and missing timer/object
    /// messages such as `This table has no timer named ...`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runtime_errors: Vec<RuntimeErrorSummary>,
    /// Explicit `VPX_MCP_STATE` marker lines observed in the session log
    /// window. Data only: no state is inferred beyond the marker fields.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub state_observations: Vec<StateObservation>,
    /// Working copy, sidecar and hashes when the session attached a self-driver.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub self_driver: Option<SelfDriverEvidence>,
    /// Deterministic NVRAM fixture evidence, when the request named one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nvram_fixture: Option<NvramFixtureEvidence>,
    /// Bounded switch/coil/lamp/ball/trough/stuck-ball summary derived from
    /// explicit `VPX_MCP_STATE` markers, when any markers were present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observation_summary: Option<ObservationSummary>,
    /// Background gameplay launch evidence, when the request ran in background.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<BackgroundEvidence>,
    /// Bounded timeline/trace (ball positions, switch/coil/lamp transitions)
    /// built from explicit markers and declarative steps.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub timeline: Vec<TraceEvent>,
    /// Pass/fail outcomes of declarative assertions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<AssertionFinding>,
    /// True when the timeline was capped at `MAX_TIMELINE_EVENTS`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub timeline_truncated: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Capture {
    /// Captured image file, relative to the receipt.
    pub file: String,
    /// Window region: `playfield`, `scoreview`, `lcd`, `dmd` or `desktop`.
    pub window: String,
    /// Session step id that produced the capture.
    pub step: String,
    /// SHA-256 of the captured image file.
    pub sha256: String,
    /// How the region was chosen: `explicit`, `sidecar`, `window`, `desktop`
    /// or `desktop-fallback`.
    #[serde(default)]
    pub basis: Option<String>,
    /// Captured source rectangle `[left, top, right, bottom]`.
    #[serde(default)]
    pub rect: Option<[i64; 4]>,
    /// Actual output image width in pixels.
    #[serde(default)]
    pub width: Option<u32>,
    /// Actual output image height in pixels.
    #[serde(default)]
    pub height: Option<u32>,
    /// Size of the written image file in bytes.
    #[serde(default)]
    pub bytes: Option<u64>,
    /// Image format written: `png` or `jpeg`.
    #[serde(default)]
    pub format: Option<String>,
    /// Capture metadata (camera, render, lighting) or null.
    #[serde(default)]
    pub metadata: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub t_ms: u64,
    /// `input`, `observation` or `note`.
    pub kind: String,
    pub name: String,
    #[serde(default)]
    pub value: Option<i64>,
    /// True for a planned input event (for example a `switch` step) that is
    /// not an observation of actual table state. Absent/false for ordinary
    /// recorded events.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planned: Option<bool>,
}

/// Lowest Visual Pinball 10.9 build this project supports. Build 7328 is the
/// floor; every newer 10.9 build is supported too, so a scenario names the
/// minimum it requires and a receipt may report a newer build.
pub const MINIMUM_PLAYER_BUILD: u32 = 7328;

#[derive(Debug, Serialize)]
pub struct Report {
    pub schema_version: u32,
    /// `replay_verified`, `diagnostic_replay` or `rejected`.
    pub verdict: &'static str,
    pub scenario_id: String,
    pub issues: Vec<&'static str>,
    pub steps: Vec<StepResult>,
    /// Input steps the worker never recorded sending.
    pub missing_inputs: Vec<String>,
    /// Observation steps the receipt never reported.
    pub missing_observations: Vec<String>,
    pub runtime_tested: bool,
    pub injected_diagnostics: bool,
    /// Captures the receipt references, each with its file, window, step and
    /// SHA-256. A capture is data, never a certification.
    pub captures: Vec<CaptureSummary>,
    /// Stop path recorded in the receipt, or omitted for a receipt without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop: Option<StopEvidence>,
    /// NVRAM evidence recorded in the receipt, or omitted for a receipt without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nvram: Option<NvramEvidence>,
    /// Runtime error summaries carried from the receipt, when present.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runtime_errors: Vec<RuntimeErrorSummary>,
    /// State observation markers carried from the receipt, when present.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub state_observations: Vec<StateObservation>,
    /// Self-driver working copy/sidecar evidence carried from the receipt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub self_driver: Option<SelfDriverEvidence>,
    /// NVRAM fixture evidence carried from the receipt, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nvram_fixture: Option<NvramFixtureEvidence>,
    /// Bounded observation summary carried from the receipt, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observation_summary: Option<ObservationSummary>,
    /// Background launch evidence carried from the receipt, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<BackgroundEvidence>,
    /// Bounded timeline/trace carried from the receipt, when present.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub timeline: Vec<TraceEvent>,
    /// Declarative assertion findings carried from the receipt, when present.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<AssertionFinding>,
    /// True when the timeline was capped at `MAX_TIMELINE_EVENTS`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub timeline_truncated: bool,
    pub minimum_player_build: u32,
    pub scenario_player_build: u32,
    pub receipt_player_build: u32,
    pub note: &'static str,
}

#[derive(Debug, Serialize)]
pub struct StepResult {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub matched: Option<u64>,
    pub deadline_ms: u64,
    pub within_deadline: bool,
}

#[derive(Debug, Serialize)]
pub struct CaptureSummary {
    pub file: String,
    pub window: String,
    pub step: String,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub basis: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rect: Option<[i64; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// Capture metadata or null; carried verbatim from the receipt.
    pub metadata: Option<serde_json::Value>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn is_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn is_bounded_scalar(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::Number(_) => true,
        serde_json::Value::String(text) => text.chars().count() <= 256,
        _ => false,
    }
}

fn validate(request: &Request) -> Result<()> {
    if request.schema_version != 1 {
        bail!("schema_version must be 1");
    }
    for (label, digest) in [
        ("scenario candidate", &request.scenario.candidate_sha256),
        (
            "scenario effective script",
            &request.scenario.effective_script_sha256,
        ),
        ("receipt candidate", &request.receipt.candidate_sha256),
        (
            "receipt effective script",
            &request.receipt.effective_script_sha256,
        ),
    ] {
        if !is_sha256(digest) {
            bail!("{label} digest must be a lowercase SHA-256");
        }
    }
    if request.scenario.steps.len() > MAX_STEPS {
        bail!("scenario exceeds the {MAX_STEPS}-step limit");
    }
    if request.scenario.player_build < MINIMUM_PLAYER_BUILD {
        bail!(
            "scenario player_build {} is below the minimum supported 10.9 build {MINIMUM_PLAYER_BUILD}",
            request.scenario.player_build
        );
    }
    if request.receipt.player_build == 0 {
        bail!("receipt player_build is required");
    }
    if request.receipt.events.len() > MAX_EVENTS {
        bail!("receipt exceeds the {MAX_EVENTS}-event limit");
    }
    if !matches!(
        request.receipt.result.as_str(),
        "completed" | "timeout" | "crash"
    ) {
        bail!("unsupported receipt result '{}'", request.receipt.result);
    }
    let mut seen = std::collections::BTreeSet::new();
    for step in &request.scenario.steps {
        if !seen.insert(step.id.as_str()) {
            bail!("duplicate scenario step id '{}'", step.id);
        }
        if !matches!(step.kind.as_str(), "input" | "observation") {
            bail!("unsupported step kind '{}'", step.kind);
        }
        if step.kind == "observation" && step.value.is_none() {
            bail!("observation step '{}' needs an expected value", step.id);
        }
    }
    for event in &request.receipt.events {
        if !matches!(event.kind.as_str(), "input" | "observation" | "note") {
            bail!("unsupported event kind '{}'", event.kind);
        }
        if event.planned == Some(true) && event.kind != "input" {
            bail!("planned events must be input events");
        }
    }
    if request
        .receipt
        .events
        .iter()
        .any(|event| event.planned == Some(true))
        && !request.receipt.injected_diagnostics
    {
        bail!(
            "receipt with planned input events requires injected_diagnostics=true; planned events are not verified observed inputs"
        );
    }
    if let Some(stop) = &request.receipt.stop {
        if !matches!(stop.requested.as_str(), "kill" | "close" | "leave") {
            bail!("unsupported stop.requested '{}'", stop.requested);
        }
        if !matches!(
            stop.path.as_str(),
            "already_exited"
                | "closed"
                | "closed_then_killed"
                | "killed"
                | "left_running"
                | "still_running"
        ) {
            bail!("unsupported stop.path '{}'", stop.path);
        }
        if stop.close_wait_ms == 0 || stop.close_wait_ms > 60_000 {
            bail!("stop.close_wait_ms must be between 1 and 60000");
        }
        if stop.close_sent && stop.requested != "close" {
            bail!("stop.close_sent requires requested 'close'");
        }
        let consistent = match stop.path.as_str() {
            "already_exited" => stop.exited_by_itself && !stop.killed && !stop.close_sent,
            "closed" => {
                stop.requested == "close"
                    && stop.close_sent
                    && !stop.killed
                    && !stop.exited_by_itself
            }
            "closed_then_killed" => stop.requested == "close" && stop.close_sent && stop.killed,
            "killed" => stop.killed && !stop.close_sent,
            "left_running" => {
                stop.requested == "leave"
                    && !stop.killed
                    && !stop.close_sent
                    && !stop.exited_by_itself
            }
            "still_running" => !stop.killed && !stop.exited_by_itself,
            _ => false,
        };
        if !consistent {
            bail!(
                "stop evidence contradicts itself (path '{}', requested '{}')",
                stop.path,
                stop.requested
            );
        }
    }
    if let Some(nvram) = &request.receipt.nvram {
        if let Some(path) = &nvram.path
            && (path.trim().is_empty() || path.chars().count() > 1024 || path.contains('\0'))
        {
            bail!("nvram.path must be 1-1024 characters");
        }
        if nvram.source.trim().is_empty() || nvram.source.chars().count() > 128 {
            bail!("nvram.source must be 1-128 characters");
        }
        if !matches!(
            nvram.state.as_str(),
            "unresolved"
                | "missing"
                | "created"
                | "removed"
                | "unchanged"
                | "changed"
                | "unreadable"
        ) {
            bail!("unsupported nvram.state '{}'", nvram.state);
        }
        for (label, snapshot) in [("before", &nvram.before), ("after", &nvram.after)] {
            if !snapshot.exists && (snapshot.size.is_some() || snapshot.sha256.is_some()) {
                bail!("nvram.{label} must not carry a size or digest when the file is absent");
            }
            if let Some(digest) = &snapshot.sha256
                && !is_sha256(digest)
            {
                bail!("nvram.{label} digest must be a lowercase SHA-256");
            }
            if snapshot.exists && snapshot.size.is_none() {
                bail!("nvram.{label} needs a size when the file exists");
            }
        }
        let has_path = nvram.path.is_some();
        if has_path == (nvram.state == "unresolved") {
            bail!("nvram.state '{}' contradicts its path", nvram.state);
        }
        if nvram.changed != (nvram.before != nvram.after) {
            bail!("nvram.changed does not match the before/after snapshots");
        }
        let consistent = match nvram.state.as_str() {
            "unresolved" => true,
            "missing" => !nvram.before.exists && !nvram.after.exists,
            "created" => !nvram.before.exists && nvram.after.exists,
            "removed" => nvram.before.exists && !nvram.after.exists,
            "unchanged" => {
                nvram.before.exists
                    && nvram.after.exists
                    && !nvram.changed
                    && nvram.before.sha256.is_some()
                    && nvram.after.sha256.is_some()
            }
            "changed" => nvram.before.exists && nvram.after.exists && nvram.changed,
            "unreadable" => {
                (nvram.before.exists && nvram.before.sha256.is_none())
                    || (nvram.after.exists && nvram.after.sha256.is_none())
            }
            _ => false,
        };
        if !consistent {
            bail!(
                "nvram state '{}' contradicts the before/after snapshots",
                nvram.state
            );
        }
    }
    if request.receipt.captures.len() > MAX_CAPTURES {
        bail!("receipt exceeds the {MAX_CAPTURES}-capture limit");
    }
    for capture in &request.receipt.captures {
        if capture.file.trim().is_empty() || capture.file.chars().count() > 300 {
            bail!("a capture needs a file name of 1–300 characters");
        }
        let capture_parts: Vec<&str> = capture.file.split(['/', '\\']).collect();
        if capture.file.starts_with(['/', '\\'])
            || capture.file.contains([':', '\0'])
            || capture.file.chars().any(char::is_control)
            || capture_parts
                .iter()
                .any(|part| part.is_empty() || matches!(*part, "." | ".."))
            || capture.file.trim() != capture.file
        {
            bail!(
                "capture file '{}' must be relative and a plain relative path segment",
                capture.file
            );
        }
        if !CAPTURE_WINDOWS.contains(&capture.window.as_str()) {
            bail!(
                "unsupported capture window '{}'; expected one of {}",
                capture.window,
                CAPTURE_WINDOWS.join(", ")
            );
        }
        if capture.step.trim().is_empty() || capture.step.chars().count() > 128 {
            bail!("a capture needs a step id of 1–128 characters");
        }
        if !is_sha256(&capture.sha256) {
            bail!(
                "capture '{}' digest must be a lowercase SHA-256",
                capture.file
            );
        }
        if let Some(basis) = &capture.basis
            && !matches!(
                basis.as_str(),
                "explicit" | "sidecar" | "window" | "desktop" | "desktop-fallback"
            )
        {
            bail!(
                "capture '{}' has an unsupported basis '{basis}'",
                capture.file
            );
        }
        if let Some(format) = &capture.format
            && !matches!(format.as_str(), "png" | "jpeg")
        {
            bail!(
                "capture '{}' has an unsupported format '{format}'",
                capture.file
            );
        }
        if capture
            .rect
            .is_some_and(|rect| rect[2] <= rect[0] || rect[3] <= rect[1])
        {
            bail!("capture '{}' has an empty rect", capture.file);
        }
    }
    if request.receipt.runtime_errors.len() > MAX_RUNTIME_ERRORS {
        bail!("receipt exceeds the {MAX_RUNTIME_ERRORS}-runtime-error limit");
    }
    for error in &request.receipt.runtime_errors {
        if !matches!(error.kind.as_str(), "script-error" | "runtime-error") {
            bail!("unsupported runtime error kind '{}'", error.kind);
        }
        if error.text.trim().is_empty() || error.text.len() > MAX_LINE_BYTES + 8 {
            bail!(
                "a runtime error needs a text of 1-{} bytes",
                MAX_LINE_BYTES + 8
            );
        }
    }
    if request.receipt.state_observations.len() > MAX_STATE_OBSERVATIONS {
        bail!("receipt exceeds the {MAX_STATE_OBSERVATIONS}-state-observation limit");
    }
    for observation in &request.receipt.state_observations {
        if observation.text.trim().is_empty() || observation.text.len() > MAX_LINE_BYTES + 8 {
            bail!(
                "a state observation needs a text of 1-{} bytes",
                MAX_LINE_BYTES + 8
            );
        }
        if !state_fields_valid(&observation.fields) {
            bail!("a state observation has malformed or oversized fields");
        }
    }
    if request.receipt.self_driver.is_some() && !request.receipt.injected_diagnostics {
        bail!(
            "receipt self_driver evidence requires injected_diagnostics=true; a self-driver modifies the effective script and cannot be a verified unmodified replay"
        );
    }
    if let Some(self_driver) = &request.receipt.self_driver {
        if !matches!(self_driver.mode.as_str(), "inline" | "file" | "generated") {
            bail!("unsupported self_driver.mode '{}'", self_driver.mode);
        }
        for (label, value) in [
            ("self_driver.working_copy", &self_driver.working_copy),
            ("self_driver.sidecar", &self_driver.sidecar),
        ] {
            if value.trim().is_empty() || value.chars().count() > 1024 || value.contains('\0') {
                bail!("{label} must be 1-1024 characters");
            }
        }
        if self_driver.driver_bytes == 0 || self_driver.driver_bytes > 64 * 1024 {
            bail!("self_driver.driver_bytes must be between 1 and 65536");
        }
        for (label, digest) in [
            ("self_driver.driver_sha256", &self_driver.driver_sha256),
            ("self_driver.sidecar_sha256", &self_driver.sidecar_sha256),
            ("self_driver.table_sha256", &self_driver.table_sha256),
        ] {
            if !is_sha256(digest) {
                bail!("{label} must be a lowercase SHA-256");
            }
        }
    }
    if let Some(fixture) = &request.receipt.nvram_fixture {
        if !matches!(fixture.mode.as_str(), "restore" | "seed") {
            bail!("unsupported nvram_fixture.mode '{}'", fixture.mode);
        }
        if !matches!(
            fixture.state.as_str(),
            "applied" | "skipped" | "unavailable"
        ) {
            bail!("unsupported nvram_fixture.state '{}'", fixture.state);
        }
        if let Some(name) = &fixture.name
            && (name.trim().is_empty() || name.chars().count() > 128 || name.contains('\0'))
        {
            bail!("nvram_fixture.name must be 1-128 characters");
        }
        for (label, value) in [
            ("nvram_fixture.snapshot", &fixture.snapshot),
            ("nvram_fixture.target", &fixture.target),
        ] {
            if let Some(value) = value
                && (value.trim().is_empty() || value.chars().count() > 1024 || value.contains('\0'))
            {
                bail!("{label} must be 1-1024 characters");
            }
        }
        if let Some(digest) = &fixture.snapshot_sha256
            && !is_sha256(digest)
        {
            bail!("nvram_fixture.snapshot_sha256 must be a lowercase SHA-256");
        }
        if let Some(bytes) = fixture.snapshot_bytes
            && (bytes == 0 || bytes > MAX_NVRAM_FIXTURE_BYTES)
        {
            bail!("nvram_fixture.snapshot_bytes must be between 1 and {MAX_NVRAM_FIXTURE_BYTES}");
        }
        for (label, value) in [
            ("nvram_fixture.credit_state", &fixture.credit_state),
            ("nvram_fixture.start_state", &fixture.start_state),
        ] {
            if !matches!(value.as_str(), "unknown" | "unavailable" | "observed") {
                bail!("unsupported {label} '{value}'");
            }
        }
        if fixture.state == "unavailable"
            && (fixture.credit_state != "unavailable" || fixture.start_state != "unavailable")
        {
            bail!(
                "nvram_fixture.state 'unavailable' requires credit_state and start_state to be 'unavailable'"
            );
        }
        if matches!(fixture.state.as_str(), "applied" | "skipped")
            && (fixture.credit_state == "unavailable" || fixture.start_state == "unavailable")
        {
            bail!(
                "nvram_fixture.state '{}' cannot report credit_state or start_state as 'unavailable'",
                fixture.state
            );
        }
        if fixture.credit_state == "observed"
            && request
                .receipt
                .observation_summary
                .as_ref()
                .and_then(|summary| summary.credits)
                .is_none()
        {
            bail!("nvram_fixture.credit_state 'observed' requires observation_summary.credits");
        }
        if fixture.start_state == "observed"
            && request
                .receipt
                .observation_summary
                .as_ref()
                .and_then(|summary| summary.start.as_ref())
                .is_none()
        {
            bail!("nvram_fixture.start_state 'observed' requires observation_summary.start");
        }
        if matches!(fixture.state.as_str(), "applied" | "skipped")
            && (fixture.snapshot_sha256.is_none()
                || fixture.snapshot_bytes.is_none()
                || fixture.target.is_none())
        {
            bail!(
                "nvram_fixture.state '{}' requires snapshot_sha256, snapshot_bytes and target",
                fixture.state
            );
        }
    }
    if let Some(summary) = &request.receipt.observation_summary {
        if !observation_summary_valid(summary) {
            bail!("observation_summary is malformed, unbounded or oversized");
        }
        if summary.stuck_ball.threshold_ms < MIN_STUCK_BALL_MS
            || summary.stuck_ball.threshold_ms > MAX_STUCK_BALL_MS
        {
            bail!("observation_summary.stuck_ball.threshold_ms is out of range");
        }
    }
    if request.receipt.timeline.len() > MAX_TIMELINE_EVENTS {
        bail!("receipt exceeds the {MAX_TIMELINE_EVENTS}-event timeline limit");
    }
    for event in &request.receipt.timeline {
        if !matches!(
            event.kind.as_str(),
            "ball" | "switch" | "coil" | "lamp" | "input" | "step" | "note"
        ) {
            bail!("unsupported timeline event kind '{}'", event.kind);
        }
        if let Some(name) = &event.name
            && (name.trim().is_empty() || name.chars().count() > 128)
        {
            bail!("a timeline event name must be 1-128 characters");
        }
        if let Some(state) = &event.state
            && !is_bounded_scalar(state)
        {
            bail!("a timeline event state must be a bounded scalar");
        }
        if event.x.is_some_and(|v| !v.is_finite())
            || event.y.is_some_and(|v| !v.is_finite())
            || event.z.is_some_and(|v| !v.is_finite())
        {
            bail!("a timeline event coordinate must be finite");
        }
        if let Some(detail) = &event.detail
            && (detail.trim().is_empty() || detail.chars().count() > 512)
        {
            bail!("a timeline event detail must be 1-512 characters");
        }
    }
    if request.receipt.findings.len() > MAX_FINDINGS {
        bail!("receipt exceeds the {MAX_FINDINGS}-finding limit");
    }
    for finding in &request.receipt.findings {
        if !matches!(
            finding.kind.as_str(),
            "expect_switch" | "expect_coil" | "expect_ball" | "stuck_ball"
        ) {
            bail!("unsupported assertion finding kind '{}'", finding.kind);
        }
        if finding.step_id.trim().is_empty() || finding.step_id.chars().count() > 128 {
            bail!("an assertion finding needs a step_id of 1-128 characters");
        }
        if finding.detail.trim().is_empty() || finding.detail.chars().count() > 512 {
            bail!("an assertion finding needs a detail of 1-512 characters");
        }
        for (label, value) in [
            ("expected", finding.expected.as_ref()),
            ("observed", finding.observed.as_ref()),
        ] {
            if let Some(value) = value {
                let text = serde_json::to_string(value).unwrap_or_default();
                if text.len() > 1024 {
                    bail!("assertion finding {label} exceeds the 1024-byte limit");
                }
            }
        }
    }
    if let Some(background) = &request.receipt.background {
        if !matches!(background.mode.as_str(), "hidden" | "offscreen") {
            bail!("unsupported background.mode '{}'", background.mode);
        }
        if background.mode == "hidden" && !background.window_hidden {
            bail!("background.mode 'hidden' requires window_hidden=true");
        }
        if background.mode == "offscreen" && !background.window_hidden && !background.sdl_offscreen
        {
            bail!("background.mode 'offscreen' requires window_hidden=true or sdl_offscreen=true");
        }
        if background.foreground_key_injection {
            bail!("background.foreground_key_injection must be false");
        }
        if !matches!(background.compatibility.as_str(), "unverified" | "verified") {
            bail!(
                "unsupported background.compatibility '{}'",
                background.compatibility
            );
        }
        for (label, value) in [
            ("background.preference_dir", &background.preference_dir),
            ("background.ini", &background.ini),
        ] {
            if let Some(value) = value
                && (value.trim().is_empty() || value.chars().count() > 1024 || value.contains('\0'))
            {
                bail!("{label} must be 1-1024 characters");
            }
        }
        if background.isolated_preferences
            && (background.preference_dir.is_none() || background.ini.is_none())
        {
            bail!("background.isolated_preferences requires preference_dir and ini");
        }
        if background.env.len() > 16 {
            bail!("background.env exceeds the 16-entry limit");
        }
        for (key, value) in &background.env {
            if key.trim().is_empty()
                || key.chars().count() > 64
                || key.contains('\0')
                || key.contains('=')
                || value.chars().count() > 256
                || value.contains('\0')
            {
                bail!("background.env has a malformed or oversized entry");
            }
        }
        if background.self_driver_required && request.receipt.self_driver.is_none() {
            bail!("background.self_driver_required=true requires receipt.self_driver evidence");
        }
        if background.sdl_offscreen {
            if background.env.get("SDL_VIDEODRIVER").map(String::as_str) != Some("offscreen") {
                bail!(
                    "background.sdl_offscreen=true requires background.env.SDL_VIDEODRIVER=offscreen"
                );
            }
            if background
                .env
                .get("SDL_RENDER_DRIVER")
                .is_none_or(|value| value.trim().is_empty())
            {
                bail!("background.sdl_offscreen=true requires background.env.SDL_RENDER_DRIVER");
            }
        } else if background
            .env
            .get("SDL_VIDEODRIVER")
            .is_some_and(|value| value == "offscreen")
        {
            bail!(
                "background.sdl_offscreen=false contradicts background.env.SDL_VIDEODRIVER=offscreen"
            );
        }
    }
    Ok(())
}

fn default_source() -> String {
    "player".to_owned()
}

fn matches(step: &Step, event: &Event) -> bool {
    if step.name != event.name {
        return false;
    }
    if step.kind == "input" {
        if event.kind != "input" {
            return false;
        }
        return match (step.value, event.value) {
            (Some(expected), Some(observed)) => expected == observed,
            (None, _) => true,
            (Some(_), None) => false,
        };
    }
    match (step.value, event.value) {
        (Some(expected), Some(observed)) if event.kind == "observation" => {
            match step.name.as_str() {
                "score_at_least" => observed >= expected,
                _ => observed == expected,
            }
        }
        _ => false,
    }
}

/// Evaluates one scenario against one receipt. Read-only.
pub fn evaluate(request: &Request) -> Result<Report> {
    validate(request)?;
    let mut issues: Vec<&'static str> = Vec::new();
    let scenario = &request.scenario;
    let receipt = &request.receipt;
    if receipt.source != "player" {
        issues.push("synthetic_source");
    }
    // A receipt from a source other than `player` is never evidence, whatever
    // captures it names; a capture list cannot make a mock receipt real.
    if receipt.source != "player" && !receipt.captures.is_empty() {
        issues.push("synthetic_captures");
    }
    if scenario.candidate_sha256 != receipt.candidate_sha256 {
        issues.push("stale_candidate");
    }
    if scenario.effective_script_sha256 != receipt.effective_script_sha256 {
        issues.push("stale_script");
    }
    if scenario.platform != receipt.platform
        || receipt.player_build < scenario.player_build
        || receipt.player_build < MINIMUM_PLAYER_BUILD
    {
        issues.push("player_profile_mismatch");
    }
    match receipt.result.as_str() {
        "crash" => issues.push("crash_observed"),
        "timeout" => issues.push("timeout"),
        _ => {}
    }
    if receipt.findings.iter().any(|finding| !finding.passed) {
        issues.push("assertion_failed");
    }
    let mut steps = Vec::new();
    let mut missing_inputs = Vec::new();
    let mut missing_observations = Vec::new();
    for step in &scenario.steps {
        let matched = receipt
            .events
            .iter()
            .filter(|event| matches(step, event))
            .map(|event| event.t_ms)
            .min();
        let within_deadline = matched.is_some_and(|t| t <= step.deadline_ms);
        if matched.is_none() {
            if step.kind == "input" {
                missing_inputs.push(step.id.clone());
            } else {
                missing_observations.push(step.id.clone());
            }
        }
        steps.push(StepResult {
            id: step.id.clone(),
            kind: step.kind.clone(),
            name: step.name.clone(),
            matched,
            deadline_ms: step.deadline_ms,
            within_deadline,
        });
    }
    if !missing_inputs.is_empty() {
        issues.push("missing_input");
    }
    if !missing_observations.is_empty() {
        issues.push("missing_observation");
    }
    if steps
        .iter()
        .any(|step| step.matched.is_some() && !step.within_deadline)
    {
        issues.push("observation_after_deadline");
    }
    let event_order_ok = receipt
        .events
        .iter()
        .map(|event| event.t_ms)
        .collect::<Vec<_>>()
        .windows(2)
        .all(|pair| pair[0] <= pair[1]);
    let time_of = |name: &str| {
        steps
            .iter()
            .find(|step| step.name == name)
            .and_then(|step| step.matched)
    };
    let mut observation_order_ok = true;
    for (motion, inputs) in [
        (
            "left_flipper_motion",
            ["flipper_left_down", "flipper_left_up"],
        ),
        (
            "right_flipper_motion",
            ["flipper_right_down", "flipper_right_up"],
        ),
    ] {
        if let Some(motion_time) = time_of(motion) {
            for input in inputs {
                if time_of(input).is_some_and(|input_time| motion_time < input_time) {
                    observation_order_ok = false;
                }
            }
        }
    }
    if let (Some(return_time), Some(ramp_time)) =
        (time_of("return_arrival"), time_of("ramp_traversal"))
    {
        observation_order_ok &= return_time >= ramp_time;
    }
    if !event_order_ok || !observation_order_ok {
        issues.push("out_of_order_trace");
    }
    let verified = issues.is_empty();
    let verdict = if !verified {
        "rejected"
    } else if receipt.injected_diagnostics {
        "diagnostic_replay"
    } else {
        "replay_verified"
    };
    Ok(Report {
        schema_version: 1,
        verdict,
        scenario_id: scenario.id.clone(),
        issues,
        steps,
        missing_inputs,
        missing_observations,
        runtime_tested: verdict == "replay_verified",
        injected_diagnostics: receipt.injected_diagnostics,
        captures: receipt
            .captures
            .iter()
            .map(|capture| CaptureSummary {
                file: capture.file.clone(),
                window: capture.window.clone(),
                step: capture.step.clone(),
                sha256: capture.sha256.clone(),
                basis: capture.basis.clone(),
                rect: capture.rect,
                width: capture.width,
                height: capture.height,
                bytes: capture.bytes,
                format: capture.format.clone(),
                metadata: capture.metadata.clone(),
            })
            .collect(),
        stop: receipt.stop.clone(),
        nvram: receipt.nvram.clone(),
        runtime_errors: receipt.runtime_errors.clone(),
        state_observations: receipt.state_observations.clone(),
        self_driver: receipt.self_driver.clone(),
        nvram_fixture: receipt.nvram_fixture.clone(),
        observation_summary: receipt.observation_summary.clone(),
        background: receipt.background.clone(),
        timeline: receipt.timeline.clone(),
        findings: receipt.findings.clone(),
        timeline_truncated: receipt.timeline_truncated,
        minimum_player_build: MINIMUM_PLAYER_BUILD,
        scenario_player_build: scenario.player_build,
        receipt_player_build: receipt.player_build,
        note: "A replay is verified only from an unmodified session. A diagnostic replay with injected balls or scripted probes is recorded separately and does not certify the candidate. Visual Pinball 10.9 build 7328 is the minimum supported build; a receipt from a newer 10.9 build is accepted and its build is reported verbatim.",
    })
}

enum CliFailure {
    InvalidInput(String),
    InputIo,
    OutputIo,
}

fn run_cli() -> std::result::Result<(), CliFailure> {
    let mut input = Vec::new();
    std::io::stdin()
        .take((MAX_CLI_INPUT_BYTES + 1) as u64)
        .read_to_end(&mut input)
        .map_err(|_| CliFailure::InputIo)?;
    if input.len() > MAX_CLI_INPUT_BYTES {
        return Err(CliFailure::InvalidInput(format!(
            "input exceeds the {MAX_CLI_INPUT_BYTES}-byte limit"
        )));
    }
    let request: Request = serde_json::from_slice(&input)
        .map_err(|error| CliFailure::InvalidInput(format!("invalid request JSON: {error}")))?;
    let report = evaluate(&request).map_err(|error| CliFailure::InvalidInput(error.to_string()))?;
    let output = serde_json::to_vec_pretty(&report).map_err(|_| CliFailure::OutputIo)?;
    let mut stdout = std::io::stdout().lock();
    stdout
        .write_all(&output)
        .and_then(|()| stdout.write_all(b"\n"))
        .and_then(|()| stdout.flush())
        .map_err(|_| CliFailure::OutputIo)
}

/// Entry point for `--runtime-receipt`; the request arrives on stdin.
pub fn cli() -> u8 {
    match run_cli() {
        Ok(()) => 0,
        Err(CliFailure::InvalidInput(message)) => {
            eprintln!("VPX_RECEIPT_INVALID_INPUT: {message}");
            2
        }
        Err(CliFailure::InputIo) => {
            eprintln!("VPX_RECEIPT_INPUT_IO: unable to read stdin");
            3
        }
        Err(CliFailure::OutputIo) => {
            eprintln!("VPX_RECEIPT_OUTPUT_IO: unable to write report to stdout");
            4
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> Request {
        serde_json::from_value(serde_json::json!({
            "schema_version": 1,
            "scenario": {
                "id": "session:Stub",
                "candidate_sha256": "a".repeat(64),
                "effective_script_sha256": "b".repeat(64),
                "player_build": 7328,
                "platform": "windows",
                "steps": []
            },
            "receipt": {
                "source": "player",
                "candidate_sha256": "a".repeat(64),
                "effective_script_sha256": "b".repeat(64),
                "player_build": 7328,
                "platform": "windows",
                "result": "completed",
                "injected_diagnostics": false
            }
        }))
        .unwrap()
    }

    #[test]
    fn stop_and_nvram_evidence_are_accepted_and_reported_as_data() {
        let mut request = request();
        request.receipt.stop = Some(StopEvidence {
            requested: "close".into(),
            path: "closed".into(),
            close_sent: true,
            killed: false,
            exited_by_itself: false,
            close_wait_ms: 5000,
        });
        request.receipt.nvram = Some(NvramEvidence {
            path: Some("D:/PinMAME/nvram/acdr_087h.nv".into()),
            source: "request".into(),
            before: NvramSnapshot {
                exists: true,
                size: Some(4),
                sha256: Some("c".repeat(64)),
            },
            after: NvramSnapshot {
                exists: true,
                size: Some(8),
                sha256: Some("d".repeat(64)),
            },
            changed: true,
            state: "changed".into(),
        });
        let report = evaluate(&request).unwrap();
        assert_eq!(report.verdict, "replay_verified");
        assert_eq!(
            report.stop.as_ref().map(|stop| stop.path.as_str()),
            Some("closed")
        );
        assert_eq!(
            report.nvram.as_ref().map(|nvram| nvram.state.as_str()),
            Some("changed")
        );
    }

    #[test]
    fn malformed_stop_and_nvram_evidence_is_rejected_by_the_importer() {
        let mut bad_stop = request();
        bad_stop.receipt.stop = Some(StopEvidence {
            requested: "close".into(),
            path: "vanished".into(),
            close_sent: false,
            killed: false,
            exited_by_itself: false,
            close_wait_ms: 100,
        });
        assert!(
            validate(&bad_stop)
                .unwrap_err()
                .to_string()
                .contains("unsupported stop.path")
        );

        let mut bad_nvram = request();
        bad_nvram.receipt.nvram = Some(NvramEvidence {
            path: None,
            source: "unresolved".into(),
            before: NvramSnapshot {
                exists: false,
                size: Some(1),
                sha256: None,
            },
            after: NvramSnapshot {
                exists: false,
                size: None,
                sha256: None,
            },
            changed: false,
            state: "missing".into(),
        });
        assert!(
            validate(&bad_nvram)
                .unwrap_err()
                .to_string()
                .contains("must not carry a size")
        );

        let mut contradictory_stop = request();
        contradictory_stop.receipt.stop = Some(StopEvidence {
            requested: "leave".into(),
            path: "killed".into(),
            close_sent: false,
            killed: false,
            exited_by_itself: false,
            close_wait_ms: 1,
        });
        assert!(
            validate(&contradictory_stop)
                .unwrap_err()
                .to_string()
                .contains("contradicts itself")
        );

        let mut contradictory_nvram = request();
        contradictory_nvram.receipt.nvram = Some(NvramEvidence {
            path: Some("D:/PinMAME/nvram/acdr_087h.nv".into()),
            source: "request".into(),
            before: NvramSnapshot {
                exists: true,
                size: Some(4),
                sha256: Some("c".repeat(64)),
            },
            after: NvramSnapshot {
                exists: true,
                size: Some(4),
                sha256: Some("c".repeat(64)),
            },
            changed: false,
            state: "removed".into(),
        });
        assert!(
            validate(&contradictory_nvram)
                .unwrap_err()
                .to_string()
                .contains("contradicts the before/after snapshots")
        );
    }

    #[test]
    fn receipts_without_stop_or_nvram_remain_accepted() {
        let request = request();
        let report = evaluate(&request).unwrap();
        assert_eq!(report.verdict, "replay_verified");
        assert!(report.stop.is_none());
        assert!(report.nvram.is_none());
    }

    #[test]
    fn runtime_observations_self_driver_and_planned_events_are_validated_and_preserved() {
        use std::collections::BTreeMap;
        let mut valid_request = request();
        valid_request.receipt.events.push(Event {
            t_ms: 10,
            kind: "input".into(),
            name: "switch.9".into(),
            value: Some(1),
            planned: Some(true),
        });
        valid_request.receipt.runtime_errors = vec![RuntimeErrorSummary {
            offset: 12,
            kind: "runtime-error".into(),
            line_number: None,
            column: None,
            text: "This table has no timer named PulseTimer".into(),
        }];
        valid_request.receipt.state_observations = vec![StateObservation {
            offset: 40,
            text: "VPX_MCP_STATE ball=in_play trough=3".into(),
            fields: BTreeMap::from([
                ("ball".into(), serde_json::json!("in_play")),
                ("trough".into(), serde_json::json!(3)),
            ]),
        }];
        valid_request.receipt.injected_diagnostics = true;
        valid_request.receipt.self_driver = Some(SelfDriverEvidence {
            mode: "inline".into(),
            working_copy: "self-driver/Stub-1/Stub.driver.vpx".into(),
            sidecar: "self-driver/Stub-1/Stub.driver.vbs".into(),
            driver_sha256: "c".repeat(64),
            driver_bytes: 42,
            sidecar_sha256: "d".repeat(64),
            table_sha256: "e".repeat(64),
            retained: true,
        });
        let report = evaluate(&valid_request).unwrap();
        assert_eq!(report.verdict, "diagnostic_replay", "{report:?}");
        assert_eq!(report.runtime_errors, valid_request.receipt.runtime_errors);
        assert_eq!(
            report.state_observations,
            valid_request.receipt.state_observations
        );
        assert_eq!(report.self_driver, valid_request.receipt.self_driver);

        let mut undisclosed_driver = request();
        undisclosed_driver.receipt.self_driver = Some(SelfDriverEvidence {
            mode: "inline".into(),
            working_copy: "self-driver/Stub-1/Stub.driver.vpx".into(),
            sidecar: "self-driver/Stub-1/Stub.driver.vbs".into(),
            driver_sha256: "c".repeat(64),
            driver_bytes: 42,
            sidecar_sha256: "d".repeat(64),
            table_sha256: "e".repeat(64),
            retained: true,
        });
        assert!(
            validate(&undisclosed_driver)
                .unwrap_err()
                .to_string()
                .contains("requires injected_diagnostics=true")
        );

        let mut bad_fields = request();
        bad_fields.receipt.state_observations = vec![StateObservation {
            offset: 1,
            text: "VPX_MCP_STATE nested=1".into(),
            fields: BTreeMap::from([("nested".into(), serde_json::json!({"a": 1}))]),
        }];
        assert!(
            validate(&bad_fields)
                .unwrap_err()
                .to_string()
                .contains("malformed or oversized fields")
        );

        let mut bad_driver = request();
        bad_driver.receipt.injected_diagnostics = true;
        bad_driver.receipt.self_driver = Some(SelfDriverEvidence {
            mode: "shell".into(),
            working_copy: "copy.vpx".into(),
            sidecar: "copy.vbs".into(),
            driver_sha256: "c".repeat(64),
            driver_bytes: 1,
            sidecar_sha256: "d".repeat(64),
            table_sha256: "e".repeat(64),
            retained: true,
        });
        assert!(
            validate(&bad_driver)
                .unwrap_err()
                .to_string()
                .contains("unsupported self_driver.mode")
        );

        let mut bad_planned = request();
        bad_planned.receipt.events = vec![Event {
            t_ms: 5,
            kind: "observation".into(),
            name: "ball_in_play".into(),
            value: Some(1),
            planned: Some(true),
        }];
        assert!(
            validate(&bad_planned)
                .unwrap_err()
                .to_string()
                .contains("planned events must be input events")
        );

        let mut undocumented_planned = request();
        undocumented_planned.receipt.events = vec![Event {
            t_ms: 5,
            kind: "input".into(),
            name: "switch.9".into(),
            value: Some(1),
            planned: Some(true),
        }];
        assert!(
            validate(&undocumented_planned)
                .unwrap_err()
                .to_string()
                .contains("planned input events requires injected_diagnostics=true")
        );

        let mut wrong_value = request();
        wrong_value.scenario.steps = vec![Step {
            id: "sw9".into(),
            kind: "input".into(),
            name: "switch.9".into(),
            value: Some(1),
            deadline_ms: 1000,
        }];
        wrong_value.receipt.injected_diagnostics = true;
        wrong_value.receipt.events = vec![Event {
            t_ms: 5,
            kind: "input".into(),
            name: "switch.9".into(),
            value: Some(0),
            planned: Some(true),
        }];
        let report = evaluate(&wrong_value).unwrap();
        assert_eq!(report.verdict, "rejected", "{report:?}");
        assert!(report.issues.contains(&"missing_input"), "{report:?}");
    }
}
