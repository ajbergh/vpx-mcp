//! Phase 11 (art slice): typed PhotoCraft recipes for headless photo editing
//! of playfield masters, artwork and reference photographs.
//!
//! A recipe names one master image below a read root, an ordered list of
//! PhotoCraft engine commands and one derived output file below a fresh write
//! root. The coordinator starts `photocraft-cli mcp --headless` (MCP over
//! stdio), checks every command against the engine's own catalogue, runs the
//! batch on the document, exports the derived image, validates that file with
//! the image decoder and reports a receipt that binds the master digest, the
//! derived digest, the engine version and the history.
//!
//! The master is only ever read: the write root is the job's own fresh
//! directory, and the master is hashed again after the run so a recipe that
//! touched it is reported as `input_mutated`.
use crate::change_plan;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};

const MAX_REQUEST_BYTES: u64 = 256 * 1024;
const MAX_STEPS: usize = 32;
const DEFAULT_TIMEOUT_SECONDS: u64 = 300;
const MAX_TIMEOUT_SECONDS: u64 = 1800;
const DEFAULT_MAX_BYTES: u64 = 32 * 1024 * 1024;
const MAX_OUTPUT_BYTES_CEILING: u64 = 256 * 1024 * 1024;
const MAX_INPUT_BYTES: u64 = 512 * 1024 * 1024;
const PROTOCOL_VERSION: &str = "2025-06-18";
pub const RECIPE_FILE: &str = "recipe.json";
pub const LOG_FILE: &str = "photocraft.log";
pub const RECEIPT_FILE: &str = "receipt.json";
/// Output extensions the coordinator can decode and validate itself. PhotoCraft
/// writes many more formats; a recipe that needs one of those cannot be checked
/// here and is refused instead of reported as validated.
const VALIDATED_OUTPUT_EXTENSIONS: [&str; 3] = ["png", "jpg", "jpeg"];

/// A typed PhotoCraft recipe.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    pub schema_version: u32,
    pub recipe_id: String,
    /// Master image below the read root, relative and free of traversal.
    pub input: String,
    pub steps: Vec<Step>,
    pub output: Output,
    /// Size the derived image must have, in pixels.
    #[serde(default)]
    pub expect: Option<Expect>,
    #[serde(default)]
    pub attribution: Option<String>,
    #[serde(default)]
    pub license: Option<String>,
    /// What the master is, e.g. `playfield photo, 2026-12-20, 24 MP`.
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default = "default_max_bytes")]
    pub max_bytes: u64,
    #[serde(default = "default_timeout_seconds")]
    pub timeout_seconds: u64,
}

fn default_max_bytes() -> u64 {
    DEFAULT_MAX_BYTES
}

fn default_timeout_seconds() -> u64 {
    DEFAULT_TIMEOUT_SECONDS
}

/// One PhotoCraft engine command.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    /// Engine command id, e.g. `image.crop` or `image.adjustments.levels`.
    pub id: String,
    #[serde(default)]
    pub params: Option<Value>,
    /// Why this step is in the recipe; kept in the receipt.
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Output {
    /// File below the write root: one path component with a checked extension.
    pub file: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Expect {
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Serialize)]
pub struct Issue {
    pub code: &'static str,
    pub message: String,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub schema_version: u32,
    /// `derived` when the image was produced and every check passed, else
    /// `blocked`.
    pub status: &'static str,
    pub recipe_id: String,
    pub photocraft: ToolReport,
    pub recipe: Option<FileReport>,
    pub input: Option<FileReport>,
    pub document: Option<DocumentReport>,
    pub steps: Vec<StepReport>,
    pub output: Option<OutputReport>,
    pub input_unchanged: bool,
    pub attribution: Option<String>,
    pub license: Option<String>,
    pub source: Option<String>,
    pub issues: Vec<Issue>,
    pub note: &'static str,
}

#[derive(Debug, Serialize)]
pub struct ToolReport {
    /// Path of the Photocraft executable the recipe used, when resolved.
    pub executable: Option<String>,
    /// Version the MCP server reports in its `initialize` result.
    pub version: Option<String>,
    /// Recipes always run `photocraft-cli mcp --headless`.
    pub headless: bool,
}

