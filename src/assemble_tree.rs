//! Safe CLI assembly of an extracted tree into a new table.
//!
//! Validates the tree with the same bounded validator as `--assemble-validate`
//! and `asm --dry-run`, assembles through the embedded VPXTool in a private
//! staging directory, verifies the resulting MAC and structured table fields,
//! optionally compares the candidate with an original table, optionally keeps
//! a labelled copy of an existing destination, and publishes atomically.
//! The extracted tree and any source table are never modified.

use crate::{
    apply_plan, assemble_validation,
    backend::{Backend, Operation},
    change_plan::Fingerprint,
    cli_path, project, roundtrip, structured_table,
};
use anyhow::{Context, Result, bail};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

pub const SCHEMA_VERSION: u32 = 1;

struct Options {
    tree: PathBuf,
    output: PathBuf,
    force: bool,
    backup: bool,
    verify_roundtrip: bool,
    original: Option<PathBuf>,
    allow_warnings: bool,
    json: bool,
}

#[derive(Debug, Serialize)]
struct ValidationSummary {
    errors: usize,
    warnings: usize,
    info: usize,
    other: usize,
    findings_total: usize,
    findings_truncated: usize,
    allow_warnings: bool,
    blocked: bool,
    policy: String,
}

#[derive(Debug, Serialize)]
struct BackupRecord {
    label: String,
    destination_existed: bool,
    backup_path: Option<String>,
    backup_sha256: Option<String>,
    backup_size: Option<u64>,
}

#[derive(Debug, Serialize)]
struct AssembleTreeReport {
    schema_version: u32,
    status: String,
    exit_code: u8,
    tree: String,
    output: String,
    output_sha256: Option<String>,
    output_size: Option<u64>,
    validation: Option<assemble_validation::Report>,
    validation_summary: ValidationSummary,
    table_verification: Option<structured_table::VerifyReport>,
    roundtrip: Option<roundtrip::RoundtripReport>,
    backup: Option<BackupRecord>,
    tree_unchanged: bool,
    tree_sha256: Option<String>,
    source_table_modified: bool,
    runtime_tested: bool,
    notes: Vec<String>,
}

fn parse(args: Vec<OsString>) -> Result<Options> {
    let mut tree = None;
    let mut output = None;
    let mut force = false;
    let mut backup = false;
    let mut verify_roundtrip = false;
    let mut original = None;
    let mut allow_warnings = false;
    let mut json = false;
    let mut options_ended = false;
    let mut iter = args.into_iter();
    while let Some(value) = iter.next() {
        let text = value
            .into_string()
            .map_err(|_| anyhow::anyhow!("arguments must be Unicode"))?;
        if options_ended {
            if tree.is_none() {
                tree = Some(PathBuf::from(text));
            } else if output.is_none() {
                output = Some(PathBuf::from(text));
            } else {
                bail!("--assemble-tree accepts exactly <tree> and <out.vpx>");
            }
            continue;
        }
        match text.as_str() {
            "--" => options_ended = true,
            "--force" => force = true,
            "--backup" => backup = true,
            "--verify-roundtrip" => verify_roundtrip = true,
            "--allow-warnings" => allow_warnings = true,
            "--json" => json = true,
            "--original" => {
                let value = iter
                    .next()
                    .and_then(|value| value.into_string().ok())
                    .ok_or_else(|| anyhow::anyhow!("--original requires a table path"))?;
                if original.replace(PathBuf::from(value)).is_some() {
                    bail!("--original may be supplied once");
                }
            }
            other if other.starts_with('-') => bail!("unknown option {other}"),
            other => {
                if tree.is_none() {
                    tree = Some(PathBuf::from(other));
                } else if output.is_none() {
                    output = Some(PathBuf::from(other));
                } else {
                    bail!("--assemble-tree accepts exactly <tree> and <out.vpx>");
                }
            }
        }
    }
    let tree = tree.ok_or_else(|| anyhow::anyhow!("an extracted tree path is required"))?;
    let output = output.ok_or_else(|| anyhow::anyhow!("an output .vpx path is required"))?;
    if original.is_some() && !verify_roundtrip {
        bail!("--original requires --verify-roundtrip");
    }
    Ok(Options {
        tree,
        output,
        force,
        backup,
        verify_roundtrip,
        original,
        allow_warnings,
        json,
    })
}

fn is_reparse(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        let _ = metadata;
        false
    }
}

