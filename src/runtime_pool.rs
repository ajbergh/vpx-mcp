//! Isolated worker-pool runner (WF-09).
//!
//! Runs bounded concurrent worker processes with per-job work directories,
//! table copies, isolated `-PrefPath`/`-Ini`, private PinMAME/NVRAM folders,
//! unique logs, per-run timeouts, cancellation and process cleanup. The
//! combined report carries exit codes, findings, traces and captures.
//!
//! Each pool job launches its configured `exe` directly with the expanded
//! `args` followed by `-Play <table copy> -PrefPath <prefs> -Ini <ini>`; pool
//! entries are raw worker launches, not player-session JSON requests.
//!
//! The generated private `VPinballX.ini` sets `[Standalone] PinMAMEPath` to
//! the job's private `<work_dir>/pinmame` folder (whose `nvram` subfolder is
//! the isolated NVRAM directory), so real VPinball/PinMAME launches consume
//! the private folder through `-Ini`. `VPX_MCP_*`, `VPX_PINMAME_DIR` and
//! `VPX_NVRAM_DIR` are convenience variables for stub/helper workers, not
//! variables read by VPinball/PinMAME itself.
//!
//! Remaining shared constraints: GPU rendering, audio devices and desktop
//! window focus are host-wide resources. Isolation covers files, NVRAM, logs
//! and processes, not GPU/audio hardware; use one job per GPU-heavy session or
//! a separate desktop/session for focus-sensitive captures.
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, VecDeque};
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const SCHEMA_VERSION: u32 = 1;
pub const DEFAULT_JOBS: usize = 1;
pub const MIN_JOBS: usize = 1;
pub const MAX_JOBS: usize = 16;
pub const MAX_POOL_JOBS: usize = 64;
pub const DEFAULT_TIMEOUT_MS: u64 = 120_000;
pub const MIN_TIMEOUT_MS: u64 = 1;
pub const MAX_TIMEOUT_MS: u64 = 3_600_000;
const MAX_REQUEST_BYTES: usize = 1024 * 1024;
const MAX_NVRAM_BYTES: u64 = 64 * 1024 * 1024;
const MAX_ARTIFACT_BYTES: u64 = 1024 * 1024;
const MAX_REPORT_ITEMS: usize = 64;
const MAX_TAIL_LINES: usize = 40;
const POLL_MS: u64 = 25;

/// Host-wide constraints that remain shared between isolated jobs.
pub const SHARED_CONSTRAINTS: [&str; 2] = [
    "GPU rendering, audio devices and desktop window focus are shared host resources; per-job work directories, preferences/ini, NVRAM, logs and timeouts isolate files and processes, not GPU/audio hardware.",
    "Run one job per GPU-heavy session or use a separate desktop/session for focus-sensitive captures; stub workers do not require a display.",
];

/// Stage that produced a pool failure; validation errors map to exit code 2
/// and execution/output setup failures map to exit code 4.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PoolErrorStage {
    InvalidInput,
    Execution,
}

/// Typed pool failure carrying whether the error came from request validation
/// or from execution/output setup.
#[derive(Debug)]
pub struct PoolError {
    stage: PoolErrorStage,
    error: anyhow::Error,
}

impl PoolError {
    fn invalid_input(error: anyhow::Error) -> Self {
        Self {
            stage: PoolErrorStage::InvalidInput,
            error,
        }
    }

    fn execution(error: anyhow::Error) -> Self {
        Self {
            stage: PoolErrorStage::Execution,
            error,
        }
    }

    pub fn stage(&self) -> PoolErrorStage {
        self.stage
    }

    pub fn exit_code(&self) -> u8 {
        match self.stage() {
            PoolErrorStage::InvalidInput => 2,
            PoolErrorStage::Execution => 4,
        }
    }

    pub fn label(&self) -> &'static str {
        match self.stage() {
            PoolErrorStage::InvalidInput => "VPX_RUNTIME_POOL_INVALID_INPUT",
            PoolErrorStage::Execution => "VPX_RUNTIME_POOL_OUTPUT_ERROR",
        }
    }
}

impl std::fmt::Display for PoolError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{:#}", self.error)
    }
}

impl std::error::Error for PoolError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.error.as_ref())
    }
}

