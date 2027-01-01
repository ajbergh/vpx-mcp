//! Small shared helpers for opt-in CLI runtime launchers.
//!
//! Working-copy preparation, bounded hashing/output writing, argument quoting
//! and process-tree termination live here so `--player-session`,
//! `--runtime-pool` and `--headless-sim` do not each carry their own copies of
//! the same safety-critical code. Nothing here is exposed as an MCP tool.
use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

/// Largest table-local sidecar copied beside a disposable working copy.
pub const MAX_SIDECAR_BYTES: u64 = 64 * 1024 * 1024;

/// Error wrapper mapped to the CLI's invalid-input prefix/exit code (`2`).
#[derive(Debug)]
pub struct InvalidInputError(pub anyhow::Error);

impl std::fmt::Display for InvalidInputError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{:#}", self.0)
    }
}

impl std::error::Error for InvalidInputError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.0.as_ref())
    }
}

pub fn invalid_input<T>(result: Result<T>) -> Result<T> {
    result.map_err(|error| anyhow::Error::new(InvalidInputError(error)))
}

pub fn invalid_error(message: impl Into<String>) -> anyhow::Error {
    anyhow::Error::new(InvalidInputError(anyhow::anyhow!(message.into())))
}

pub fn is_invalid_input(error: &anyhow::Error) -> bool {
    error.downcast_ref::<InvalidInputError>().is_some()
}

pub fn sha256_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = std::fs::File::open(path)
        .with_context(|| format!("Cannot open {} for hashing", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .with_context(|| format!("Cannot read {} for hashing", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// Creates a fresh directory under `parent` without reusing an existing one.
pub fn allocate_fresh_dir(parent: &Path, base: &str) -> Result<PathBuf> {
    std::fs::create_dir_all(parent)
        .with_context(|| format!("Cannot create directory {}", parent.display()))?;
    for attempt in 0..1000u32 {
        let name = if attempt == 0 {
            base.to_string()
        } else {
            format!("{base}-{attempt}")
        };
        let candidate = parent.join(name);
        match std::fs::create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("Cannot create {}", candidate.display()));
            }
        }
    }
    bail!(
        "Cannot allocate a fresh working folder under {}",
        parent.display()
    )
}

/// Allocates a fresh `<out_root>/<id>` directory, matching the worker pool's
/// existing per-job layout.
pub fn allocate_work_dir(out_root: &Path, id: &str) -> Result<PathBuf> {
    std::fs::create_dir_all(out_root)
        .with_context(|| format!("Cannot create output root {}", out_root.display()))?;
    let base = out_root.join(id);
    std::fs::create_dir(&base)
        .with_context(|| format!("Cannot create fresh work directory {}", base.display()))?;
    Ok(base)
}

/// A disposable table copy and the sidecars copied beside it.
pub struct CopiedTable {
    pub table: PathBuf,
    pub sidecars: Vec<(String, PathBuf)>,
}

fn is_symlink_or_reparse(metadata: &std::fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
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

/// Copies a table and its optional `.vbs`/`.ini`/`.nix`/`.directb2s` sidecars
/// into `destination_dir`. Non-regular sidecars and oversized sidecars are
/// skipped with a note; the source is only read.
pub fn copy_table_with_sidecars(
    table: &Path,
    destination_dir: &Path,
    notes: &mut Vec<String>,
) -> Result<CopiedTable> {
    let metadata = std::fs::metadata(table)
        .with_context(|| format!("table {} does not exist", table.display()))?;
    if !metadata.is_file() {
        bail!("table {} is not a regular file", table.display());
    }
    std::fs::create_dir_all(destination_dir)
        .with_context(|| format!("Cannot create {}", destination_dir.display()))?;
    let name = table
        .file_name()
        .ok_or_else(|| anyhow::anyhow!("table path has no file name"))?;
    let destination = destination_dir.join(name);
    std::fs::copy(table, &destination)
        .with_context(|| format!("Cannot copy table to {}", destination.display()))?;
    let mut sidecars = Vec::new();
    for extension in ["vbs", "ini", "nix", "directb2s"] {
        let source = table.with_extension(extension);
        if !source.is_file() {
            continue;
        }
        let metadata = match std::fs::symlink_metadata(&source) {
            Ok(metadata) => metadata,
            Err(_) => continue,
        };
        if is_symlink_or_reparse(&metadata) || !metadata.file_type().is_file() {
            notes.push(format!(
                "table sidecar {} is not a regular file and was not copied",
                source.display()
            ));
            continue;
        }
        if metadata.len() > MAX_SIDECAR_BYTES {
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
        sidecars.push((extension.to_string(), sidecar_destination));
    }
    Ok(CopiedTable {
        table: destination,
        sidecars,
    })
}

/// Writes a minimal isolated `VPinballX.ini` pointing PinMAME at a private
/// folder. `/` and `\` in the path are kept as supplied; line breaks are
/// refused so the generated ini stays valid.
pub fn write_private_ini(path: &Path, pinmame: &Path) -> Result<()> {
    let pinmame_text = pinmame.display().to_string();
    if pinmame_text.contains(['\r', '\n']) {
        bail!("private PinMAME path contains a line break and cannot be written to VPinballX.ini");
    }
    let content = format!("[Player]\r\n[Standalone]\r\nPinMAMEPath = {pinmame_text}\r\n");
    std::fs::write(path, content)
        .with_context(|| format!("Cannot create private ini {}", path.display()))
}

pub fn quote_arg(value: &str) -> String {
    if value.is_empty() || value.chars().any(char::is_whitespace) || value.contains('"') {
        format!("\"{}\"", value.replace('"', "\\\""))
    } else {
        value.to_string()
    }
}

pub fn command_line(exe: &Path, args: &[String]) -> String {
    let mut parts = vec![quote_arg(&exe.display().to_string())];
    parts.extend(args.iter().map(|arg| quote_arg(arg)));
    parts.join(" ")
}

/// Writes a fresh file without clobbering an existing one.
pub fn write_fresh_output(path: &Path, text: &str) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(text.as_bytes())
}

/// Writes fresh bytes without clobbering an existing file.
pub fn write_fresh_bytes(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(bytes)
}

pub struct TerminateOutcome {
    pub killed: bool,
    pub force_killed: bool,
    pub exit_code: Option<i32>,
}

/// Terminates a child and its descendants, then reaps the direct child.
///
/// On Windows `taskkill /T /F /PID` kills a `.cmd`/wrapper process tree. On
/// Unix the caller should place the child in its own process group at spawn
/// time (`CommandExt::process_group(0)`); the group is killed first and the
/// direct child is killed as a fallback.
pub fn terminate_child(child: &mut Child, pid: u32) -> TerminateOutcome {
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
    let mut killed = false;
    #[cfg(unix)]
    {
        unsafe extern "C" {
            fn killpg(pgrp: i32, sig: i32) -> i32;
        }
        if let Ok(pgid) = i32::try_from(pid)
            && unsafe { killpg(pgid, 9) } == 0
        {
            killed = true;
        }
    }
    if child.kill().is_ok() {
        killed = true;
    }
    let exit_code = child.wait().ok().and_then(|status| status.code());
    TerminateOutcome {
        killed: killed || force_killed,
        force_killed,
        exit_code,
    }
}