fn resolve_output(raw: &Path) -> Result<(PathBuf, PathBuf)> {
    let absolute = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        std::env::current_dir()
            .context("Cannot resolve the current directory")?
            .join(raw)
    };
    let file_name = absolute
        .file_name()
        .and_then(|name| name.to_str())
        .context("Output must name a .vpx file")?
        .to_string();
    apply_plan::validate_output_name(&file_name)?;
    let parent = absolute
        .parent()
        .context("Output path has no parent directory")?;
    if !parent.is_dir() {
        bail!(
            "Output directory {} does not exist or is not a directory",
            parent.display()
        );
    }
    let parent = dunce::canonicalize(parent).context("Cannot resolve output directory")?;
    let target = parent.join(&file_name);
    if let Ok(metadata) = fs::symlink_metadata(&target) {
        if metadata.file_type().is_symlink() || is_reparse(&metadata) {
            bail!(
                "Output destination must not be a symbolic link or reparse point: {}",
                target.display()
            );
        }
        if metadata.is_dir() {
            bail!("Output destination is a directory: {}", target.display());
        }
    }
    Ok((target, parent))
}

fn validation_summary(
    report: &assemble_validation::Report,
    allow_warnings: bool,
) -> ValidationSummary {
    let mut errors = 0usize;
    let mut warnings = 0usize;
    let mut info = 0usize;
    let mut other = 0usize;
    for finding in &report.findings {
        match finding.severity.as_str() {
            "error" => errors += 1,
            "warning" => warnings += 1,
            "info" => info += 1,
            _ => other += 1,
        }
    }
    let hidden =
        report.counts.findings_truncated > 0 || report.counts.findings > report.findings.len();
    let blocked = errors > 0 || hidden || (!allow_warnings && report.counts.findings > 0);
    ValidationSummary {
        errors,
        warnings,
        info,
        other,
        findings_total: report.counts.findings,
        findings_truncated: report.counts.findings_truncated,
        allow_warnings,
        blocked,
        policy: "errors always block; warning/info findings block unless --allow-warnings; truncated finding lists always block".into(),
    }
}

fn block_reason(
    report: &assemble_validation::Report,
    summary: &ValidationSummary,
) -> Option<String> {
    if !summary.blocked {
        return None;
    }
    let mut reason = format!(
        "Extracted tree validation blocked assembly: {} error(s), {} warning(s), {} info and {} other finding(s)",
        summary.errors, summary.warnings, summary.info, summary.other
    );
    if summary.findings_truncated > 0 || summary.findings_total > report.findings.len() {
        reason.push_str("; findings were truncated, so hidden errors cannot be excluded");
    }
    if summary.errors == 0 && summary.findings_total > 0 && !summary.allow_warnings {
        reason.push_str(
            "; pass --allow-warnings to permit warning/info findings (errors are never allowed)",
        );
    }
    if let Some(finding) = report.findings.first() {
        reason.push_str(&format!(
            "; first finding: [{}] {} in {}: {}",
            finding.severity,
            finding.code,
            finding.file.as_deref().unwrap_or("tree"),
            finding.message
        ));
    }
    Some(reason)
}

fn print_report(report: &AssembleTreeReport, json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(report)?);
        return Ok(());
    }
    println!(
        "assemble-tree: {} (exit {})",
        report.status, report.exit_code
    );
    println!("tree: {}", report.tree);
    println!("output: {}", report.output);
    match (&report.output_sha256, report.output_size) {
        (Some(sha), Some(size)) => println!("output: {size} bytes sha256={sha}"),
        _ => {}
    }
    let summary = &report.validation_summary;
    println!(
        "validation: errors={} warnings={} info={} other={} total={} blocked={}",
        summary.errors,
        summary.warnings,
        summary.info,
        summary.other,
        summary.findings_total,
        summary.blocked
    );
    if let Some(verification) = &report.table_verification {
        println!(
            "verification: valid={} mac_state={}",
            verification.valid, verification.mac_state
        );
    }
    if let Some(roundtrip) = &report.roundtrip {
        println!(
            "roundtrip: stream_equivalent={} exact_file_match={}",
            roundtrip.stream_equivalent, roundtrip.exact_file_match
        );
    }
    if let Some(backup) = &report.backup {
        println!(
            "backup: destination_existed={} path={}",
            backup.destination_existed,
            backup.backup_path.as_deref().unwrap_or("none")
        );
    }
    for note in &report.notes {
        println!("note: {note}");
    }
    Ok(())
}