#[derive(Debug, Serialize)]
pub struct FileReport {
    pub path: String,
    pub sha256: String,
    pub bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

#[derive(Debug, Serialize)]
pub struct DocumentReport {
    pub width: u32,
    pub height: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub depth: Option<u32>,
    pub history: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct StepReport {
    pub id: String,
    pub note: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct OutputReport {
    pub file: String,
    pub sha256: String,
    pub bytes: u64,
    pub format: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

const NOTE: &str = "A typed PhotoCraft recipe: the master below the read root is opened read-only, the engine commands run headless in a fresh write root, and the derived image is decoded and hashed before the receipt is written. The master is hashed again afterwards.";

fn identifier(label: &str, value: &str) -> Result<()> {
    if value.trim().is_empty() || value.len() > 128 {
        bail!("{label} must be between 1 and 128 characters");
    }
    if !value
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
    {
        bail!("{label} may only use letters, digits, '.', '_' and '-'");
    }
    Ok(())
}

/// A rooted, traversal-free forward-slash path.
fn relative_path(label: &str, value: &str) -> Result<()> {
    if value.is_empty() || value.len() > 512 {
        bail!("{label} must be between 1 and 512 characters");
    }
    if value.starts_with('/')
        || value.contains('\\')
        || value.contains(':')
        || value
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        bail!("{label} must be a relative forward-slash path without traversal: {value}");
    }
    Ok(())
}

/// Validates a recipe; every failure here is invalid input (exit code 2).
pub fn validate(recipe: &Recipe) -> Result<()> {
    if recipe.schema_version != 1 {
        bail!(
            "unsupported recipe schema_version {}",
            recipe.schema_version
        );
    }
    identifier("recipe_id", &recipe.recipe_id)?;
    relative_path("input", &recipe.input)?;
    if recipe.steps.is_empty() || recipe.steps.len() > MAX_STEPS {
        bail!(
            "a recipe needs between 1 and {MAX_STEPS} steps, got {}",
            recipe.steps.len()
        );
    }
    for (index, step) in recipe.steps.iter().enumerate() {
        identifier(&format!("steps[{index}].id"), &step.id)?;
        if let Some(params) = &step.params
            && !params.is_object()
        {
            bail!("steps[{index}].params must be a JSON object");
        }
        if let Some(note) = &step.note
            && (note.trim().is_empty() || note.len() > 256)
        {
            bail!("steps[{index}].note must be between 1 and 256 characters when given");
        }
    }
    relative_path("output.file", &recipe.output.file)?;
    if recipe.output.file.contains('/') {
        bail!("output.file must be a single file name below the write root");
    }
    let extension = Path::new(&recipe.output.file)
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if !VALIDATED_OUTPUT_EXTENSIONS.contains(&extension.as_str()) {
        bail!(
            "output.file must end in one of {}: only those formats can be decoded and validated here",
            VALIDATED_OUTPUT_EXTENSIONS.join(", ")
        );
    }
    if let Some(expect) = &recipe.expect {
        if expect.width == 0 || expect.height == 0 {
            bail!("expect.width and expect.height must be at least 1 pixel");
        }
        if expect.width > 65_535 || expect.height > 65_535 {
            bail!("expect.width and expect.height are limited to 65535 pixels");
        }
    }
    if recipe.max_bytes == 0 || recipe.max_bytes > MAX_OUTPUT_BYTES_CEILING {
        bail!("max_bytes must be between 1 and {MAX_OUTPUT_BYTES_CEILING}");
    }
    if recipe.timeout_seconds == 0 || recipe.timeout_seconds > MAX_TIMEOUT_SECONDS {
        bail!("timeout_seconds must be between 1 and {MAX_TIMEOUT_SECONDS}");
    }
    for (label, text) in [
        ("attribution", recipe.attribution.as_deref()),
        ("license", recipe.license.as_deref()),
        ("source", recipe.source.as_deref()),
    ] {
        if text.is_some_and(|value| value.trim().is_empty() || value.len() > 256) {
            bail!("{label} must be between 1 and 256 characters when given");
        }
    }
    Ok(())
}

/// Refuses to reuse a directory that already holds files. The engine log is the
/// one entry a recipe creates before it starts (the write root must exist), so
/// it may already be there.
fn prepare_out_root(out_root: &Path) -> Result<()> {
    if out_root.exists() {
        if !out_root.is_dir() {
            bail!("output root {} is not a directory", out_root.display());
        }
        let mut entries = fs::read_dir(out_root)?;
        let foreign = entries.any(|entry| {
            entry
                .map(|entry| entry.file_name() != std::ffi::OsStr::new(LOG_FILE))
                .unwrap_or(true)
        });
        if foreign {
            bail!(
                "output root {} is not empty; every recipe runs in a fresh directory",
                out_root.display()
            );
        }
    } else {
        fs::create_dir_all(out_root)
            .with_context(|| format!("cannot create {}", out_root.display()))?;
    }
    Ok(())
}

/// The PhotoCraft engine a recipe runs against. Production uses
/// [`StdioEngine`] (`photocraft-cli mcp --headless`); tests substitute their own
/// so public CI needs no PhotoCraft install.
pub trait Engine {
    /// Path of the executable the engine runs, when one was resolved.
    fn executable(&self) -> Option<String>;
    /// Version the engine reports in its MCP `initialize` result.
    fn version(&self) -> Option<String>;
    /// Calls one MCP tool; returns the JSON payload of its text content.
    fn call(&mut self, tool: &str, arguments: &Value) -> std::result::Result<Value, String>;
}

/// Used when no PhotoCraft executable was resolved.
pub struct AbsentEngine;

impl Engine for AbsentEngine {
    fn executable(&self) -> Option<String> {
        None
    }

    fn version(&self) -> Option<String> {
        None
    }

    fn call(&mut self, _tool: &str, _arguments: &Value) -> std::result::Result<Value, String> {
        Err("no PhotoCraft executable".into())
    }
}

/// A real `photocraft-cli mcp --headless` child process speaking MCP on stdio.
pub struct StdioEngine {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<Value>,
    next_id: u64,
    deadline: Instant,
    executable: String,
    version: Option<String>,
}

impl StdioEngine {
    /// Starts the server with the read and write roots and completes the MCP
    /// handshake. The write root is the job's own fresh directory.
    pub fn start(
        executable: &Path,
        read_root: &Path,
        write_root: &Path,
        timeout: Duration,
    ) -> std::result::Result<Self, String> {
        let log = fs::File::create(write_root.join(LOG_FILE))
            .map_err(|error| format!("cannot write the engine log: {error}"))?;
        let errors = log
            .try_clone()
            .map_err(|error| format!("cannot share the engine log: {error}"))?;
        let mut child = Command::new(executable)
            .arg("mcp")
            .arg("--headless")
            .arg("--automation-read-root")
            .arg(read_root)
            .arg("--automation-write-root")
            .arg(write_root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(errors))
            .spawn()
            .map_err(|error| format!("cannot start {}: {error}", executable.display()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "no stdout pipe".to_string())?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "no stdin pipe".to_string())?;
        let (sender, lines) = mpsc::channel();
        thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines().map_while(std::result::Result::ok) {
                let trimmed = line.trim();
                if !trimmed.starts_with('{') {
                    continue;
                }
                if let Ok(value) = serde_json::from_str::<Value>(trimmed)
                    && sender.send(value).is_err()
                {
                    break;
                }
            }
        });
        let mut engine = Self {
            child,
            stdin,
            lines,
            next_id: 0,
            deadline: Instant::now() + timeout,
            executable: executable.display().to_string(),
            version: None,
        };
        let init = engine.request(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": {"name": "vpx-mcp", "version": env!("CARGO_PKG_VERSION")}
            }),
        )?;
        engine.version = init
            .pointer("/serverInfo/version")
            .and_then(Value::as_str)
            .map(str::to_string);
        engine.notify("notifications/initialized", json!({}))?;
        Ok(engine)
    }

    fn send(&mut self, message: &Value) -> std::result::Result<(), String> {
        let mut text = serde_json::to_string(message).map_err(|error| error.to_string())?;
        text.push('\n');
        self.stdin
            .write_all(text.as_bytes())
            .and_then(|()| self.stdin.flush())
            .map_err(|error| format!("cannot write to PhotoCraft: {error}"))
    }

    fn notify(&mut self, method: &str, params: Value) -> std::result::Result<(), String> {
        self.send(&json!({"jsonrpc": "2.0", "method": method, "params": params}))
    }

    /// Sends one JSON-RPC request and waits for the reply that carries its id.
    fn request(&mut self, method: &str, params: Value) -> std::result::Result<Value, String> {
        self.next_id += 1;
        let id = self.next_id;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        loop {
            let remaining = self.deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(format!(
                    "PhotoCraft did not answer {method} within the time limit"
                ));
            }
            match self.lines.recv_timeout(remaining) {
                Ok(message) => {
                    if message.get("id").and_then(Value::as_u64) != Some(id) {
                        continue;
                    }
                    if let Some(error) = message.get("error") {
                        let text = error
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("protocol error");
                        return Err(format!("{method}: {text}"));
                    }
                    return Ok(message.get("result").cloned().unwrap_or(Value::Null));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    return Err(format!(
                        "PhotoCraft did not answer {method} within the time limit"
                    ));
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(format!(
                        "PhotoCraft closed its output before answering {method}"
                    ));
                }
            }
        }
    }
}

