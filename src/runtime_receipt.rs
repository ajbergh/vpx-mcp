//! Phase 05: scenario data and a read-only runtime receipt importer.
//!
//! A separate worker captures the player session; this command only reads the
//! receipt it produced and compares it with the scenario. Nothing here launches
//! Visual Pinball, and a replay is never certified from injected diagnostics.
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};

const MAX_CLI_INPUT_BYTES: usize = 1024 * 1024;
const MAX_STEPS: usize = 512;
const MAX_EVENTS: usize = 20_000;
const MAX_CAPTURES: usize = 256;
/// Window regions a capture may name; the same names `--window-capture` takes.
pub const CAPTURE_WINDOWS: [&str; 5] = ["playfield", "scoreview", "lcd", "dmd", "desktop"];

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
}

#[derive(Debug, Deserialize, Serialize)]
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
    /// Capture metadata (rectangle, basis, camera, render, lighting) or null.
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
    /// Capture metadata or null; carried verbatim from the receipt.
    pub metadata: Option<serde_json::Value>,
}

fn is_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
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
    }
    if request.receipt.captures.len() > MAX_CAPTURES {
        bail!("receipt exceeds the {MAX_CAPTURES}-capture limit");
    }
    for capture in &request.receipt.captures {
        if capture.file.trim().is_empty() || capture.file.chars().count() > 300 {
            bail!("a capture needs a file name of 1–300 characters");
        }
        if capture.file.split(['/', '\\']).any(|part| part == "..") || capture.file.contains(':') {
            bail!("capture file '{}' must be relative", capture.file);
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
        return event.kind == "input";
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
                metadata: capture.metadata.clone(),
            })
            .collect(),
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