fn copy_candidate_to_target(
    candidate: &Path,
    parent: &Path,
    target: &Path,
    expected: &Fingerprint,
    overwrite: bool,
) -> Result<()> {
    let metadata =
        fs::symlink_metadata(candidate).context("Assembled staging candidate is missing")?;
    if !metadata.is_file() || metadata.file_type().is_symlink() || is_reparse(&metadata) {
        bail!("Assembled staging candidate must be a regular file without links");
    }
    let mut input = File::open(candidate).context("Assembled staging candidate is unreadable")?;
    let mut temporary = tempfile::Builder::new()
        .prefix(".vpx-assemble-publish-")
        .tempfile_in(parent)
        .context("Cannot create publication stage beside the output")?;
    let mut digest = Sha256::new();
    let mut bytes = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let count = input.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        temporary.as_file_mut().write_all(&buffer[..count])?;
        digest.update(&buffer[..count]);
        bytes = bytes
            .checked_add(count as u64)
            .context("Assembled output size overflow")?;
        if bytes > expected.bytes {
            bail!("Assembled staging candidate changed before publication");
        }
    }
    let sha256 = format!("{:x}", digest.finalize());
    if bytes != expected.bytes || sha256 != expected.sha256 {
        bail!("Assembled staging candidate changed before publication");
    }
    temporary.as_file().sync_all()?;
    if overwrite {
        temporary.persist(target).map_err(|error| error.error)?;
    } else {
        temporary
            .persist_noclobber(target)
            .map_err(|error| error.error)
            .context("Cannot publish assembled table without overwrite")?;
    }
    Ok(())
}

fn labelled_backup(target: &Path, parent: &Path) -> Result<BackupRecord> {
    let existing = crate::change_plan::fingerprint(target)?;
    let stem = target
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("table");
    let directory = parent.join("labelled-backups");
    fs::create_dir_all(&directory).with_context(|| {
        format!(
            "Cannot create labelled backup directory {}",
            directory.display()
        )
    })?;
    let name = format!("{stem}-pre-assemble-tree-{}.vpx", &existing.sha256[..12]);
    let backup_path = directory.join(&name);
    if fs::symlink_metadata(&backup_path).is_ok() {
        bail!("Labelled backup {} already exists", backup_path.display());
    }
    fs::copy(target, &backup_path).with_context(|| {
        format!(
            "Cannot copy existing destination {} to {}",
            target.display(),
            backup_path.display()
        )
    })?;
    let copied = crate::change_plan::fingerprint(&backup_path)?;
    if copied.sha256 != existing.sha256 || copied.bytes != existing.bytes {
        let _ = fs::remove_file(&backup_path);
        bail!("Labelled backup copy does not match the existing destination");
    }
    Ok(BackupRecord {
        label: "pre-assemble-tree".into(),
        destination_existed: true,
        backup_path: Some(backup_path.to_string_lossy().replace('\\', "/")),
        backup_sha256: Some(copied.sha256),
        backup_size: Some(copied.bytes),
    })
}

fn fail(code: u8, prefix: &str, message: impl std::fmt::Display) -> u8 {
    eprintln!("{prefix}: {message}");
    code
}