/// Cancellation token shared with running worker jobs.
#[derive(Debug, Clone, Default)]
pub struct CancelToken {
    inner: Arc<AtomicBool>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.inner.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.inner.load(Ordering::SeqCst)
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PoolRequest {
    pub schema_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out_root: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    /// Optional PinMAME folder copied into each job's private folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinmame_dir: Option<String>,
    /// Shared NVRAM snapshot restored into each job's private folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nvram_fixture: Option<NvramFixture>,
    pub jobs: Vec<Job>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Job {
    pub id: String,
    pub table: String,
    #[serde(alias = "command", alias = "player_exe")]
    pub exe: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rom: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nvram_fixture: Option<NvramFixture>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct NvramFixture {
    pub snapshot: String,
    /// `restore` (default) or `seed`.
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub rom: Option<String>,
    /// Target file name inside the private NVRAM folder.
    #[serde(default)]
    pub filename: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PoolOptions {
    pub request: PathBuf,
    pub out_root: Option<PathBuf>,
    pub jobs: usize,
    pub timeout_ms: Option<u64>,
    pub json: Option<PathBuf>,
    pub cancel_after_ms: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct PoolReport {
    pub schema_version: u32,
    pub id: Option<String>,
    pub out_root: String,
    pub max_jobs: usize,
    pub jobs_requested: usize,
    pub jobs_completed: usize,
    pub jobs_failed: usize,
    pub duration_ms: u64,
    pub cancelled: bool,
    pub shared_constraints: Vec<&'static str>,
    pub jobs: Vec<JobReport>,
}

#[derive(Debug, Serialize)]
pub struct JobReport {
    pub id: String,
    /// `completed`, `failed`, `timeout`, `cancelled` or `invalid`.
    pub status: String,
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
    pub work_dir: Option<String>,
    pub table_copy: Option<String>,
    pub table_sha256: Option<String>,
    pub prefs_dir: Option<String>,
    pub ini: Option<String>,
    pub log: Option<String>,
    pub stdout_log: Option<String>,
    pub stderr_log: Option<String>,
    pub pinmame_dir: Option<String>,
    pub nvram_dir: Option<String>,
    pub nvram_fixture: Option<NvramFixtureReport>,
    pub command_line: String,
    pub stdout_tail: Vec<String>,
    pub stderr_tail: Vec<String>,
    pub log_tail: Vec<String>,
    pub findings: Vec<Value>,
    pub traces: Vec<Value>,
    pub captures: Vec<Value>,
    pub cleanup: CleanupReport,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanupReport {
    pub process_exited: bool,
    pub killed: bool,
    pub force_killed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NvramFixtureReport {
    pub snapshot: String,
    pub mode: String,
    /// `applied`, `skipped` or `unavailable`.
    pub state: String,
    pub target: Option<String>,
    pub sha256: Option<String>,
    pub bytes: Option<u64>,
}

pub fn help_text() -> &'static str {
    r#"--runtime-pool options:
  --request <pool.json>      worker-pool request (schema_version 1)
  --jobs <N>                 bounded concurrency (1-16)
  --out-root <folder>        output root for per-job work directories
  --json <fresh report.json> write the combined report
  --timeout-ms <ms>          default per-job timeout (1-3600000)
  --cancel-after-ms <ms>     cancel queued/running jobs after a delay (tests/abort)
  --help, -h                 show this help

Pool request schema (schema_version 1):
  schema_version   required, must be 1
  id               optional pool id (plain id rules below)
  out_root         optional safe output root path
  timeout_ms       optional default per-job timeout (1-3600000 ms)
  pinmame_dir      optional shared PinMAME folder copied into each job's private folder
  nvram_fixture    optional shared fixture object { snapshot, mode?, rom?, filename? };
                   snapshot is a safe path, mode is "restore" (default) or "seed";
                   fixture rom/filename are plain names and the final target after
                   adding .nv must be 1-128 characters
  jobs             required array of 1-64 job objects:
                   { id, table, exe|command|player_exe, args?, timeout_ms?,
                     env?, rom?, nvram_fixture? }
  Job fields:
    id             unique plain id (1-64 chars: letters, digits, '_', '-', '.';
                   no leading/trailing whitespace, trailing dot, '..' or Windows
                   reserved device names such as CON, PRN, AUX, NUL, COM1-9, LPT1-9)
    table          path to the .vpx table (copied into the job workdir)
    exe            path to the worker executable (aliases: command, player_exe)
    args           optional array (up to 64) expanded with placeholders
    timeout_ms     optional per-job timeout (1-3600000 ms)
    env            optional map (up to 32) of environment overrides
    rom            optional plain ROM name (1-64 chars)
    nvram_fixture  optional job fixture override (same shape as above)

Launch contract:
  Each pool job launches the configured raw `exe` directly (pool jobs are not
  player-session JSON requests) with the expanded `args` followed by:
    -Play <table copy> -PrefPath <prefs dir> -Ini <private VPinballX.ini>
  The generated private ini contains `[Standalone] PinMAMEPath = <private
  pinmame dir>` (whose `nvram` subfolder is the isolated NVRAM directory) so
  real VPinball/PinMAME picks up the private folder through `-Ini`.
  Stub/helper environment variables set for each job are VPX_MCP_JOB_ID,
  VPX_MCP_WORK_DIR, VPX_MCP_LOG, VPX_MCP_OUT_ROOT, VPX_MCP_TABLE_COPY,
  VPX_PINMAME_DIR, VPX_NVRAM_DIR and APPDATA. VPX_PINMAME_DIR/VPX_NVRAM_DIR and
  the VPX_MCP_* variables are conveniences for stub workers, not settings read
  by a direct VPinball/PinMAME launch.

Placeholders expanded in `args`:
  {job_id} {work_dir} {table} {prefs} {ini} {log} {pinmame_dir}
  {nvram_dir} {out_root}

Snapshot paths:
  An absolute `nvram_fixture.snapshot` is used as-is. A relative snapshot path
  always resolves against the effective pool `--out-root` (never the process
  working directory) and must exist there before the job starts.

Exit codes:
  0  all jobs completed and none were cancelled
  2  invalid input/request (parse or validation error)
  3  one or more jobs failed, timed out or were cancelled
  4  execution or output setup error (for example cannot create out-root,
     cannot write --json, or --json already exists)

Each job gets an isolated work directory, table copy, prefs/ini (-PrefPath/-Ini),
private PinMAME/NVRAM folder, unique log files and a bounded timeout. Remaining
shared constraints: GPU rendering, audio devices and desktop window focus are
host-wide; isolation does not partition GPU/audio hardware. Use one job per
GPU-heavy session or a separate desktop/session for focus-sensitive captures.
Stub workers do not need a display."#
}

fn is_windows_reserved_device_name(value: &str) -> bool {
    let stem = value.split('.').next().unwrap_or(value);
    matches!(
        stem.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn valid_job_id(id: &str) -> bool {
    if id.is_empty() || id != id.trim() || id.ends_with('.') || is_windows_reserved_device_name(id)
    {
        return false;
    }
    id.chars().count() <= 64
        && id != "."
        && id != ".."
        && !id.contains("..")
        && id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.'))
}

fn valid_path_text(value: &str, max: usize) -> bool {
    let trimmed = value.trim();
    !trimmed.is_empty()
        && trimmed.chars().count() <= max
        && !trimmed.contains('\0')
        && !trimmed.split(['/', '\\']).any(|part| part == "..")
}

fn valid_plain_name(value: &str, max: usize) -> bool {
    if value.is_empty()
        || value != value.trim()
        || value.ends_with('.')
        || is_windows_reserved_device_name(value)
    {
        return false;
    }
    value.chars().count() <= max
        && value != "."
        && value != ".."
        && !value.contains("..")
        && !value.contains(['/', '\\', ':'])
        && !value.contains('\0')
}

fn nvram_suffix_name(name: &str) -> String {
    if name.to_ascii_lowercase().ends_with(".nv") {
        name.to_string()
    } else {
        format!("{name}.nv")
    }
}

fn valid_fixture_target_name(name: &str) -> bool {
    valid_plain_name(name, 128) && valid_plain_name(&nvram_suffix_name(name), 128)
}

fn validate_timeout(value: u64, label: &str) -> Result<()> {
    if !(MIN_TIMEOUT_MS..=MAX_TIMEOUT_MS).contains(&value) {
        bail!("{label} must be between {MIN_TIMEOUT_MS} and {MAX_TIMEOUT_MS}");
    }
    Ok(())
}

fn validate_fixture(fixture: &NvramFixture) -> Result<()> {
    if !valid_path_text(&fixture.snapshot, 1024) {
        bail!(
            "nvram_fixture.snapshot must be a safe path of 1-1024 characters without parent traversal"
        );
    }
    if let Some(mode) = &fixture.mode
        && !matches!(mode.as_str(), "restore" | "seed")
    {
        bail!("nvram_fixture.mode must be restore or seed");
    }
    if let Some(rom) = &fixture.rom
        && !valid_plain_name(rom, 64)
    {
        bail!("nvram_fixture.rom must be a plain ROM name of 1-64 characters");
    }
    if let Some(filename) = &fixture.filename
        && !valid_fixture_target_name(filename)
    {
        bail!(
            "nvram_fixture.filename must be a plain file name whose final .nv target is 1-128 characters"
        );
    }
    Ok(())
}

pub fn validate_request(request: &PoolRequest) -> Result<()> {
    if request.schema_version != SCHEMA_VERSION {
        bail!("schema_version must be {SCHEMA_VERSION}");
    }
    if let Some(id) = &request.id
        && !valid_job_id(id)
    {
        bail!("pool id must be 1-64 plain characters");
    }
    if let Some(out_root) = &request.out_root
        && !valid_path_text(out_root, 1024)
    {
        bail!("out_root must be a safe path of 1-1024 characters");
    }
    if let Some(dir) = &request.pinmame_dir
        && !valid_path_text(dir, 1024)
    {
        bail!("pinmame_dir must be a safe path of 1-1024 characters");
    }
    if let Some(timeout) = request.timeout_ms {
        validate_timeout(timeout, "timeout_ms")?;
    }
    if let Some(fixture) = &request.nvram_fixture {
        validate_fixture(fixture)?;
    }
    if request.jobs.is_empty() {
        bail!("jobs must contain at least one job");
    }
    if request.jobs.len() > MAX_POOL_JOBS {
        bail!("jobs exceeds the {MAX_POOL_JOBS}-job limit");
    }
    let mut seen = std::collections::BTreeSet::new();
    for job in &request.jobs {
        if !valid_job_id(&job.id) {
            bail!(
                "job id must be 1-64 plain characters (letters, digits, '_', '-', '.') without leading/trailing whitespace, trailing dots or '..'"
            );
        }
        if !seen.insert(job.id.to_ascii_lowercase()) {
            bail!("duplicate job id '{}'", job.id);
        }
        if !valid_path_text(&job.table, 1024) {
            bail!(
                "job '{}' table must be a safe path of 1-1024 characters",
                job.id
            );
        }
        if !valid_path_text(&job.exe, 1024) {
            bail!(
                "job '{}' exe must be a safe path of 1-1024 characters",
                job.id
            );
        }
        if job.args.len() > 64 {
            bail!("job '{}' args exceeds the 64-argument limit", job.id);
        }
        for arg in &job.args {
            if arg.chars().count() > 1024 || arg.contains('\0') {
                bail!(
                    "job '{}' has an argument longer than 1024 characters or with NUL",
                    job.id
                );
            }
        }
        if job.env.len() > 32 {
            bail!("job '{}' env exceeds the 32-entry limit", job.id);
        }
        for (key, value) in &job.env {
            if !valid_env_key(key) || value.chars().count() > 1024 || value.contains('\0') {
                bail!("job '{}' has a malformed or oversized env entry", job.id);
            }
        }
        if let Some(rom) = &job.rom
            && !valid_plain_name(rom, 64)
        {
            bail!(
                "job '{}' rom must be a plain ROM name of 1-64 characters",
                job.id
            );
        }
        if let Some(timeout) = job.timeout_ms {
            validate_timeout(timeout, &format!("job '{}' timeout_ms", job.id))?;
        }
        if let Some(fixture) = &job.nvram_fixture {
            validate_fixture(fixture)?;
        }
    }
    Ok(())
}

fn valid_env_key(key: &str) -> bool {
    !key.is_empty()
        && key.chars().count() <= 64
        && key
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-'))
}

pub fn parse(args: Vec<OsString>) -> Result<PoolOptions> {
    let mut request = None;
    let mut out_root = None;
    let mut jobs = DEFAULT_JOBS;
    let mut timeout_ms = None;
    let mut json = None;
    let mut cancel_after_ms = None;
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
            "--out-root" => out_root = Some(PathBuf::from(next("--out-root")?)),
            "--json" => json = Some(PathBuf::from(next("--json")?)),
            "--jobs" => {
                let raw = next("--jobs")?;
                jobs = raw
                    .parse::<usize>()
                    .with_context(|| format!("--jobs must be an integer, not '{raw}'"))?;
            }
            "--timeout-ms" => {
                let raw = next("--timeout-ms")?;
                let value = raw
                    .parse::<u64>()
                    .with_context(|| format!("--timeout-ms must be an integer, not '{raw}'"))?;
                validate_timeout(value, "--timeout-ms")?;
                timeout_ms = Some(value);
            }
            "--cancel-after-ms" => {
                let raw = next("--cancel-after-ms")?;
                let value = raw.parse::<u64>().with_context(|| {
                    format!("--cancel-after-ms must be an integer, not '{raw}'")
                })?;
                if value == 0 {
                    bail!("--cancel-after-ms must be at least 1");
                }
                cancel_after_ms = Some(value);
            }
            other => bail!("unknown option {other}"),
        }
    }
    if !(MIN_JOBS..=MAX_JOBS).contains(&jobs) {
        bail!("--jobs must be between {MIN_JOBS} and {MAX_JOBS}");
    }
    Ok(PoolOptions {
        request: request.ok_or_else(|| anyhow::anyhow!("--request is required"))?,
        out_root,
        jobs,
        timeout_ms,
        json,
        cancel_after_ms,
    })
}

fn sha256_file(path: &Path) -> Result<String> {
    let mut file = std::fs::File::open(path)
        .with_context(|| format!("Cannot open {} for hashing", path.display()))?;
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

fn allocate_work_dir(out_root: &Path, id: &str) -> Result<PathBuf> {
    std::fs::create_dir_all(out_root)
        .with_context(|| format!("Cannot create pool output root {}", out_root.display()))?;
    let base = out_root.join(id);
    std::fs::create_dir(&base)
        .with_context(|| format!("Cannot create fresh job work directory {}", base.display()))?;
    Ok(base)
}

fn copy_table_into(work_dir: &Path, table: &Path, notes: &mut Vec<String>) -> Result<PathBuf> {
    let metadata = std::fs::metadata(table)
        .with_context(|| format!("table {} does not exist", table.display()))?;
    if !metadata.is_file() {
        bail!("table {} is not a regular file", table.display());
    }
    let table_dir = work_dir.join("table");
    std::fs::create_dir_all(&table_dir)?;
    let name = table
        .file_name()
        .ok_or_else(|| anyhow::anyhow!("table path has no file name"))?;
    let destination = table_dir.join(name);
    std::fs::copy(table, &destination)
        .with_context(|| format!("Cannot copy table to {}", destination.display()))?;
    for extension in ["vbs", "ini", "nix", "directb2s"] {
        let source = table.with_extension(extension);
        if !source.is_file() {
            continue;
        }
        let metadata = match std::fs::symlink_metadata(&source) {
            Ok(metadata) => metadata,
            Err(_) => continue,
        };
        if metadata.file_type().is_symlink() || !metadata.file_type().is_file() {
            notes.push(format!(
                "table sidecar {} is not a regular file and was not copied",
                source.display()
            ));
            continue;
        }
        if metadata.len() > 64 * 1024 * 1024 {
            notes.push(format!(
                "table sidecar {} exceeds 64 MiB and was not copied",
                source.display()
            ));
            continue;
        }
        let sidecar_destination = destination.with_extension(extension);
        std::fs::copy(&source, &sidecar_destination).with_context(|| {
            format!(
                "Cannot copy table sidecar {} to {}",
                source.display(),
                sidecar_destination.display()
            )
        })?;
    }
    Ok(destination)
}

fn copy_pinmame_dir(source: &Path, destination: &Path) -> Result<usize> {
    if !source.is_dir() {
        bail!("pinmame_dir {} is not a directory", source.display());
    }
    let mut pending = VecDeque::from([(source.to_path_buf(), destination.to_path_buf(), 0usize)]);
    let mut files = 0usize;
    let mut bytes = 0u64;
    while let Some((from, to, depth)) = pending.pop_front() {
        if depth > 4 {
            continue;
        }
        std::fs::create_dir_all(&to)?;
        for entry in std::fs::read_dir(&from)
            .with_context(|| format!("Cannot read PinMAME folder {}", from.display()))?
        {
            let entry = entry?;
            let file_type = entry.file_type()?;
            if file_type.is_symlink() {
                continue;
            }
            let source_path = entry.path();
            let target_path = to.join(entry.file_name());
            if file_type.is_dir() {
                pending.push_back((source_path, target_path, depth + 1));
            } else if file_type.is_file() {
                let metadata = entry.metadata()?;
                if files >= 512 || bytes.saturating_add(metadata.len()) > MAX_NVRAM_BYTES {
                    continue;
                }
                std::fs::copy(&source_path, &target_path)?;
                files += 1;
                bytes = bytes.saturating_add(metadata.len());
            }
        }
    }
    Ok(files)
}

/// Resolves a fixture snapshot path against one explicit base: absolute paths
/// are used as-is, while relative paths always resolve under `out_root` (never
/// the process working directory). Existence is checked by the caller, so a
/// stale file in either location cannot change which base is selected.
fn resolve_snapshot_path(raw: &str, out_root: &Path) -> PathBuf {
    let path = PathBuf::from(raw);
    if path.is_absolute() {
        path
    } else {
        out_root.join(path)
    }
}

fn prepare_nvram(
    fixture: Option<&NvramFixture>,
    fallback_rom: Option<&str>,
    work_dir: &Path,
    out_root: &Path,
    pinmame_source: Option<&Path>,
) -> Result<(PathBuf, PathBuf, Option<NvramFixtureReport>, Vec<String>)> {
    let mut notes = Vec::new();
    let pinmame = work_dir.join("pinmame");
    let nvram = pinmame.join("nvram");
    std::fs::create_dir_all(&nvram)?;
    if let Some(source) = pinmame_source {
        let files = copy_pinmame_dir(source, &pinmame).with_context(|| {
            format!(
                "explicit pinmame_dir '{}' could not be copied into the job's private PinMAME folder; refusing to launch",
                source.display()
            )
        })?;
        notes.push(format!(
            "copied {files} file(s) from shared pinmame_dir into the job's private PinMAME folder"
        ));
    }
    let Some(fixture) = fixture else {
        return Ok((pinmame, nvram, None, notes));
    };
    let snapshot_path = resolve_snapshot_path(&fixture.snapshot, out_root);
    let result = (|| -> Result<NvramFixtureReport> {
        let metadata = std::fs::symlink_metadata(&snapshot_path).with_context(|| {
            format!(
                "nvram_fixture snapshot '{}' does not exist",
                snapshot_path.display()
            )
        })?;
        if metadata.file_type().is_symlink() || !metadata.file_type().is_file() {
            bail!(
                "nvram_fixture snapshot '{}' must be a regular file",
                snapshot_path.display()
            );
        }
        if metadata.len() == 0 || metadata.len() > MAX_NVRAM_BYTES {
            bail!(
                "nvram_fixture snapshot '{}' must be between 1 and {MAX_NVRAM_BYTES} bytes",
                snapshot_path.display()
            );
        }
        let bytes = std::fs::read(&snapshot_path)?;
        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        let sha256 = format!("{:x}", hasher.finalize());
        let target_name = fixture
            .filename
            .clone()
            .or_else(|| fixture.rom.clone())
            .or_else(|| fallback_rom.map(str::to_string))
            .or_else(|| {
                snapshot_path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| "nvram.nv".to_string());
        if !valid_fixture_target_name(&target_name) {
            bail!(
                "nvram_fixture target filename '{}' must be a plain file name whose final .nv target is 1-128 characters",
                target_name
            );
        }
        let target_name = nvram_suffix_name(&target_name);
        let target = nvram.join(&target_name);
        let mode = fixture.mode.clone().unwrap_or_else(|| "restore".into());
        if mode == "seed" && target.is_file() {
            return Ok(NvramFixtureReport {
                snapshot: snapshot_path.display().to_string(),
                mode,
                state: "skipped".into(),
                target: Some(target.display().to_string()),
                sha256: Some(sha256),
                bytes: Some(bytes.len() as u64),
            });
        }
        std::fs::write(&target, &bytes)
            .with_context(|| format!("Cannot restore NVRAM snapshot to {}", target.display()))?;
        Ok(NvramFixtureReport {
            snapshot: snapshot_path.display().to_string(),
            mode,
            state: "applied".into(),
            target: Some(target.display().to_string()),
            sha256: Some(sha256),
            bytes: Some(bytes.len() as u64),
        })
    })();
    match result {
        Ok(report) => Ok((pinmame, nvram, Some(report), notes)),
        Err(error) => Err(error).with_context(|| {
            format!(
                "explicit nvram_fixture '{}' could not be prepared for the isolated pool job; refusing to launch a non-deterministic run",
                snapshot_path.display()
            )
        }),
    }
}

fn write_private_ini(path: &Path, pinmame: &Path) -> Result<()> {
    let pinmame_text = pinmame.display().to_string();
    if pinmame_text.contains(['\r', '\n']) {
        bail!("private PinMAME path contains a line break and cannot be written to VPinballX.ini");
    }
    let content = format!("[Player]\r\n[Standalone]\r\nPinMAMEPath = {pinmame_text}\r\n");
    std::fs::write(path, content)
        .with_context(|| format!("Cannot create private ini {}", path.display()))
}

fn quote_arg(value: &str) -> String {
    if value.is_empty() || value.chars().any(char::is_whitespace) || value.contains('"') {
        format!("\"{}\"", value.replace('"', "\\\""))
    } else {
        value.to_string()
    }
}

fn expand_placeholders(
    args: &[String],
    job_id: &str,
    work_dir: &Path,
    table: &Path,
    prefs: &Path,
    ini: &Path,
    log: &Path,
    pinmame: &Path,
    nvram: &Path,
    out_root: &Path,
) -> Vec<String> {
    let replacements = [
        ("{job_id}", job_id.to_string()),
        ("{work_dir}", work_dir.display().to_string()),
        ("{table}", table.display().to_string()),
        ("{prefs}", prefs.display().to_string()),
        ("{ini}", ini.display().to_string()),
        ("{log}", log.display().to_string()),
        ("{pinmame_dir}", pinmame.display().to_string()),
        ("{nvram_dir}", nvram.display().to_string()),
        ("{out_root}", out_root.display().to_string()),
    ];
    args.iter()
        .map(|arg| {
            let mut expanded = arg.clone();
            for (needle, replacement) in &replacements {
                expanded = expanded.replace(needle, replacement);
            }
            expanded
        })
        .collect()
}

fn read_tail(path: &Path) -> Vec<String> {
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    let start = bytes.len().saturating_sub(64 * 1024);
    let text = String::from_utf8_lossy(&bytes[start..]);
    let mut lines: Vec<String> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.chars().take(512).collect())
        .collect();
    if lines.len() > MAX_TAIL_LINES {
        lines.drain(..lines.len() - MAX_TAIL_LINES);
    }
    lines
}

fn read_log_tail(path: &Path) -> Vec<String> {
    read_tail(path)
}

fn collect_artifacts(work_dir: &Path, stdout_path: &Path) -> (Vec<Value>, Vec<Value>, Vec<Value>) {
    let mut findings = Vec::new();
    let mut traces = Vec::new();
    let mut captures = Vec::new();
    let mut parsed: Option<Value> = None;
    for candidate in [
        work_dir.join("result.json"),
        work_dir.join("session.report.json"),
    ] {
        if let Ok(metadata) = std::fs::metadata(&candidate)
            && metadata.is_file()
            && metadata.len() <= MAX_ARTIFACT_BYTES
            && let Ok(bytes) = std::fs::read(&candidate)
            && let Ok(value) = serde_json::from_slice::<Value>(&bytes)
        {
            parsed = Some(value);
            break;
        }
    }
    if parsed.is_none()
        && let Ok(metadata) = std::fs::metadata(stdout_path)
        && metadata.is_file()
        && metadata.len() <= MAX_ARTIFACT_BYTES
        && let Ok(bytes) = std::fs::read(stdout_path)
        && let Ok(value) = serde_json::from_slice::<Value>(&bytes)
    {
        parsed = Some(value);
    }
    if let Some(value) = parsed {
        for key in ["findings", "runtime_errors"] {
            if let Some(array) = value.get(key).and_then(Value::as_array) {
                for item in array.iter().take(MAX_REPORT_ITEMS) {
                    findings.push(item.clone());
                }
            }
        }
        for key in ["traces", "timeline"] {
            if let Some(array) = value.get(key).and_then(Value::as_array) {
                for item in array.iter().take(MAX_REPORT_ITEMS) {
                    traces.push(item.clone());
                }
            }
        }
        if let Some(array) = value.get("captures").and_then(Value::as_array) {
            for item in array.iter().take(MAX_REPORT_ITEMS) {
                captures.push(item.clone());
            }
        }
    }
    if captures.is_empty() {
        let captures_dir = work_dir.join("captures");
        if let Ok(entries) = std::fs::read_dir(&captures_dir) {
            let mut paths: Vec<PathBuf> = entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.is_file())
                .collect();
            paths.sort();
            for path in paths.into_iter().take(MAX_REPORT_ITEMS) {
                let bytes = std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
                let relative = path
                    .strip_prefix(work_dir)
                    .unwrap_or(&path)
                    .display()
                    .to_string();
                captures.push(serde_json::json!({"file": relative, "bytes": bytes}));
            }
        }
    }
    (findings, traces, captures)
}

fn terminate_child(child: &mut Child, pid: u32) -> (bool, bool) {
    #[cfg(windows)]
    let force_killed = Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false);
    #[cfg(not(windows))]
    let force_killed = false;
    let killed = child.kill().is_ok() || force_killed;
    let _ = child.wait();
    (killed, force_killed)
}

fn run_job(
    request: &PoolRequest,
    job: &Job,
    out_root: &Path,
    default_timeout_ms: u64,
    cancel: &CancelToken,
) -> JobReport {
    let started = Instant::now();
    let mut notes = Vec::new();
    let mut report = JobReport {
        id: job.id.clone(),
        status: "invalid".into(),
        exit_code: None,
        duration_ms: 0,
        work_dir: None,
        table_copy: None,
        table_sha256: None,
        prefs_dir: None,
        ini: None,
        log: None,
        stdout_log: None,
        stderr_log: None,
        pinmame_dir: None,
        nvram_dir: None,
        nvram_fixture: None,
        command_line: String::new(),
        stdout_tail: Vec::new(),
        stderr_tail: Vec::new(),
        log_tail: Vec::new(),
        findings: Vec::new(),
        traces: Vec::new(),
        captures: Vec::new(),
        cleanup: CleanupReport {
            process_exited: false,
            killed: false,
            force_killed: false,
        },
        notes: Vec::new(),
    };
    let work_dir = match allocate_work_dir(out_root, &job.id) {
        Ok(path) => path,
        Err(error) => {
            notes.push(format!("{error:#}"));
            report.notes = notes;
            report.duration_ms = started.elapsed().as_millis() as u64;
            return report;
        }
    };
    report.work_dir = Some(work_dir.display().to_string());
    if cancel.is_cancelled() {
        report.status = "cancelled".into();
        notes.push("cancelled before the worker was launched".into());
        report.notes = notes;
        report.duration_ms = started.elapsed().as_millis() as u64;
        return report;
    }
    let table = PathBuf::from(&job.table);
    let table_copy = match copy_table_into(&work_dir, &table, &mut notes) {
        Ok(path) => path,
        Err(error) => {
            notes.push(format!("{error:#}"));
            report.notes = notes;
            report.duration_ms = started.elapsed().as_millis() as u64;
            return report;
        }
    };
    report.table_copy = Some(table_copy.display().to_string());
    report.table_sha256 = sha256_file(&table_copy).ok();
    let prefs = work_dir.join("prefs");
    if let Err(error) = std::fs::create_dir_all(&prefs) {
        notes.push(format!(
            "cannot create private prefs {}: {error}",
            prefs.display()
        ));
        report.notes = notes;
        report.duration_ms = started.elapsed().as_millis() as u64;
        return report;
    }
    report.prefs_dir = Some(prefs.display().to_string());
    let appdata = work_dir.join("appdata");
    let _ = std::fs::create_dir_all(&appdata);
    let log = work_dir.join("vpinball.log");
    let _ = std::fs::File::create(&log);
    report.log = Some(log.display().to_string());
    let stdout_path = work_dir.join("stdout.log");
    let stderr_path = work_dir.join("stderr.log");
    report.stdout_log = Some(stdout_path.display().to_string());
    report.stderr_log = Some(stderr_path.display().to_string());
    let pinmame_source = request.pinmame_dir.as_ref().map(PathBuf::from);
    let fixture = job
        .nvram_fixture
        .as_ref()
        .or(request.nvram_fixture.as_ref());
    let fallback_rom = job
        .rom
        .as_deref()
        .or_else(|| fixture.and_then(|fixture| fixture.rom.as_deref()));
    let (pinmame, nvram, fixture_report, nvram_notes) = match prepare_nvram(
        fixture,
        fallback_rom,
        &work_dir,
        out_root,
        pinmame_source.as_deref(),
    ) {
        Ok(prepared) => prepared,
        Err(error) => {
            notes.push(format!("cannot prepare private PinMAME folder: {error:#}"));
            report.notes = notes;
            report.duration_ms = started.elapsed().as_millis() as u64;
            return report;
        }
    };
    notes.extend(nvram_notes);
    let ini = work_dir.join("VPinballX.ini");
    if let Err(error) = write_private_ini(&ini, &pinmame) {
        notes.push(format!(
            "cannot create private ini {}: {error:#}",
            ini.display()
        ));
        report.notes = notes;
        report.duration_ms = started.elapsed().as_millis() as u64;
        return report;
    }
    report.ini = Some(ini.display().to_string());
    report.pinmame_dir = Some(pinmame.display().to_string());
    report.nvram_dir = Some(nvram.display().to_string());
    report.nvram_fixture = fixture_report;
    notes.push(format!(
        "private VPinballX.ini sets [Standalone] PinMAMEPath = {}",
        pinmame.display()
    ));
    if cancel.is_cancelled() {
        report.status = "cancelled".into();
        notes.push("cancelled before the worker was launched".into());
        report.notes = notes;
        report.duration_ms = started.elapsed().as_millis() as u64;
        return report;
    }
    let exe = PathBuf::from(&job.exe);
    if !exe.is_file() {
        notes.push(format!(
            "worker executable {} does not exist",
            exe.display()
        ));
        report.notes = notes;
        report.duration_ms = started.elapsed().as_millis() as u64;
        return report;
    }
    let expanded_args = expand_placeholders(
        &job.args,
        &job.id,
        &work_dir,
        &table_copy,
        &prefs,
        &ini,
        &log,
        &pinmame,
        &nvram,
        out_root,
    );
    let mut full_args = expanded_args;
    full_args.push("-Play".into());
    full_args.push(table_copy.display().to_string());
    full_args.push("-PrefPath".into());
    full_args.push(prefs.display().to_string());
    full_args.push("-Ini".into());
    full_args.push(ini.display().to_string());
    report.command_line = format!(
        "{} {}",
        quote_arg(&exe.display().to_string()),
        full_args
            .iter()
            .map(|arg| quote_arg(arg))
            .collect::<Vec<_>>()
            .join(" ")
    );
    let stdout_file = match std::fs::File::create(&stdout_path) {
        Ok(file) => file,
        Err(error) => {
            notes.push(format!("cannot create stdout log: {error}"));
            report.notes = notes;
            report.duration_ms = started.elapsed().as_millis() as u64;
            return report;
        }
    };
    let stderr_file = match std::fs::File::create(&stderr_path) {
        Ok(file) => file,
        Err(error) => {
            notes.push(format!("cannot create stderr log: {error}"));
            report.notes = notes;
            report.duration_ms = started.elapsed().as_millis() as u64;
            return report;
        }
    };
    let mut command = Command::new(&exe);
    command
        .args(&full_args)
        .current_dir(&work_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::from(stdout_file))
        .stderr(Stdio::from(stderr_file));
    for (key, value) in &job.env {
        command.env(key, value);
    }
    command
        .env("VPX_MCP_JOB_ID", &job.id)
        .env("VPX_MCP_WORK_DIR", &work_dir)
        .env("VPX_MCP_LOG", &log)
        .env("VPX_MCP_OUT_ROOT", out_root)
        .env("VPX_MCP_TABLE_COPY", &table_copy)
        .env("VPX_NVRAM_DIR", &nvram)
        .env("VPX_PINMAME_DIR", &pinmame)
        .env("APPDATA", &appdata);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            notes.push(format!("cannot launch worker {}: {error:#}", exe.display()));
            report.notes = notes;
            report.duration_ms = started.elapsed().as_millis() as u64;
            return report;
        }
    };
    let pid = child.id();
    let timeout_ms = job
        .timeout_ms
        .or(request.timeout_ms)
        .unwrap_or(default_timeout_ms);
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let mut exit_code = None;
    loop {
        match child.try_wait() {
            Ok(Some(exit)) => {
                exit_code = exit.code();
                report.status = if exit.success() {
                    "completed"
                } else {
                    "failed"
                }
                .into();
                report.cleanup.process_exited = true;
                break;
            }
            Ok(None) => {}
            Err(error) => {
                notes.push(format!("cannot poll worker process: {error:#}"));
            }
        }
        if cancel.is_cancelled() {
            let (killed, force_killed) = terminate_child(&mut child, pid);
            report.cleanup.process_exited = true;
            report.cleanup.killed = killed;
            report.cleanup.force_killed = force_killed;
            report.status = "cancelled".into();
            notes.push("worker cancelled; process terminated".into());
            break;
        }
        if Instant::now() >= deadline {
            let (killed, force_killed) = terminate_child(&mut child, pid);
            report.cleanup.process_exited = true;
            report.cleanup.killed = killed;
            report.cleanup.force_killed = force_killed;
            report.status = "timeout".into();
            notes.push(format!(
                "worker exceeded the {timeout_ms} ms timeout; process terminated"
            ));
            break;
        }
        std::thread::sleep(Duration::from_millis(POLL_MS));
    }
    report.exit_code = exit_code;
    report.stdout_tail = read_tail(&stdout_path);
    report.stderr_tail = read_tail(&stderr_path);
    report.log_tail = read_log_tail(&log);
    let (findings, traces, captures) = collect_artifacts(&work_dir, &stdout_path);
    report.findings = findings;
    report.traces = traces;
    report.captures = captures;
    report.duration_ms = started.elapsed().as_millis() as u64;
    report.notes = notes;
    report
}

pub(crate) fn derive_cancelled(jobs: &[JobReport]) -> bool {
    jobs.iter().any(|job| job.status == "cancelled")
}

/// Builds the final combined report from completed job reports. `cancelled`
/// reflects actual job statuses only; the live token is accepted at
/// finalization so a timer that fires after all jobs complete cannot flip the
/// report or exit code.
pub(crate) fn assemble_pool_report(
    request: &PoolRequest,
    out_root: &Path,
    max_jobs: usize,
    duration_ms: u64,
    jobs: Vec<JobReport>,
    _cancel_at_finalization: &CancelToken,
) -> PoolReport {
    let jobs_completed = jobs.iter().filter(|job| job.status == "completed").count();
    let jobs_failed = jobs.len().saturating_sub(jobs_completed);
    let cancelled = derive_cancelled(&jobs);
    PoolReport {
        schema_version: SCHEMA_VERSION,
        id: request.id.clone(),
        out_root: out_root.display().to_string(),
        max_jobs,
        jobs_requested: request.jobs.len(),
        jobs_completed,
        jobs_failed,
        duration_ms,
        cancelled,
        shared_constraints: SHARED_CONSTRAINTS.to_vec(),
        jobs,
    }
}

/// Runs the pool with bounded concurrency (`max_jobs` 1-16) and no external
/// cancellation token.
pub fn run(
    request: &PoolRequest,
    out_root: &Path,
    max_jobs: usize,
) -> std::result::Result<PoolReport, PoolError> {
    run_with_cancel(request, out_root, max_jobs, &CancelToken::new())
}

/// Runs the pool with bounded concurrency and a cancellation token. Validation
/// failures and execution/output setup failures carry distinct [`PoolError`]
/// stages so callers can map them to exit codes 2 and 4 respectively.
pub fn run_with_cancel(
    request: &PoolRequest,
    out_root: &Path,
    max_jobs: usize,
    cancel: &CancelToken,
) -> std::result::Result<PoolReport, PoolError> {
    validate_request(request).map_err(PoolError::invalid_input)?;
    if !(MIN_JOBS..=MAX_JOBS).contains(&max_jobs) {
        return Err(PoolError::invalid_input(anyhow::anyhow!(
            "max_jobs must be between {MIN_JOBS} and {MAX_JOBS}"
        )));
    }
    std::fs::create_dir_all(out_root).map_err(|error| {
        PoolError::execution(anyhow::Error::new(error).context(format!(
            "Cannot create pool output root {}",
            out_root.display()
        )))
    })?;
    let out_root = dunce::canonicalize(out_root).unwrap_or_else(|_| out_root.to_path_buf());
    let started = Instant::now();
    let default_timeout = request.timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS);
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<JobReport>>> =
        Mutex::new((0..request.jobs.len()).map(|_| None).collect());
    let workers = max_jobs.min(request.jobs.len()).max(1);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::SeqCst);
                    if index >= request.jobs.len() {
                        break;
                    }
                    let report = run_job(
                        request,
                        &request.jobs[index],
                        &out_root,
                        default_timeout,
                        cancel,
                    );
                    if let Ok(mut slot) = results.lock() {
                        slot[index] = Some(report);
                    }
                }
            });
        }
    });
    let jobs: Vec<JobReport> = results
        .into_inner()
        .unwrap_or_default()
        .into_iter()
        .enumerate()
        .map(|(index, report)| {
            report.unwrap_or_else(|| JobReport {
                id: request
                    .jobs
                    .get(index)
                    .map(|job| job.id.clone())
                    .unwrap_or_default(),
                status: "invalid".into(),
                exit_code: None,
                duration_ms: 0,
                work_dir: None,
                table_copy: None,
                table_sha256: None,
                prefs_dir: None,
                ini: None,
                log: None,
                stdout_log: None,
                stderr_log: None,
                pinmame_dir: None,
                nvram_dir: None,
                nvram_fixture: None,
                command_line: String::new(),
                stdout_tail: Vec::new(),
                stderr_tail: Vec::new(),
                log_tail: Vec::new(),
                findings: Vec::new(),
                traces: Vec::new(),
                captures: Vec::new(),
                cleanup: CleanupReport {
                    process_exited: false,
                    killed: false,
                    force_killed: false,
                },
                notes: vec!["worker did not produce a report".into()],
            })
        })
        .collect();
    Ok(assemble_pool_report(
        request,
        &out_root,
        max_jobs,
        started.elapsed().as_millis() as u64,
        jobs,
        cancel,
    ))
}