impl Engine for StdioEngine {
    fn executable(&self) -> Option<String> {
        Some(self.executable.clone())
    }

    fn version(&self) -> Option<String> {
        self.version.clone()
    }

    fn call(&mut self, tool: &str, arguments: &Value) -> std::result::Result<Value, String> {
        let result = self.request("tools/call", json!({"name": tool, "arguments": arguments}))?;
        let text = result
            .get("content")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        if result
            .get("isError")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            return Err(if text.is_empty() {
                format!("{tool} failed")
            } else {
                text
            });
        }
        if text.trim().is_empty() {
            return Ok(Value::Null);
        }
        Ok(serde_json::from_str(&text).unwrap_or(Value::String(text)))
    }
}

impl Drop for StdioEngine {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) | Err(_) => break,
                Ok(None) if Instant::now() >= deadline => break,
                Ok(None) => thread::sleep(Duration::from_millis(20)),
            }
        }
    }
}

/// Decoded size and format name of an image, when the build can decode it.
fn inspect_image(bytes: &[u8]) -> Option<(String, u32, u32)> {
    let format = image::guess_format(bytes).ok()?;
    let reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
    let (width, height) = reader.into_dimensions().ok()?;
    let name = match format {
        image::ImageFormat::Png => "png",
        image::ImageFormat::Jpeg => "jpeg",
        _ => "other",
    };
    Some((name.to_string(), width, height))
}

/// Issues that stop the recipe before the engine is asked to run anything.
fn blocking(issues: &[Issue]) -> bool {
    issues
        .iter()
        .any(|issue| !matches!(issue.code, "missing_attribution" | "missing_license"))
}

/// Checks every step against the engine's own catalogue. The catalogue depends
/// on the open document (`needsDocument` commands are disabled until one is
/// open), so this runs after `doc_open`.
fn check_catalogue(engine: &mut dyn Engine, recipe: &Recipe, issues: &mut Vec<Issue>) {
    let catalogue = match engine.call("command_list", &json!({"compact": true})) {
        Ok(catalogue) => catalogue,
        Err(message) => {
            issues.push(Issue {
                code: "engine_failed",
                message: format!("command_list: {message}"),
            });
            return;
        }
    };
    let rows = catalogue.as_array().cloned().unwrap_or_default();
    let mut unknown = Vec::new();
    let mut disabled = Vec::new();
    for step in &recipe.steps {
        let row = rows
            .iter()
            .find(|row| row.get("id").and_then(Value::as_str) == Some(step.id.as_str()));
        match row {
            None => unknown.push(step.id.clone()),
            Some(row) if row.get("enabled").and_then(Value::as_bool) == Some(false) => {
                disabled.push(step.id.clone())
            }
            Some(_) => {}
        }
    }
    if !unknown.is_empty() {
        issues.push(Issue {
            code: "unknown_command",
            message: format!(
                "this PhotoCraft build has no such command: {}",
                unknown.join(", ")
            ),
        });
    }
    if !disabled.is_empty() {
        issues.push(Issue {
            code: "command_disabled",
            message: format!("this document cannot run: {}", disabled.join(", ")),
        });
    }
}

