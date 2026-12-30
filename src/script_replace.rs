//! CLI for whole-script replacement from a script file (C6 of the conversion
//! workflow).
//!
//! `plan` prints a reviewed manifest; `apply` consumes it through the same
//! gates as the MCP source-write path: `VPX_ENABLE_MCP_WRITES=1` paired with
//! `VPX_ENABLE_SOURCE_WRITES=1`, explicit `--approve`, a retained backup and
//! the plan's SHA-256 bindings.
use crate::{
    change_plan::{self, FileEdit, Fingerprint, Plan},
    sidecar_script::{self, SidecarScript},
    source_write,
    transaction::ReviewedPlan,
};
use anyhow::{Context, Result, bail};
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Serialize)]
pub struct Applied {
    pub schema_version: u32,
    pub operation: String,
    pub plan_id: String,
    pub source_path: String,
    pub original: Fingerprint,
    pub updated: Fingerprint,
    pub backup_directory: String,
    pub script_sha256: String,
    pub source_replaced: bool,
    pub runtime_tested: bool,
    /// A sidecar `<table>.vbs` that remains beside the table and overrides
    /// the embedded script in Visual Pinball.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidecar_script: Option<SidecarScript>,
}

/// Entry point for `--script-replace plan|apply …`.
pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    let mode = match args.first().and_then(|value| value.to_str()) {
        Some("plan") => "plan",
        Some("apply") => "apply",
        _ => {
            eprintln!("VPX_SCRIPT_REPLACE_INVALID_INPUT: first argument must be `plan` or `apply`");
            return 2;
        }
    };
    let rest: Vec<std::ffi::OsString> = args.into_iter().skip(1).collect();
    let outcome = if mode == "plan" {
        plan_cli(rest)
    } else {
        apply_cli(rest)
    };
    match outcome {
        Ok(code) => code,
        Err(error) => {
            eprintln!("VPX_SCRIPT_REPLACE_INVALID_INPUT: {error:#}");
            2
        }
    }
}

/// The tables root and the table path relative to it. `VPX_TABLES_ROOT` wins;
/// without it the table's own directory is the root.
pub(crate) fn root_and_relative(table: &Path) -> Result<(PathBuf, String)> {
    match std::env::var_os("VPX_TABLES_ROOT") {
        Some(root) => {
            let root = PathBuf::from(root);
            let canonical = dunce::canonicalize(&root).unwrap_or_else(|_| root.clone());
            let canonical_table =
                dunce::canonicalize(table).unwrap_or_else(|_| table.to_path_buf());
            let relative = canonical_table
                .strip_prefix(&canonical)
                .map_err(|_| anyhow::anyhow!("{} is not below VPX_TABLES_ROOT", table.display()))?;
            Ok((canonical, relative.to_string_lossy().replace('\\', "/")))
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
            Ok((parent, name))
        }
    }
}

struct PlanOptions {
    table: PathBuf,
    script_file: String,
    expected_script_sha256: Option<String>,
    expected_new_sha256: Option<String>,
    simplify_whitespace: bool,
    json: Option<PathBuf>,
}

fn plan_cli(args: Vec<std::ffi::OsString>) -> Result<u8> {
    let options = parse_plan(args)?;
    let table = crate::cli_path::resolve_table_file(&options.table)?;
    let (_, relative) = root_and_relative(&table)?;
    let source = change_plan::fingerprint(&table)?;
    let plan = match change_plan::plan_script_replace(
        &table,
        &relative,
        &FileEdit {
            expected_source_sha256: source.sha256,
            script_file: options.script_file,
            expected_script_sha256: options.expected_script_sha256,
            expected_new_sha256: options.expected_new_sha256,
            simplify_whitespace: options.simplify_whitespace,
        },
    ) {
        Ok(plan) => plan,
        Err(error) => {
            eprintln!("VPX_SCRIPT_REPLACE_EXECUTION_ERROR: {error:#}");
            return Ok(4);
        }
    };
    let text = match serde_json::to_string_pretty(&plan) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("VPX_SCRIPT_REPLACE_OUTPUT_ERROR: {error}");
            return Ok(4);
        }
    };
    if let Some(path) = &options.json {
        if let Err(error) = write_fresh(path, &format!("{text}\n")) {
            eprintln!("VPX_SCRIPT_REPLACE_OUTPUT_ERROR: {error}");
            return Ok(4);
        }
    }
    println!("{text}");
    Ok(0)
}

