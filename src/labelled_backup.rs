//! Labelled backup of a table before a conversion (C9).
//!
//! Copies the table into `VPX_OUTPUT_ROOT/labelled-backups/` under a name
//! derived from the label and the source SHA-256, refuses to clobber, and
//! records both digests. The tables root is only read. This is the on-demand
//! backup the reviewed write path does not offer for a conversion done outside
//! the plan machinery.
use crate::change_plan::fingerprint;
use crate::workspace::Workspace;
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The label is bounded and must name something.
const MAX_LABEL: usize = 120;
/// Directory below `VPX_OUTPUT_ROOT` that holds labelled backups.
const DIRECTORY: &str = "labelled-backups";

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct LabelledBackup {
    pub schema_version: u32,
    /// The human label recorded with the backup.
    pub label: String,
    /// Table path relative to the tables root.
    pub source_path: String,
    /// SHA-256 of the table when it was copied, lowercase hex.
    pub source_sha256: String,
    /// Backup file name below `VPX_OUTPUT_ROOT/labelled-backups`.
    pub backup_file: String,
    /// SHA-256 of the backup copy; equals `source_sha256` for a good copy.
    pub backup_sha256: String,
    /// SHA-256 of the record file itself.
    pub record_sha256: String,
    pub bytes: u64,
    pub created_at_unix_seconds: u64,
}

/// Turns a label into a file-name-safe slug.
fn slug(label: &str) -> String {
    let mut slug = String::new();
    let mut last_dash = true;
    for ch in label.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash {
            slug.push('-');
            last_dash = true;
        }
        if slug.len() >= 24 {
            break;
        }
    }
    let slug = slug.trim_matches('-').to_string();
    if slug.is_empty() {
        "backup".to_string()
    } else {
        slug
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default()
}

/// Copies one table into the labelled backup area and returns its record.
pub fn create(root: &Path, relative: &str, label: &str) -> Result<LabelledBackup> {
    let label = label.trim();
    if label.is_empty() || label.len() > MAX_LABEL || label.contains(['\r', '\n']) {
        bail!("label must contain 1–{MAX_LABEL} bytes on a single line");
    }
    let workspace = Workspace::new(root)?;
    let source = workspace.resolve(relative)?;
    let output = crate::source_write::output_root(root)?;
    let directory = output.join(DIRECTORY);
    std::fs::create_dir_all(&directory)
        .with_context(|| format!("Cannot create {}", directory.display()))?;
    let source_fingerprint = fingerprint(&source)?;
    let stem = format!("{}-{}", slug(label), &source_fingerprint.sha256[..12]);
    let backup = directory.join(format!("{stem}.vpx"));
    if backup.exists() {
        bail!("{} already exists", backup.display());
    }
    let bytes = std::fs::copy(&source, &backup)
        .with_context(|| format!("Cannot copy {} to {}", source.display(), backup.display()))?;
    let backup_fingerprint = fingerprint(&backup)?;
    if backup_fingerprint.sha256 != source_fingerprint.sha256 {
        let _ = std::fs::remove_file(&backup);
        bail!("backup copy does not match the table; nothing was kept");
    }
    let mut record = LabelledBackup {
        schema_version: 1,
        label: label.to_string(),
        source_path: relative.to_string(),
        source_sha256: source_fingerprint.sha256.clone(),
        backup_file: format!("{DIRECTORY}/{stem}.vpx"),
        backup_sha256: backup_fingerprint.sha256,
        record_sha256: String::new(),
        bytes,
        created_at_unix_seconds: now_seconds(),
    };
    let mut text = serde_json::to_string_pretty(&record)?;
    record.record_sha256 = sha256_hex(text.as_bytes());
    text = serde_json::to_string_pretty(&record)?;
    let record_path = directory.join(format!("{stem}.json"));
    if record_path.exists() {
        let _ = std::fs::remove_file(&backup);
        bail!("{} already exists", record_path.display());
    }
    std::fs::write(&record_path, format!("{text}\n"))?;
    Ok(record)
}

/// Where a labelled backup file lives, for a later restore.
///
/// Restoring a labelled backup is a verified copy of this file back over the
/// table; the record carries both digests so the copy can be checked.
#[allow(dead_code)]
pub fn resolve_file(root: &Path, record: &LabelledBackup) -> Result<PathBuf> {
    let output = crate::source_write::output_root(root)?;
    let directory = output.join(DIRECTORY);
    let name = record
        .backup_file
        .strip_prefix(&format!("{DIRECTORY}/"))
        .context("Backup file is outside the labelled backup directory")?;
    if name.contains(['/', '\\', ':', '*', '?']) {
        bail!("Invalid backup file name");
    }
    Ok(directory.join(name))
}