/// Runs the recipe steps as one engine batch on the open document.
fn run_steps(engine: &mut dyn Engine, recipe: &Recipe, issues: &mut Vec<Issue>) {
    check_catalogue(engine, recipe, issues);
    if blocking(issues) {
        return;
    }
    let steps: Vec<Value> = recipe
        .steps
        .iter()
        .map(|step| {
            let mut entry = json!({"id": step.id});
            if let Some(params) = &step.params {
                entry["params"] = params.clone();
            }
            entry
        })
        .collect();
    match engine.call(
        "command_batch",
        &json!({"steps": steps, "stop_on_error": true}),
    ) {
        Err(message) => issues.push(Issue {
            code: "step_failed",
            message,
        }),
        Ok(payload) => {
            let failed = payload.get("failed").and_then(Value::as_u64).unwrap_or(0);
            if failed > 0 {
                issues.push(Issue {
                    code: "step_failed",
                    message: format!(
                        "{failed} of {} steps failed: {}",
                        recipe.steps.len(),
                        step_failure(&payload)
                    ),
                });
            }
        }
    }
}

fn document_report(payload: &Value) -> Option<DocumentReport> {
    let width = u32::try_from(payload.get("width")?.as_u64()?).ok()?;
    let height = u32::try_from(payload.get("height")?.as_u64()?).ok()?;
    let history = payload
        .get("history")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|entry| entry.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    Some(DocumentReport {
        width,
        height,
        mode: payload
            .get("mode")
            .and_then(Value::as_str)
            .map(str::to_string),
        depth: payload
            .get("depth")
            .and_then(Value::as_u64)
            .and_then(|value| u32::try_from(value).ok()),
        history,
    })
}

fn step_failure(payload: &Value) -> String {
    let entry = payload
        .get("results")
        .and_then(Value::as_array)
        .and_then(|results| {
            results
                .iter()
                .find(|entry| entry.get("ok").and_then(Value::as_bool) == Some(false))
        });
    match entry {
        Some(entry) => {
            let mut text = serde_json::to_string(entry).unwrap_or_default();
            text.truncate(240);
            text
        }
        None => "no failing step reported".to_string(),
    }
}

fn inspect_output(
    recipe: &Recipe,
    out_root: &Path,
    issues: &mut Vec<Issue>,
) -> Option<OutputReport> {
    let path = out_root.join(&recipe.output.file);
    let metadata = match fs::metadata(&path) {
        Ok(metadata) if metadata.is_file() => metadata,
        _ => {
            issues.push(Issue {
                code: "missing_output",
                message: format!("the recipe did not write {}", recipe.output.file),
            });
            return None;
        }
    };
    if metadata.len() == 0 || metadata.len() > recipe.max_bytes {
        issues.push(Issue {
            code: "oversized_output",
            message: format!(
                "{} is {} bytes; the ceiling is {} bytes",
                recipe.output.file,
                metadata.len(),
                recipe.max_bytes
            ),
        });
        return None;
    }
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) => {
            issues.push(Issue {
                code: "missing_output",
                message: format!("cannot read {}: {error}", recipe.output.file),
            });
            return None;
        }
    };
    let sha256 = change_plan::sha(&bytes);
    let (format, width, height) = match inspect_image(&bytes) {
        Some((format, width, height)) => (Some(format), Some(width), Some(height)),
        None => {
            issues.push(Issue {
                code: "invalid_output_image",
                message: format!("{} could not be decoded as an image", recipe.output.file),
            });
            (None, None, None)
        }
    };
    if let (Some(expect), Some(width), Some(height)) = (&recipe.expect, width, height)
        && (width != expect.width || height != expect.height)
    {
        issues.push(Issue {
            code: "size_mismatch",
            message: format!(
                "the recipe expects {}x{} but the derived image is {width}x{height}",
                expect.width, expect.height
            ),
        });
    }
    Some(OutputReport {
        file: recipe.output.file.clone(),
        sha256,
        bytes: bytes.len() as u64,
        format,
        width,
        height,
    })
}