fn write_fresh_output(path: &Path, text: &str) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(text.as_bytes())
}

/// Entry point for `--runtime-pool --request <pool.json> [--jobs N]`.
pub fn cli(args: Vec<OsString>) -> u8 {
    if args.len() == 1
        && args[0]
            .to_str()
            .is_some_and(|value| matches!(value, "--help" | "-h"))
    {
        println!("{}", help_text());
        return 0;
    }
    let options = match parse(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_RUNTIME_POOL_INVALID_INPUT: {error:#}");
            return 2;
        }
    };
    let bytes = match std::fs::read(&options.request) {
        Ok(bytes) if bytes.len() <= MAX_REQUEST_BYTES => bytes,
        Ok(_) => {
            eprintln!(
                "VPX_RUNTIME_POOL_INVALID_INPUT: request exceeds the {MAX_REQUEST_BYTES}-byte limit"
            );
            return 2;
        }
        Err(error) => {
            eprintln!(
                "VPX_RUNTIME_POOL_INVALID_INPUT: cannot read {}: {error}",
                options.request.display()
            );
            return 2;
        }
    };
    let mut request: PoolRequest = match serde_json::from_slice(&bytes) {
        Ok(request) => request,
        Err(error) => {
            eprintln!("VPX_RUNTIME_POOL_INVALID_INPUT: invalid request JSON: {error}");
            return 2;
        }
    };
    if let Some(timeout) = options.timeout_ms {
        request.timeout_ms = Some(timeout);
    }
    if let Err(error) = validate_request(&request) {
        eprintln!("VPX_RUNTIME_POOL_INVALID_INPUT: {error:#}");
        return 2;
    }
    if let Some(path) = &options.json
        && path.exists()
    {
        eprintln!(
            "VPX_RUNTIME_POOL_OUTPUT_ERROR: {} already exists",
            path.display()
        );
        return 4;
    }
    let out_root = options
        .out_root
        .clone()
        .or_else(|| request.out_root.as_ref().map(PathBuf::from))
        .or_else(|| {
            options
                .request
                .parent()
                .filter(|path| !path.as_os_str().is_empty())
                .map(Path::to_path_buf)
        })
        .unwrap_or_else(|| PathBuf::from("."));
    let cancel = CancelToken::new();
    let timer = options.cancel_after_ms.map(|millis| {
        let token = cancel.clone();
        let (sender, receiver) = std::sync::mpsc::channel::<()>();
        let handle = std::thread::spawn(move || {
            if matches!(
                receiver.recv_timeout(Duration::from_millis(millis)),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout)
            ) {
                token.cancel();
            }
        });
        (sender, handle)
    });
    let report = match run_with_cancel(&request, &out_root, options.jobs, &cancel) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{}: {error}", error.label());
            return error.exit_code();
        }
    };
    if let Some((sender, handle)) = timer {
        drop(sender);
        let _ = handle.join();
    }
    let text = match serde_json::to_string_pretty(&report) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("VPX_RUNTIME_POOL_OUTPUT_ERROR: {error}");
            return 4;
        }
    };
    if let Some(path) = &options.json
        && let Err(error) = write_fresh_output(path, &format!("{text}\n"))
    {
        eprintln!("VPX_RUNTIME_POOL_OUTPUT_ERROR: {error}");
        return 4;
    }
    println!("{text}");
    if report.jobs_failed == 0 && !report.cancelled {
        0
    } else {
        3
    }
}