fn write_fresh(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(text.as_bytes())
}

struct ApplyOptions {
    table: PathBuf,
    plan: PathBuf,
    approve: bool,
}

fn apply_cli(args: Vec<std::ffi::OsString>) -> Result<u8> {
    let options = parse_apply(args)?;
    if !options.approve {
        eprintln!("VPX_SCRIPT_REPLACE_INVALID_INPUT: applying a reviewed plan needs --approve");
        return Ok(2);
    }
    let table = crate::cli_path::resolve_table_file(&options.table)?;
    let (root, relative) = root_and_relative(&table)?;
    let plan: Plan = serde_json::from_slice(&std::fs::read(&options.plan)?)
        .context("Plan file is not a reviewed script plan")?;
    if plan.source_path != relative {
        eprintln!(
            "VPX_SCRIPT_REPLACE_INVALID_INPUT: plan is for {} but --table is {}",
            plan.source_path, relative
        );
        return Ok(2);
    }
    let request = source_write::Request {
        reviewed_plan_id: plan.plan_id.clone(),
        plan: ReviewedPlan::Script(plan.clone()),
        confirm_source_write: true,
    };
    let receipt = match source_write::apply_from_env(&root, &relative, &request) {
        Ok(receipt) => receipt,
        Err(error) => {
            eprintln!("VPX_SCRIPT_REPLACE_EXECUTION_ERROR: {error:#}");
            return Ok(4);
        }
    };
    let sidecar_script = sidecar_script::find(&table);
    if let Some(sidecar) = &sidecar_script {
        eprintln!("{}", sidecar_script::warning_line(&table, sidecar));
    }
    let applied = Applied {
        schema_version: 1,
        operation: receipt.operation,
        plan_id: receipt.plan_id,
        source_path: receipt.source_path,
        original: receipt.original,
        updated: receipt.updated,
        backup_directory: receipt.backup_directory,
        script_sha256: plan.proposed_script_sha256,
        source_replaced: receipt.source_replaced,
        runtime_tested: receipt.runtime_tested,
        sidecar_script,
    };
    println!("{}", serde_json::to_string_pretty(&applied)?);
    Ok(0)
}

fn parse_plan(args: Vec<std::ffi::OsString>) -> Result<PlanOptions> {
    let mut args = args.into_iter();
    let mut table = None;
    let mut script_file = None;
    let mut expected_script_sha256 = None;
    let mut expected_new_sha256 = None;
    let mut simplify_whitespace = false;
    let mut json = None;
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
            "--table" => table = Some(PathBuf::from(next("--table")?)),
            "--vbs" => script_file = Some(next("--vbs")?),
            "--expected-script-sha256" => {
                expected_script_sha256 = Some(next("--expected-script-sha256")?)
            }
            "--expected-new-sha256" => expected_new_sha256 = Some(next("--expected-new-sha256")?),
            "--simplify-whitespace" => simplify_whitespace = true,
            "--json" => json = Some(PathBuf::from(next("--json")?)),
            other => bail!("unknown option {other}"),
        }
    }
    Ok(PlanOptions {
        table: table.ok_or_else(|| anyhow::anyhow!("--table is required"))?,
        script_file: script_file.ok_or_else(|| anyhow::anyhow!("--vbs is required"))?,
        expected_script_sha256,
        expected_new_sha256,
        simplify_whitespace,
        json,
    })
}

fn parse_apply(args: Vec<std::ffi::OsString>) -> Result<ApplyOptions> {
    let mut args = args.into_iter();
    let mut table = None;
    let mut plan = None;
    let mut approve = false;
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
            "--table" => table = Some(PathBuf::from(next("--table")?)),
            "--plan" => plan = Some(PathBuf::from(next("--plan")?)),
            "--approve" => approve = true,
            other => bail!("unknown option {other}"),
        }
    }
    Ok(ApplyOptions {
        table: table.ok_or_else(|| anyhow::anyhow!("--table is required"))?,
        plan: plan.ok_or_else(|| anyhow::anyhow!("--plan is required"))?,
        approve,
    })
}