/// Runs one recipe against an engine and reports the derived asset.
pub fn run_recipe(
    recipe: &Recipe,
    recipe_bytes: &[u8],
    read_root: &Path,
    out_root: &Path,
    engine: &mut dyn Engine,
) -> Result<Report> {
    validate(recipe)?;
    prepare_out_root(out_root)?;
    fs::write(out_root.join(RECIPE_FILE), recipe_bytes)
        .with_context(|| format!("cannot write {RECIPE_FILE}"))?;
    let recipe_report = FileReport {
        path: RECIPE_FILE.to_string(),
        sha256: change_plan::sha(recipe_bytes),
        bytes: recipe_bytes.len() as u64,
        width: None,
        height: None,
    };
    let mut issues: Vec<Issue> = Vec::new();
    if recipe.attribution.is_none() {
        issues.push(Issue {
            code: "missing_attribution",
            message: "the derived asset has no attribution".into(),
        });
    }
    if recipe.license.is_none() {
        issues.push(Issue {
            code: "missing_license",
            message: "the derived asset has no licence".into(),
        });
    }
    // The master: hashed before anything runs and again afterwards. It is only
    // ever read; the engine's write root is this job's fresh directory.
    let input_path = match crate::asset_plan::resolve_file(read_root, &recipe.input) {
        Ok(path) => path,
        Err(_) => read_root.join(recipe.input.replace('/', std::path::MAIN_SEPARATOR_STR)),
    };
    let input_confined = dunce::canonicalize(read_root)
        .ok()
        .zip(dunce::canonicalize(&input_path).ok())
        .is_some_and(|(root, file)| file.starts_with(&root) && file.is_file());
    let mut input: Option<FileReport> = None;
    if !input_confined {
        issues.push(Issue {
            code: "missing_input",
            message: format!(
                "the master '{}' is not a regular file inside the read root",
                recipe.input
            ),
        });
    } else {
        match fs::metadata(&input_path) {
            Ok(metadata) if metadata.is_file() && metadata.len() <= MAX_INPUT_BYTES => {
                match fs::read(&input_path) {
                    Ok(bytes) => {
                        let (width, height) = match inspect_image(&bytes) {
                            Some((_, width, height)) => (Some(width), Some(height)),
                            None => (None, None),
                        };
                        input = Some(FileReport {
                            path: recipe.input.clone(),
                            sha256: change_plan::sha(&bytes),
                            bytes: bytes.len() as u64,
                            width,
                            height,
                        });
                    }
                    Err(error) => issues.push(Issue {
                        code: "missing_input",
                        message: format!("cannot read the master '{}': {error}", recipe.input),
                    }),
                }
            }
            Ok(metadata) if metadata.is_file() => issues.push(Issue {
                code: "oversized_input",
                message: format!(
                    "the master '{}' is {} bytes, above the {MAX_INPUT_BYTES}-byte ceiling",
                    recipe.input,
                    metadata.len()
                ),
            }),
            _ => issues.push(Issue {
                code: "missing_input",
                message: format!(
                    "the master '{}' is not a file below the read root",
                    recipe.input
                ),
            }),
        }
    }
    let version = engine.version();
    let mut document = None;
    let mut output = None;
    if version.is_none() {
        issues.push(Issue {
            code: "missing_photocraft",
            message: "no PhotoCraft executable: pass --photocraft <path>, or set VPX_PHOTOCRAFT_EXE or PHOTOCRAFT_CLI".into(),
        });
    }
    let can_run = version.is_some() && input.is_some() && !blocking(&issues);
    if can_run && !blocking(&issues) {
        match engine.call("doc_open", &json!({"path": recipe.input})) {
            Err(message) => issues.push(Issue {
                code: "open_failed",
                message,
            }),
            Ok(_) => run_steps(engine, recipe, &mut issues),
        }
    }
    if can_run && !blocking(&issues) {
        if let Err(message) = engine.call("doc_export", &json!({"path": recipe.output.file})) {
            issues.push(Issue {
                code: "export_failed",
                message,
            });
        }
    }
    if can_run && let Ok(payload) = engine.call("doc_inspect", &json!({})) {
        document = document_report(&payload);
    }
    if can_run && !blocking(&issues) {
        output = inspect_output(recipe, out_root, &mut issues);
    }
    // The master must be byte-identical afterwards.
    let mut input_unchanged = false;
    if let Some(report) = &input {
        match fs::read(&input_path) {
            Ok(bytes) if change_plan::sha(&bytes) == report.sha256 => input_unchanged = true,
            Ok(_) => issues.push(Issue {
                code: "input_mutated",
                message: format!("the master '{}' changed during the recipe", recipe.input),
            }),
            Err(error) => issues.push(Issue {
                code: "input_mutated",
                message: format!(
                    "the master '{}' is gone after the recipe: {error}",
                    recipe.input
                ),
            }),
        }
    }
    let status = if issues.is_empty() {
        "derived"
    } else {
        "blocked"
    };
    Ok(Report {
        schema_version: 1,
        status,
        recipe_id: recipe.recipe_id.trim().to_string(),
        photocraft: ToolReport {
            executable: engine.executable(),
            version,
            headless: true,
        },
        recipe: Some(recipe_report),
        input,
        document,
        steps: recipe
            .steps
            .iter()
            .map(|step| StepReport {
                id: step.id.clone(),
                note: step.note.clone(),
            })
            .collect(),
        output,
        input_unchanged,
        attribution: recipe.attribution.clone(),
        license: recipe.license.clone(),
        source: recipe.source.clone(),
        issues,
        note: NOTE,
    })
}

fn resolve_photocraft(explicit: Option<PathBuf>) -> Result<Option<PathBuf>> {
    if let Some(path) = explicit {
        if !path.is_file() {
            bail!("--photocraft {} is not a file", path.display());
        }
        return Ok(Some(path));
    }
    let Some(candidate) = std::env::var_os("VPX_PHOTOCRAFT_EXE")
        .or_else(|| std::env::var_os("PHOTOCRAFT_CLI"))
        .map(PathBuf::from)
    else {
        return Ok(None);
    };
    Ok(candidate.is_file().then_some(candidate))
}

fn parse_args(
    args: Vec<std::ffi::OsString>,
) -> Result<(PathBuf, PathBuf, PathBuf, Option<PathBuf>)> {
    let mut request: Option<PathBuf> = None;
    let mut read_root: Option<PathBuf> = None;
    let mut out_root: Option<PathBuf> = None;
    let mut photocraft: Option<PathBuf> = None;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.to_string_lossy().as_ref() {
            "--photocraft-recipe" => {}
            "--request" => {
                request = Some(PathBuf::from(
                    args.next().context("--request needs a path")?,
                ))
            }
            "--read-root" => {
                read_root = Some(PathBuf::from(
                    args.next().context("--read-root needs a path")?,
                ))
            }
            "--out-root" => {
                out_root = Some(PathBuf::from(
                    args.next().context("--out-root needs a path")?,
                ))
            }
            "--photocraft" => {
                photocraft = Some(PathBuf::from(
                    args.next().context("--photocraft needs a path")?,
                ))
            }
            other => bail!("unexpected argument: {other}"),
        }
    }
    Ok((
        request.context("--request <recipe json> is required")?,
        read_root.context("--read-root <master directory> is required")?,
        out_root.context("--out-root <fresh directory> is required")?,
        photocraft,
    ))
}

pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    let (request_path, read_root, out_root, photocraft) = match parse_args(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_PHOTOCRAFT_INVALID_INPUT: {error}");
            return 2;
        }
    };
    if !read_root.is_dir() {
        eprintln!(
            "VPX_PHOTOCRAFT_INVALID_INPUT: the read root {} is not an existing directory",
            read_root.display()
        );
        return 2;
    }
    let bytes = match fs::metadata(&request_path) {
        Ok(metadata) if metadata.len() <= MAX_REQUEST_BYTES => match fs::read(&request_path) {
            Ok(bytes) => bytes,
            Err(error) => {
                eprintln!("VPX_PHOTOCRAFT_INVALID_INPUT: {error}");
                return 2;
            }
        },
        Ok(_) => {
            eprintln!("VPX_PHOTOCRAFT_INVALID_INPUT: the request is larger than 256 KiB");
            return 2;
        }
        Err(error) => {
            eprintln!("VPX_PHOTOCRAFT_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let recipe: Recipe = match serde_json::from_slice(&bytes) {
        Ok(recipe) => recipe,
        Err(error) => {
            eprintln!("VPX_PHOTOCRAFT_INVALID_INPUT: {error}");
            return 2;
        }
    };
    if let Err(error) = validate(&recipe) {
        eprintln!("VPX_PHOTOCRAFT_INVALID_INPUT: {error:#}");
        return 2;
    }
    if let Err(error) = prepare_out_root(&out_root) {
        eprintln!("VPX_PHOTOCRAFT_INVALID_INPUT: {error:#}");
        return 2;
    }
    let executable = match resolve_photocraft(photocraft) {
        Ok(executable) => executable,
        Err(error) => {
            eprintln!("VPX_PHOTOCRAFT_INVALID_INPUT: {error:#}");
            return 2;
        }
    };
    let report = match executable {
        Some(executable) => {
            let timeout = Duration::from_secs(recipe.timeout_seconds);
            match StdioEngine::start(&executable, &read_root, &out_root, timeout) {
                Ok(mut engine) => {
                    match run_recipe(&recipe, &bytes, &read_root, &out_root, &mut engine) {
                        Ok(report) => report,
                        Err(error) => {
                            eprintln!("VPX_PHOTOCRAFT_INVALID_INPUT: {error:#}");
                            return 2;
                        }
                    }
                }
                Err(message) => {
                    eprintln!("VPX_PHOTOCRAFT_ENGINE_ERROR: {message}");
                    return 3;
                }
            }
        }
        None => match run_recipe(&recipe, &bytes, &read_root, &out_root, &mut AbsentEngine) {
            Ok(report) => report,
            Err(error) => {
                eprintln!("VPX_PHOTOCRAFT_INVALID_INPUT: {error:#}");
                return 2;
            }
        },
    };
    let text = match serde_json::to_string_pretty(&report) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("VPX_PHOTOCRAFT_OUTPUT_ERROR: {error}");
            return 4;
        }
    };
    let receipt = out_root.join(RECEIPT_FILE);
    if let Err(error) = fs::write(&receipt, format!("{text}\n")) {
        eprintln!(
            "VPX_PHOTOCRAFT_OUTPUT_ERROR: cannot write {}: {error}",
            receipt.display()
        );
        return 4;
    }
    println!("{text}");
    if report.status == "derived" { 0 } else { 3 }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in engine: no PhotoCraft install is needed in CI.
    struct StubEngine {
        version: Option<String>,
        catalogue: Vec<(String, bool)>,
        fail_catalogue: bool,
        fail_open: Option<String>,
        batch_failed: u64,
        fail_export: Option<String>,
        inspect: Value,
        out: PathBuf,
        write_image: Option<(u32, u32)>,
        write_garbage: bool,
        mutate_input: Option<PathBuf>,
        calls: Vec<String>,
    }

    impl StubEngine {
        fn new(out: PathBuf) -> Self {
            Self {
                version: Some("0.24.6".into()),
                catalogue: vec![
                    ("image.imageSize".into(), true),
                    ("image.adjustments.levels".into(), true),
                ],
                fail_catalogue: false,
                fail_open: None,
                batch_failed: 0,
                fail_export: None,
                inspect: json!({
                    "width": 32,
                    "height": 24,
                    "mode": "Rgb",
                    "depth": 8,
                    "history": ["Open", "Image Size", "Levels"]
                }),
                out,
                write_image: Some((32, 24)),
                write_garbage: false,
                mutate_input: None,
                calls: Vec::new(),
            }
        }
    }

    impl Engine for StubEngine {
        fn executable(&self) -> Option<String> {
            self.version.as_ref().map(|_| "stub-photocraft".to_string())
        }

        fn version(&self) -> Option<String> {
            self.version.clone()
        }

        fn call(&mut self, tool: &str, _arguments: &Value) -> std::result::Result<Value, String> {
            self.calls.push(tool.to_string());
            match tool {
                "doc_open" => match &self.fail_open {
                    Some(message) => Err(message.clone()),
                    None => Ok(json!({"width": 64, "height": 48, "index": 0, "layers": 1})),
                },
                "command_list" => {
                    if self.fail_catalogue {
                        return Err("catalogue unavailable".into());
                    }
                    Ok(Value::Array(
                        self.catalogue
                            .iter()
                            .map(|(id, enabled)| json!({"id": id, "enabled": enabled}))
                            .collect(),
                    ))
                }
                "command_batch" => Ok(json!({
                    "completed": 2 - self.batch_failed,
                    "failed": self.batch_failed,
                    "results": [{"ok": self.batch_failed == 0, "error": "boom"}]
                })),
                "doc_export" => {
                    if let Some(message) = &self.fail_export {
                        return Err(message.clone());
                    }
                    if let Some((width, height)) = self.write_image {
                        let image = image::RgbaImage::from_pixel(
                            width,
                            height,
                            image::Rgba([10, 20, 30, 255]),
                        );
                        image
                            .save(self.out.join("derived.png"))
                            .map_err(|error| error.to_string())?;
                    }
                    if self.write_garbage {
                        fs::write(self.out.join("derived.png"), b"not an image").expect("garbage");
                    }
                    if let Some(path) = &self.mutate_input {
                        fs::write(path, b"changed by the engine").expect("mutate");
                    }
                    Ok(json!({"path": "derived.png", "warnings": []}))
                }
                "doc_inspect" => Ok(self.inspect.clone()),
                other => Err(format!("unexpected tool {other}")),
            }
        }
    }

    fn recipe_json() -> Value {
        json!({
            "schema_version": 1,
            "recipe_id": "playfield.preview",
            "input": "master.png",
            "steps": [
                {"id": "image.imageSize", "params": {"width": 32, "height": 24}, "note": "downscale"},
                {"id": "image.adjustments.levels", "params": {"gamma": 1.05}}
            ],
            "output": {"file": "derived.png"},
            "expect": {"width": 32, "height": 24},
            "attribution": "vpx-mcp art recipe",
            "license": "MIT",
            "source": "master photograph"
        })
    }

    fn recipe() -> (Recipe, Vec<u8>) {
        let bytes = serde_json::to_vec_pretty(&recipe_json()).expect("json");
        let recipe: Recipe = serde_json::from_slice(&bytes).expect("recipe");
        (recipe, bytes)
    }

    fn master(dir: &Path) -> PathBuf {
        let path = dir.join("master.png");
        let image = image::RgbaImage::from_pixel(64, 48, image::Rgba([200, 40, 60, 255]));
        image.save(&path).expect("master");
        path
    }

    fn codes(report: &Report) -> Vec<&'static str> {
        report.issues.iter().map(|issue| issue.code).collect()
    }

    fn setup() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().expect("dir");
        let read = dir.path().join("read");
        fs::create_dir_all(&read).expect("read root");
        master(&read);
        let out = dir.path().join("out");
        (dir, read, out)
    }

    #[test]
    fn a_recipe_derives_the_asset_and_reports_it() {
        let (_dir, read, out) = setup();
        let (recipe, bytes) = recipe();
        let mut engine = StubEngine::new(out.clone());
        let report = run_recipe(&recipe, &bytes, &read, &out, &mut engine).expect("run");
        assert_eq!(report.status, "derived", "{:?}", codes(&report));
        assert!(report.issues.is_empty());
        let output = report.output.expect("output");
        assert_eq!(output.file, "derived.png");
        assert_eq!(output.format.as_deref(), Some("png"));
        assert_eq!((output.width, output.height), (Some(32), Some(24)));
        assert_eq!(output.sha256.len(), 64);
        let input = report.input.expect("input");
        assert_eq!(input.sha256.len(), 64);
        assert_eq!((input.width, input.height), (Some(64), Some(48)));
        assert!(report.input_unchanged);
        let document = report.document.expect("document");
        assert_eq!(document.history, ["Open", "Image Size", "Levels"]);
        assert_eq!(report.photocraft.version.as_deref(), Some("0.24.6"));
        assert_eq!(
            report.photocraft.executable.as_deref(),
            Some("stub-photocraft")
        );
        assert_eq!(
            engine.calls,
            [
                "doc_open",
                "command_list",
                "command_batch",
                "doc_export",
                "doc_inspect"
            ],
            "the catalogue is read with the document open"
        );
        assert!(out.join(RECIPE_FILE).is_file(), "the recipe is kept");
        assert_eq!(report.recipe.expect("recipe").sha256.len(), 64);
    }

    #[test]
    fn an_unknown_or_disabled_command_stops_before_the_batch() {
        let (dir, read, out) = setup();
        let (recipe, bytes) = recipe();

        let mut engine = StubEngine::new(out.clone());
        engine.catalogue = vec![("image.imageSize".into(), true)];
        let report = run_recipe(&recipe, &bytes, &read, &out, &mut engine).expect("run");
        assert_eq!(report.status, "blocked");
        assert_eq!(codes(&report), ["unknown_command"]);
        assert!(
            !engine.calls.contains(&"command_batch".to_string()),
            "{:?}",
            engine.calls
        );
        assert!(!engine.calls.contains(&"doc_export".to_string()));
        assert!(report.output.is_none());

        let out2 = dir.path().join("out2");
        let mut engine = StubEngine::new(out2.clone());
        engine.catalogue = vec![
            ("image.imageSize".into(), false),
            ("image.adjustments.levels".into(), true),
        ];
        let report = run_recipe(&recipe, &bytes, &read, &out2, &mut engine).expect("run");
        assert_eq!(codes(&report), ["command_disabled"]);
        assert!(!engine.calls.contains(&"command_batch".to_string()));
    }

    #[test]
    fn engine_failures_are_named() {
        let (dir, read, out) = setup();
        let (recipe, bytes) = recipe();

        let mut engine = StubEngine::new(out.clone());
        engine.fail_open = Some("cannot open the master".into());
        let report = run_recipe(&recipe, &bytes, &read, &out, &mut engine).expect("run");
        assert_eq!(codes(&report), ["open_failed"]);

        let out2 = dir.path().join("out2");
        let mut engine = StubEngine::new(out2.clone());
        engine.fail_catalogue = true;
        let report = run_recipe(&recipe, &bytes, &read, &out2, &mut engine).expect("run");
        assert_eq!(codes(&report), ["engine_failed"]);

        let out3 = dir.path().join("out3");
        let mut engine = StubEngine::new(out3.clone());
        engine.batch_failed = 1;
        let report = run_recipe(&recipe, &bytes, &read, &out3, &mut engine).expect("run");
        assert_eq!(codes(&report), ["step_failed"]);
        assert!(
            report.issues[0].message.contains("boom"),
            "{}",
            report.issues[0].message
        );

        let out4 = dir.path().join("out4");
        let mut engine = StubEngine::new(out4.clone());
        engine.fail_export = Some("write root denied".into());
        let report = run_recipe(&recipe, &bytes, &read, &out4, &mut engine).expect("run");
        assert_eq!(codes(&report), ["export_failed"]);
    }

    #[test]
    fn output_problems_are_named() {
        let (dir, read, out) = setup();
        let (recipe, bytes) = recipe();

        let mut engine = StubEngine::new(out.clone());
        engine.write_image = None;
        let report = run_recipe(&recipe, &bytes, &read, &out, &mut engine).expect("run");
        assert_eq!(codes(&report), ["missing_output"]);

        let out2 = dir.path().join("out2");
        let mut engine = StubEngine::new(out2.clone());
        engine.write_garbage = true;
        let report = run_recipe(&recipe, &bytes, &read, &out2, &mut engine).expect("run");
        assert_eq!(codes(&report), ["invalid_output_image"]);

        let out3 = dir.path().join("out3");
        let mut engine = StubEngine::new(out3.clone());
        engine.write_image = Some((16, 16));
        let report = run_recipe(&recipe, &bytes, &read, &out3, &mut engine).expect("run");
        assert_eq!(codes(&report), ["size_mismatch"]);

        let out4 = dir.path().join("out4");
        let mut engine = StubEngine::new(out4.clone());
        let mut tight = recipe.clone();
        tight.max_bytes = 16;
        let report = run_recipe(&tight, &bytes, &read, &out4, &mut engine).expect("run");
        assert_eq!(codes(&report), ["oversized_output"]);
    }

    #[test]
    fn a_mutated_master_missing_tool_and_missing_credit_are_reported() {
        let (dir, read, out) = setup();
        let (recipe, bytes) = recipe();

        let mut engine = StubEngine::new(out.clone());
        engine.mutate_input = Some(read.join("master.png"));
        let report = run_recipe(&recipe, &bytes, &read, &out, &mut engine).expect("run");
        assert!(!report.input_unchanged);
        assert!(
            codes(&report).contains(&"input_mutated"),
            "{:?}",
            codes(&report)
        );

        let out2 = dir.path().join("out2");
        let mut absent = AbsentEngine;
        let report = run_recipe(&recipe, &bytes, &read, &out2, &mut absent).expect("run");
        assert_eq!(codes(&report), ["missing_photocraft"]);
        assert!(report.output.is_none());

        let out3 = dir.path().join("out3");
        let mut value = recipe_json();
        value["attribution"] = Value::Null;
        value["license"] = Value::Null;
        let without_credit: Recipe = serde_json::from_value(value).expect("recipe");
        let out_bytes = serde_json::to_vec(&without_credit).expect("json");
        let mut engine = StubEngine::new(out3.clone());
        let report =
            run_recipe(&without_credit, &out_bytes, &read, &out3, &mut engine).expect("run");
        assert_eq!(report.status, "blocked");
        assert_eq!(codes(&report), ["missing_attribution", "missing_license"]);
        assert!(report.output.is_some(), "the asset is still derived");
    }

    #[test]
    fn invalid_recipes_and_a_missing_master_are_refused() {
        let (dir, read, _out) = setup();
        let mutations: [fn(&mut Value); 8] = [
            |value| value["schema_version"] = 2.into(),
            |value| value["recipe_id"] = "no spaces".into(),
            |value| value["input"] = "../escape.png".into(),
            |value| value["steps"] = json!([]),
            |value| value["steps"][0]["id"] = "not a command id".into(),
            |value| value["steps"][0]["params"] = json!([1, 2]),
            |value| value["output"]["file"] = "sub/dir/derived.png".into(),
            |value| value["output"]["file"] = "derived.tiff".into(),
        ];
        for mutate in mutations {
            let mut value = recipe_json();
            mutate(&mut value);
            let recipe: Recipe = serde_json::from_value(value.clone()).expect("parse");
            assert!(validate(&recipe).is_err(), "expected refusal for {value}");
        }
        let mut value = recipe_json();
        value["expect"] = json!({"width": 0, "height": 24});
        let zero_sized: Recipe = serde_json::from_value(value).expect("parse");
        assert!(validate(&zero_sized).is_err());

        // A master that is not there blocks the recipe without any engine call.
        let (recipe, bytes) = recipe();
        let out = dir.path().join("out-missing");
        let mut engine = StubEngine::new(out.clone());
        let mut missing = recipe.clone();
        missing.input = "absent.png".into();
        let report = run_recipe(&missing, &bytes, &read, &out, &mut engine).expect("run");
        assert_eq!(codes(&report), ["missing_input"]);
        assert!(engine.calls.is_empty(), "{:?}", engine.calls);

        // An occupied output directory is refused.
        let occupied = dir.path().join("occupied");
        fs::create_dir_all(&occupied).expect("dir");
        fs::write(occupied.join("derived.png"), b"earlier").expect("write");
        let error = run_recipe(&recipe, &bytes, &read, &occupied, &mut engine).expect_err("refuse");
        assert!(error.to_string().contains("not empty"), "{error}");
    }
}