/// Entry point for `--backup-create <table.vpx> --label <text> [--json <fresh file>]`.
///
/// The table path is resolved against `VPX_TABLES_ROOT` when it is set, and
/// against the table's own directory otherwise. `VPX_OUTPUT_ROOT` must be set.
pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    let options = match parse(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_BACKUP_CREATE_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let table = match std::path::Path::new(&options.table).canonicalize() {
        Ok(table) => table,
        Err(error) => {
            eprintln!(
                "VPX_BACKUP_CREATE_INVALID_INPUT: cannot resolve {}: {error}",
                options.table
            );
            return 2;
        }
    };
    let (root, relative) = match std::env::var_os("VPX_TABLES_ROOT") {
        Some(root) => {
            let root = PathBuf::from(root);
            let canonical = root.canonicalize().unwrap_or_else(|_| root.clone());
            match table.strip_prefix(&canonical) {
                Ok(relative) => (root, relative.to_string_lossy().replace('\\', "/")),
                Err(_) => {
                    eprintln!(
                        "VPX_BACKUP_CREATE_INVALID_INPUT: {} is not below VPX_TABLES_ROOT",
                        table.display()
                    );
                    return 2;
                }
            }
        }
        None => {
            let parent = table
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("."));
            let name = table
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            (parent, name)
        }
    };
    let backup = match create(&root, &relative, &options.label) {
        Ok(backup) => backup,
        Err(error) => {
            eprintln!("VPX_BACKUP_CREATE_EXECUTION_ERROR: {error:#}");
            return 4;
        }
    };
    let text = match serde_json::to_string_pretty(&backup) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("VPX_BACKUP_CREATE_OUTPUT_ERROR: {error}");
            return 4;
        }
    };
    if let Some(path) = &options.json {
        if path.exists() {
            eprintln!(
                "VPX_BACKUP_CREATE_OUTPUT_ERROR: {} already exists",
                path.display()
            );
            return 4;
        }
        if let Err(error) = std::fs::write(path, format!("{text}\n")) {
            eprintln!("VPX_BACKUP_CREATE_OUTPUT_ERROR: {error}");
            return 4;
        }
    }
    println!("{text}");
    0
}

struct Options {
    table: String,
    label: String,
    json: Option<PathBuf>,
}

fn parse(args: Vec<std::ffi::OsString>) -> Result<Options> {
    let mut args = args.into_iter();
    let mut table = None;
    let mut label = None;
    let mut json = None;
    while let Some(value) = args.next() {
        let text = value
            .into_string()
            .map_err(|_| anyhow::anyhow!("arguments must be Unicode"))?;
        let mut next = |argument: &str| -> Result<String> {
            args.next()
                .and_then(|value| value.into_string().ok())
                .ok_or_else(|| anyhow::anyhow!("{argument} requires a value"))
        };
        match text.as_str() {
            "--label" => {
                if label.replace(next("--label")?).is_some() {
                    anyhow::bail!("--label may be supplied once");
                }
            }
            "--json" => {
                if json.replace(PathBuf::from(next("--json")?)).is_some() {
                    anyhow::bail!("--json may be supplied once");
                }
            }
            other if other.starts_with("--") => anyhow::bail!("unknown option {other}"),
            other => {
                if table.replace(other.to_string()).is_some() {
                    anyhow::bail!("exactly one table path is accepted");
                }
            }
        }
    }
    Ok(Options {
        table: table.ok_or_else(|| anyhow::anyhow!("a table path is required"))?,
        label: label.ok_or_else(|| anyhow::anyhow!("--label is required"))?,
        json,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_becomes_a_bounded_slug() {
        assert_eq!(
            slug("pre-conversion (SAM acd_170h)"),
            "pre-conversion-sam-acd-1"
        );
        assert_eq!(slug("!!!"), "backup");
        assert!(slug(&"x".repeat(200)).len() <= 24);
    }

    #[test]
    fn a_backup_copy_is_byte_identical_and_never_clobbers() -> Result<()> {
        let tables = tempfile::tempdir()?;
        let output = tempfile::tempdir()?;
        let table = tables.path().join("Table.vpx");
        vpin::vpx::new_minimal_vpx(&table)?;
        let before = std::fs::read(&table)?;
        // The output root is read from the environment by the production path.
        unsafe { std::env::set_var("VPX_OUTPUT_ROOT", output.path()) };
        let record = create(tables.path(), "Table.vpx", "pre-conversion (SAM acd_170h)")?;
        assert_eq!(record.source_path, "Table.vpx");
        assert_eq!(record.backup_sha256, record.source_sha256);
        assert!(record.backup_file.starts_with("labelled-backups/"));
        let copy = resolve_file(tables.path(), &record)?;
        assert_eq!(std::fs::read(&copy)?, before);
        assert!(create(tables.path(), "Table.vpx", "pre-conversion (SAM acd_170h)").is_err());
        assert_eq!(std::fs::read(&table)?, before, "the table is only read");
        unsafe { std::env::remove_var("VPX_OUTPUT_ROOT") };
        Ok(())
    }
}