/// Entry point for `vpx-mcp --assemble-tree <tree> <out.vpx> [--force]
/// [--backup] [--verify-roundtrip [--original <table.vpx>]] [--allow-warnings]
/// [--json]`.
pub fn cli(args: Vec<OsString>) -> u8 {
    let options = match parse(args) {
        Ok(options) => options,
        Err(error) => return fail(2, "VPX_ASSEMBLE_TREE_INVALID_INPUT", error),
    };
    let tree = match cli_path::resolve_existing(&options.tree, "extracted tree") {
        Ok(tree) => tree,
        Err(error) => return fail(2, "VPX_ASSEMBLE_TREE_INVALID_INPUT", format!("{error:#}")),
    };
    if !tree.is_dir() {
        return fail(
            2,
            "VPX_ASSEMBLE_TREE_INVALID_INPUT",
            format!("{} is not a directory", tree.display()),
        );
    }
    let (target, parent) = match resolve_output(&options.output) {
        Ok(resolved) => resolved,
        Err(error) => return fail(2, "VPX_ASSEMBLE_TREE_INVALID_INPUT", format!("{error:#}")),
    };
    let output_name = target
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("output.vpx")
        .to_string();

    let original = if options.verify_roundtrip {
        match &options.original {
            Some(path) => match cli_path::resolve_table_file(path) {
                Ok(path) => Some(path),
                Err(error) => {
                    return fail(2, "VPX_ASSEMBLE_TREE_INVALID_INPUT", format!("{error:#}"));
                }
            },
            None if target.is_file() => Some(target.clone()),
            None => {
                return fail(
                    2,
                    "VPX_ASSEMBLE_TREE_INVALID_INPUT",
                    "--verify-roundtrip needs --original <table.vpx> when the output does not already exist",
                );
            }
        }
    } else {
        None
    };

    let tree_before = match project::directory_summary(&tree) {
        Ok(summary) => summary,
        Err(error) => return fail(4, "VPX_ASSEMBLE_TREE_EXECUTION_ERROR", format!("{error:#}")),
    };
    let validation = match assemble_validation::validate_directory(&tree) {
        Ok(report) => report,
        Err(error) => return fail(4, "VPX_ASSEMBLE_TREE_EXECUTION_ERROR", format!("{error:#}")),
    };
    let tree_after_validation = match project::directory_summary(&tree) {
        Ok(summary) => summary,
        Err(error) => return fail(4, "VPX_ASSEMBLE_TREE_EXECUTION_ERROR", format!("{error:#}")),
    };
    if tree_after_validation != tree_before {
        return fail(
            4,
            "VPX_ASSEMBLE_TREE_EXECUTION_ERROR",
            "Source tree changed during validation; refusing assembly",
        );
    }
    let summary = validation_summary(&validation, options.allow_warnings);
    let blocked_reason = block_reason(&validation, &summary);
    if let Some(reason) = &blocked_reason {
        let report = AssembleTreeReport {
            schema_version: SCHEMA_VERSION,
            status: "blocked".into(),
            exit_code: 3,
            tree: tree.to_string_lossy().replace('\\', "/"),
            output: target.to_string_lossy().replace('\\', "/"),
            output_sha256: None,
            output_size: None,
            validation: Some(validation),
            validation_summary: summary,
            table_verification: None,
            roundtrip: None,
            backup: None,
            tree_unchanged: true,
            tree_sha256: Some(tree_before.sha256.clone()),
            source_table_modified: false,
            runtime_tested: false,
            notes: vec![reason.clone()],
        };
        if let Err(error) = print_report(&report, options.json) {
            return fail(4, "VPX_ASSEMBLE_TREE_OUTPUT_ERROR", error);
        }
        return 3;
    }

    let destination_exists = match fs::symlink_metadata(&target) {
        Ok(_) => true,
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => {
            return fail(4, "VPX_ASSEMBLE_TREE_EXECUTION_ERROR", error);
        }
    };
    if destination_exists && !options.force {
        return fail(
            2,
            "VPX_ASSEMBLE_TREE_INVALID_INPUT",
            format!(
                "Output {} already exists; pass --force (and optionally --backup) to overwrite it",
                target.display()
            ),
        );
    }

    let staging = match tempfile::Builder::new()
        .prefix(".vpx-assemble-tree-")
        .tempdir_in(&parent)
    {
        Ok(dir) => dir,
        Err(error) => {
            return fail(4, "VPX_ASSEMBLE_TREE_EXECUTION_ERROR", format!("{error:#}"));
        }
    };
    let candidate = staging.path().join("candidate.vpx");
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => return fail(4, "VPX_ASSEMBLE_TREE_EXECUTION_ERROR", error),
    };
    let assembled = match Backend::new().and_then(|backend| {
        runtime.block_on(backend.run(Operation::Assemble, &[tree.clone(), candidate.clone()]))
    }) {
        Ok(report) => report,
        Err(error) => return fail(4, "VPX_ASSEMBLE_TREE_EXECUTION_ERROR", format!("{error:#}")),
    };
    if !assembled.exit_success || assembled.truncated {
        return fail(
            4,
            "VPX_ASSEMBLE_TREE_EXECUTION_ERROR",
            format!(
                "VPXTool assemble failed or returned truncated output (exit code {:?}): {}",
                assembled.exit_code,
                assembled.stderr.trim()
            ),
        );
    }

    let fingerprint = match crate::change_plan::fingerprint(&candidate) {
        Ok(fingerprint) => fingerprint,
        Err(error) => return fail(4, "VPX_ASSEMBLE_TREE_EXECUTION_ERROR", format!("{error:#}")),
    };
    if let Err(error) = apply_plan::require_mac(&candidate) {
        return fail(4, "VPX_ASSEMBLE_TREE_EXECUTION_ERROR", format!("{error:#}"));
    }
    let verification = match structured_table::verify(&candidate, &output_name) {
        Ok(verification) => verification,
        Err(error) => return fail(4, "VPX_ASSEMBLE_TREE_EXECUTION_ERROR", format!("{error:#}")),
    };
    if !verification.valid || verification.mac_state != "valid" {
        return fail(
            4,
            "VPX_ASSEMBLE_TREE_EXECUTION_ERROR",
            "Assembled candidate failed structured MAC verification",
        );
    }
    let tree_after = match project::directory_summary(&tree) {
        Ok(summary) => summary,
        Err(error) => return fail(4, "VPX_ASSEMBLE_TREE_EXECUTION_ERROR", format!("{error:#}")),
    };
    if tree_after != tree_before {
        return fail(
            4,
            "VPX_ASSEMBLE_TREE_EXECUTION_ERROR",
            "Source tree changed during assembly; refusing publication",
        );
    }

    let roundtrip_report = if let Some(original) = &original {
        let comparison = match roundtrip::compare(original, &candidate) {
            Ok(report) => report,
            Err(error) => {
                return fail(4, "VPX_ASSEMBLE_TREE_EXECUTION_ERROR", format!("{error:#}"));
            }
        };
        if !comparison.stream_equivalent {
            let report = AssembleTreeReport {
                schema_version: SCHEMA_VERSION,
                status: "roundtrip_mismatch".into(),
                exit_code: 3,
                tree: tree.to_string_lossy().replace('\\', "/"),
                output: target.to_string_lossy().replace('\\', "/"),
                output_sha256: None,
                output_size: None,
                validation: Some(validation),
                validation_summary: summary,
                table_verification: Some(verification),
                roundtrip: Some(comparison),
                backup: None,
                tree_unchanged: true,
                tree_sha256: Some(tree_before.sha256.clone()),
                source_table_modified: false,
                runtime_tested: false,
                notes: vec![
                    "Assembled candidate is not stream-equivalent to the original; nothing was published.".into(),
                ],
            };
            if let Err(error) = print_report(&report, options.json) {
                return fail(4, "VPX_ASSEMBLE_TREE_OUTPUT_ERROR", error);
            }
            return 3;
        }
        Some(comparison)
    } else {
        None
    };

    let backup = if options.backup && destination_exists {
        match labelled_backup(&target, &parent) {
            Ok(record) => Some(record),
            Err(error) => {
                return fail(4, "VPX_ASSEMBLE_TREE_EXECUTION_ERROR", format!("{error:#}"));
            }
        }
    } else if options.backup {
        Some(BackupRecord {
            label: "pre-assemble-tree".into(),
            destination_existed: false,
            backup_path: None,
            backup_sha256: None,
            backup_size: None,
        })
    } else {
        None
    };

    if let Err(error) = copy_candidate_to_target(
        &candidate,
        &parent,
        &target,
        &fingerprint,
        destination_exists,
    ) {
        return fail(4, "VPX_ASSEMBLE_TREE_EXECUTION_ERROR", format!("{error:#}"));
    }

    let mut notes = vec![
        "No source table or extracted tree files were modified.".into(),
        "Structure and MAC verification passed; gameplay/runtime behavior was not tested.".into(),
    ];
    if destination_exists {
        notes.push("Existing destination was replaced atomically after verification.".into());
        if options.backup {
            notes.push("Labelled backup of the previous destination was kept.".into());
        } else {
            notes.push("No backup of the previous destination was requested.".into());
        }
    }
    if original.is_some() {
        notes.push("Round-trip stream comparison matched the original table.".into());
    }
    let report = AssembleTreeReport {
        schema_version: SCHEMA_VERSION,
        status: "assembled".into(),
        exit_code: 0,
        tree: tree.to_string_lossy().replace('\\', "/"),
        output: target.to_string_lossy().replace('\\', "/"),
        output_sha256: Some(fingerprint.sha256.clone()),
        output_size: Some(fingerprint.bytes),
        validation: Some(validation),
        validation_summary: summary,
        table_verification: Some(verification),
        roundtrip: roundtrip_report,
        backup,
        tree_unchanged: true,
        tree_sha256: Some(tree_before.sha256.clone()),
        source_table_modified: false,
        runtime_tested: false,
        notes,
    };
    if let Err(error) = print_report(&report, options.json) {
        return fail(4, "VPX_ASSEMBLE_TREE_OUTPUT_ERROR", error);
    }
    0
}
