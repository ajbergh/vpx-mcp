//! Opt-in player session worker (R1 of the conversion workflow).
//!
//! CLI only and never an MCP tool. The session launches `<player> -Play <table>`,
//! resolves the player window by pid, runs `wait_log` / `wait_window` / `key` /
//! `capture` steps and writes a receipt in the shape `--runtime-receipt`
//! validates. It is opt-in through `VPX_ENABLE_PLAYER_SESSION=1`, keys may only
//! be named actions from the request's own key map (no free-form scancodes) and
//! its output is data: a receipt is not a certification.
use crate::runtime_receipt::{Capture, Event, Receipt};
use crate::visual_compare::CaptureMetadata;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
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
    /// Player log file; `%APPDATA%\VPinballX\10.9\vpinball.log` when absent.
    #[serde(default)]
    pub log: Option<String>,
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

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stop {
    /// Hard cap on the whole session.
    #[serde(default = "default_max_seconds")]
    pub max_seconds: u64,
    /// Terminate the player when the last step has run.
    #[serde(default = "default_true")]
    pub kill_on_exit: bool,
}

fn default_max_seconds() -> u64 {
    120
}

fn default_true() -> bool {
    true
}

impl Default for Stop {
    fn default() -> Self {
        Self {
            max_seconds: default_max_seconds(),
            kill_on_exit: true,
        }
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
    /// Frames a `capture` step takes.
    #[serde(default)]
    pub frames: Option<u32>,
    /// Delay between two capture frames.
    #[serde(default)]
    pub every_ms: Option<u64>,
    /// Output folder of a `capture` step, relative to the output root.
    #[serde(default)]
    pub out: Option<String>,
    /// Deadline of a `wait_log` or `wait_window` step.
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    /// Capture metadata the screenshot comparison expects; null when absent.
    #[serde(default)]
    pub metadata: Option<CaptureMetadata>,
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
    pub table: String,
    pub player: PlayerRun,
    /// `completed`, `timeout` or `crash`.
    pub result: String,
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
    pub steps: Vec<StepResult>,
    /// Last lines of the player log from the session's window.
    pub log_tail: Vec<String>,
    /// The receipt in the shape `--runtime-receipt` validates.
    pub receipt: Receipt,
    pub notes: Vec<String>,
    /// Always false: a session receipt is data, not a certification.
    pub runtime_tested: bool,
}

fn platform() -> &'static str {
    if cfg!(windows) { "windows" } else { "other" }
}

fn is_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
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
    let mut seen = std::collections::BTreeSet::new();
    for step in &request.steps {
        if step.id.trim().is_empty() || step.id.chars().count() > 128 {
            bail!("a step needs an id of 1–128 characters");
        }
        if !seen.insert(step.id.as_str()) {
            bail!("duplicate step id '{}'", step.id);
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
            }
            other => bail!("unsupported step kind '{other}'"),
        }
    }
    Ok(())
}

