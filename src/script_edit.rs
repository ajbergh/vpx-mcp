//! CLI for single-fragment script edits (parity with `vpx_plan_script_edit`
//! and the reviewed source-write apply path).
//!
//! `plan` prints a reviewed manifest for one exact unique fragment; `apply`
//! consumes it through the same gates as `--script-replace apply`:
//! `VPX_ENABLE_MCP_WRITES=1` paired with `VPX_ENABLE_SOURCE_WRITES=1` (the
//! shared source-write gate), explicit `--approve`, a retained backup and the
//! plan's SHA-256 bindings.
use crate::{
    change_plan::{self, Edit, Plan},
    script_replace::{Applied, emit_lint_warning, lint_plan_summary, root_and_relative},
    source_write,
    transaction::ReviewedPlan,
};
use anyhow::{Context, Result, bail};
use std::path::PathBuf;

/// Entry point for `--script-edit plan|apply …`.
pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    let mode = match args.first().and_then(|value| value.to_str()) {
        Some("plan") => "plan",
        Some("apply") => "apply",
        _ => {
            eprintln!("VPX_SCRIPT_EDIT_INVALID_INPUT: first argument must be `plan` or `apply`");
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
            eprintln!("VPX_SCRIPT_EDIT_INVALID_INPUT: {error:#}");
            2
        }
    }
}

struct PlanOptions {
    table: PathBuf,
    old_text: String,
    new_text: String,
    expected_source_sha256: Option<String>,
    json: Option<PathBuf>,
}

fn plan_cli(args: Vec<std::ffi::OsString>) -> Result<u8> {
    let options = parse_plan(args)?;
    let table = crate::cli_path::resolve_table_file(&options.table)?;
    let (_, relative) = root_and_relative(&table)?;
    let source = change_plan::fingerprint(&table)?;
    let expected_source_sha256 = options
        .expected_source_sha256
        .unwrap_or(source.sha256.clone());
    let plan = match change_plan::plan(
        &table,
        &relative,
        &Edit {
            expected_source_sha256,
            old_text: options.old_text,
            new_text: options.new_text,
        },
    ) {
        Ok(plan) => plan,
        Err(error) => {
            eprintln!("VPX_SCRIPT_EDIT_EXECUTION_ERROR: {error:#}");
            return Ok(4);
        }
    };
    let script_lint = lint_plan_summary(&table, &plan);
    let text = match serde_json::to_string_pretty(&plan) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("VPX_SCRIPT_EDIT_OUTPUT_ERROR: {error}");
            return Ok(4);
        }
    };
    if let Some(path) = &options.json {
        if let Err(error) = write_fresh(path, &format!("{text}\n")) {
            eprintln!("VPX_SCRIPT_EDIT_OUTPUT_ERROR: {error}");
            return Ok(4);
        }
    }
    emit_lint_warning(&plan.source_path, &script_lint);
    println!("{text}");
    Ok(0)
}

fn write_fresh(path: &std::path::Path, text: &str) -> std::io::Result<()> {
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
        eprintln!("VPX_SCRIPT_EDIT_INVALID_INPUT: applying a reviewed plan needs --approve");
        return Ok(2);
    }
    let table = crate::cli_path::resolve_table_file(&options.table)?;
    let (root, relative) = root_and_relative(&table)?;
    let plan: Plan = serde_json::from_slice(&std::fs::read(&options.plan)?)
        .context("Plan file is not a reviewed script plan")?;
    if plan.source_path != relative {
        eprintln!(
            "VPX_SCRIPT_EDIT_INVALID_INPUT: plan is for {} but --table is {}",
            plan.source_path, relative
        );
        return Ok(2);
    }
    // Lint the proposed script against the pre-edit table so the summary and
    // warning describe exactly what is about to be applied.
    let script_lint = lint_plan_summary(&table, &plan);
    let request = source_write::Request {
        reviewed_plan_id: plan.plan_id.clone(),
        plan: ReviewedPlan::Script(plan.clone()),
        confirm_source_write: true,
    };
    let receipt = match source_write::apply_from_env(&root, &relative, &request) {
        Ok(receipt) => receipt,
        Err(error) => {
            eprintln!("VPX_SCRIPT_EDIT_EXECUTION_ERROR: {error:#}");
            return Ok(4);
        }
    };
    let sidecar_script = crate::sidecar_script::find(&table);
    if let Some(sidecar) = &sidecar_script {
        eprintln!("{}", crate::sidecar_script::warning_line(&table, sidecar));
    }
    emit_lint_warning(&plan.source_path, &script_lint);
    let applied = Applied {
        schema_version: 1,
        operation: receipt.operation,
        plan_id: receipt.plan_id,
        source_path: receipt.source_path,
        original: receipt.original,
        backup_directory: receipt.backup_directory,
        updated: receipt.updated,
        script_sha256: plan.proposed_script_sha256,
        source_replaced: receipt.source_replaced,
        runtime_tested: receipt.runtime_tested,
        sidecar_script,
        script_lint: Some(script_lint),
    };
    println!("{}", serde_json::to_string_pretty(&applied)?);
    Ok(0)
}

fn parse_plan(args: Vec<std::ffi::OsString>) -> Result<PlanOptions> {
    let mut args = args.into_iter();
    let mut table = None;
    let mut old_text = None;
    let mut new_text = None;
    let mut expected_source_sha256 = None;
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
            "--old-text" => {
                if old_text.replace(next("--old-text")?).is_some() {
                    bail!("--old-text may be supplied once");
                }
            }
            "--new-text" => {
                if new_text.replace(next("--new-text")?).is_some() {
                    bail!("--new-text may be supplied once");
                }
            }
            "--expected-source-sha256" => {
                expected_source_sha256 = Some(next("--expected-source-sha256")?)
            }
            "--json" => {
                if json.replace(PathBuf::from(next("--json")?)).is_some() {
                    bail!("--json may be supplied once");
                }
            }
            other => bail!("unknown option {other}"),
        }
    }
    Ok(PlanOptions {
        table: table.ok_or_else(|| anyhow::anyhow!("--table is required"))?,
        old_text: old_text.ok_or_else(|| anyhow::anyhow!("--old-text is required"))?,
        new_text: new_text.ok_or_else(|| anyhow::anyhow!("--new-text is required"))?,
        expected_source_sha256,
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