/// Last lines of the log window.
fn log_tail(path: &Path, from: u64) -> Vec<String> {
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    let start = usize::try_from(from).unwrap_or(0).min(bytes.len());
    let text = String::from_utf8_lossy(&bytes[start..]).into_owned();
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

/// Runs one `capture` step and returns the captures it recorded.
fn capture_step(
    step: &Step,
    request: &Request,
    pid: u32,
    out_root: &Path,
) -> (Outcome, Vec<Capture>) {
    let window = crate::window_capture::Window::parse(step.window.as_deref().unwrap_or("desktop"))
        .unwrap_or(crate::window_capture::Window::Desktop);
    let frames = step.frames.unwrap_or(1);
    let every = Duration::from_millis(step.every_ms.unwrap_or(DEFAULT_EVERY_MS).min(60_000));
    let folder = step.out.clone().unwrap_or_else(|| step.id.clone());
    let mut captures = Vec::new();
    for index in 0..frames {
        let file = format!("{folder}/{}-{index:02}.png", step.id);
        let options = crate::window_capture::Options {
            window,
            table: Some(PathBuf::from(&request.table)),
            pid: Some(pid),
            rect: None,
            out: out_root.join(&file),
            metadata: step.metadata.clone(),
            json: None,
        };
        match crate::window_capture::capture(&options) {
            Ok(report) => captures.push(Capture {
                file: file.clone(),
                window: window.name().to_string(),
                step: step.id.clone(),
                sha256: report.sha256,
                metadata: step
                    .metadata
                    .as_ref()
                    .and_then(|metadata| serde_json::to_value(metadata).ok()),
            }),
            Err(error) => {
                return (
                    Outcome::failed(format!("capture {file} failed: {error:#}")),
                    captures,
                );
            }
        }
        if index + 1 < frames {
            std::thread::sleep(every);
        }
    }
    (
        Outcome::ok(format!(
            "captured {frames} frame(s) of {} into {folder}",
            window.name()
        )),
        captures,
    )
}

/// What one step did.
struct Outcome {
    ok: bool,
    detail: String,
    timed_out: bool,
    /// The player process ended while the step was waiting.
    player_gone: bool,
}

impl Outcome {
    fn ok(detail: String) -> Self {
        Self {
            ok: true,
            detail,
            timed_out: false,
            player_gone: false,
        }
    }

    fn failed(detail: String) -> Self {
        Self {
            ok: false,
            detail,
            timed_out: false,
            player_gone: false,
        }
    }

    fn timeout(detail: String) -> Self {
        Self {
            ok: false,
            detail,
            timed_out: true,
            player_gone: false,
        }
    }

    fn gone(detail: String) -> Self {
        Self {
            ok: false,
            detail,
            timed_out: false,
            player_gone: true,
        }
    }
}

fn elapsed(start: Instant) -> u64 {
    start.elapsed().as_millis() as u64
}

/// Whether the log window holds the pattern (case-insensitive).
fn log_contains(path: &Path, from: u64, pattern: &str) -> bool {
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    let start = usize::try_from(from).unwrap_or(0).min(bytes.len());
    String::from_utf8_lossy(&bytes[start..])
        .to_ascii_lowercase()
        .contains(pattern)
}

fn wait_log(
    path: &Path,
    from: u64,
    pattern: &str,
    timeout: Duration,
    child: &mut Child,
) -> Outcome {
    let needle = pattern.to_ascii_lowercase();
    let step_start = Instant::now();
    loop {
        if log_contains(path, from, &needle) {
            return Outcome::ok(format!("log matched '{pattern}'"));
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

fn send_key(pid: u32, name: &str, scancode: u16, hold_ms: u64) -> Outcome {
    let mut detail = format!("sent {name} (scancode {scancode:#04x}) for {hold_ms} ms");
    match crate::win32::find_window(pid) {
        Some(window) => {
            if crate::win32::focus_window(window.handle) {
                detail.push_str(" to the player window");
            } else {
                detail
                    .push_str(" to the foreground window; the player window could not be focused");
            }
        }
        None => {
            detail.push_str(" to the foreground window; no player window was found for the pid")
        }
    }
    if let Err(error) = crate::win32::send_scancode(scancode, false) {
        return Outcome::failed(format!("{error:#}"));
    }
    std::thread::sleep(Duration::from_millis(hold_ms));
    if let Err(error) = crate::win32::send_scancode(scancode, true) {
        return Outcome::failed(format!("{error:#}"));
    }
    Outcome::ok(detail)
}

/// Worst-case milliseconds one step may take, from its own declared times.
fn step_budget(step: &Step) -> u64 {
    match step.kind.as_str() {
        "wait_log" | "wait_window" => step.timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS),
        "key" => step.hold_ms.unwrap_or(DEFAULT_HOLD_MS),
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
            "wait_log" | "wait_window" => ("observation", step.id.clone(), Some(1)),
            "capture" => (
                "observation",
                step.id.clone(),
                Some(i64::from(step.frames.unwrap_or(1))),
            ),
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

/// Runs one session. `out_root` receives the capture folders.
pub fn run(request: &Request, out_root: &Path) -> Result<SessionReport> {
    validate(request)?;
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
    let start = Instant::now();
    let deadline = start + Duration::from_secs(request.stop.max_seconds);
    let mut notes: Vec<String> = Vec::new();
    let mut command = Command::new(&exe);
    command
        .arg("-Play")
        .arg(&request.table)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(directory) = exe.parent() {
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
            });
            break;
        }
        let timeout =
            Duration::from_millis(step.timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS)).min(remaining);
        let mut recorded: Vec<Capture> = Vec::new();
        let outcome = match step.kind.as_str() {
            "wait_log" => wait_log(
                &log_path,
                log_from,
                step.pattern.as_deref().unwrap_or_default(),
                timeout,
                &mut child,
            ),
            "wait_window" => wait_window(pid, timeout, &mut child),
            "key" => {
                let name = step.name.as_deref().unwrap_or_default();
                let scancode = request.keys.get(name).copied().unwrap_or(0);
                send_key(pid, name, scancode, step.hold_ms.unwrap_or(DEFAULT_HOLD_MS))
            }
            "capture" => {
                let (outcome, found) = capture_step(step, request, pid, out_root);
                recorded = found;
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
                }),
                "wait_log" | "wait_window" => events.push(Event {
                    t_ms,
                    kind: "observation".into(),
                    name: step.id.clone(),
                    value: Some(1),
                }),
                // A capture is observed as the number of frames it took, which
                // is what the planned scenario checks it against.
                "capture" => events.push(Event {
                    t_ms,
                    kind: "observation".into(),
                    name: step.id.clone(),
                    value: Some(recorded.len() as i64),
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
    let mut exit_code: Option<i32> = None;
    let mut exited_by_itself = false;
    if let Ok(Some(status)) = child.try_wait() {
        exit_code = status.code();
        exited_by_itself = true;
    }
    if exit_code.is_none() && request.stop.kill_on_exit {
        let _ = child.kill();
    }
    if exit_code.is_none() {
        let wait_until = Instant::now() + Duration::from_secs(3);
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    exit_code = status.code();
                    break;
                }
                _ if Instant::now() >= wait_until => {
                    notes.push("the player was still running when the session ended".into());
                    break;
                }
                _ => std::thread::sleep(Duration::from_millis(50)),
            }
        }
    }
    let killed = !exited_by_itself && request.stop.kill_on_exit && exit_code.is_some();
    if let Some((id, detail)) = hard_failure {
        bail!("step '{id}' failed: {detail}");
    }
    let result = if timed_out {
        "timeout"
    } else if player_gone || (exited_by_itself && exit_code.is_some_and(|code| code != 0)) {
        "crash"
    } else {
        "completed"
    };
    if killed {
        notes.push("the player was terminated by the session after the last step".into());
    }
    let receipt = Receipt {
        source: "player".to_string(),
        candidate_sha256: request.candidate_sha256.clone(),
        effective_script_sha256: request.effective_script_sha256.clone(),
        player_build: request.player.build,
        platform: platform().to_string(),
        result: result.to_string(),
        injected_diagnostics: false,
        includes,
        events,
        captures,
    };
    Ok(SessionReport {
        schema_version: SCHEMA_VERSION,
        platform: platform(),
        table: request.table.clone(),
        player: PlayerRun {
            exe: exe.display().to_string(),
            build: request.player.build,
            pid: Some(pid),
        },
        result: result.to_string(),
        exit_code,
        duration_ms: elapsed(start),
        steps: step_results,
        log_tail: log_tail(&log_path, log_from),
        receipt,
        notes,
        runtime_tested: false,
    })
}

/// Set to `1` to allow a session to launch the player.
pub const OPT_IN_ENV: &str = "VPX_ENABLE_PLAYER_SESSION";

/// Entry point for `--player-session --request <session.json> [--json <fresh>]`.
pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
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
            if message.contains("does not exist") || message.contains("APPDATA is not set") {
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
        if path.exists() {
            eprintln!(
                "VPX_PLAYER_SESSION_OUTPUT_ERROR: {} already exists",
                path.display()
            );
            return 4;
        }
        if let Err(error) = std::fs::write(path, format!("{text}\n")) {
            eprintln!("VPX_PLAYER_SESSION_OUTPUT_ERROR: {error}");
            return 4;
        }
    }
    // `--runtime-request` writes the `{schema_version, scenario, receipt}`
    // document `--runtime-receipt` reads, so the session hands its receipt
    // over without the caller rebuilding it.
    if let Some(path) = &options.runtime_request {
        if path.exists() {
            eprintln!(
                "VPX_PLAYER_SESSION_OUTPUT_ERROR: {} already exists",
                path.display()
            );
            return 4;
        }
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
                if let Err(error) = std::fs::write(path, format!("{text}\n")) {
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
