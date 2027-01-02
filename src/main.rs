mod apply_asset;
mod apply_asset_create;
mod apply_batch;
mod apply_item;
mod apply_plan;
mod apply_property;
mod apply_table;
mod assemble_tree;
mod assemble_validation;
mod asset_audit;
mod asset_create;
mod asset_patch;
mod asset_plan;
mod asset_remove;
mod assets;
mod backend;
mod backup;
mod baseline;
mod batch_plan;
mod blender_jobs;
mod build_receipt;
mod cabinet;
mod capabilities;
mod catalog;
mod catalog_remove;
mod change_plan;
mod changeset;
mod cinemagi;
mod cli_path;
mod collection_edit;
mod compatibility;
mod compatibility_finding_diff;
mod compatibility_rules;
mod consistency;
mod controller_adapter;
mod controller_codegen;
mod controller_description;
mod controller_profiles;
mod conversion_audit;
mod conversion_environment;
mod coverage_diff;
mod design;
mod design_plan;
mod design_spec;
mod device_map;
mod doctor;
mod editor_import;
mod editor_review;
mod evidence;
mod field_diff;
mod gamedata_records;
mod gamedata_resilience;
mod gameitems_report;
mod headless_sim;

mod geometry;
mod geometry_edit;
mod geometry_preflight;
mod group_transform;
mod image_export;
mod image_metrics;
mod item_create;
mod item_patch;
mod item_remove;
mod item_rename;
mod labelled_backup;
mod layout_check;
mod lighting_analysis;
mod manual;
mod material_create;
mod merge_analysis;
mod mesh_asset;
mod mesh_edit;
mod mesh_inspect;
mod modern_material;
mod named_diff;
mod native;
mod object_index;
mod overlay;

mod object_properties;
mod performance;
mod photocraft;
mod physics_analysis;
mod player_log;
mod primitive_import;
mod primitive_validate;

mod player_session;
mod playfield_audit;
mod playfield_preview;
mod project;
mod project_config;
mod project_deployment;
mod project_preservation;
mod project_provenance;
mod property_plan;
mod reference_edit;
mod references;
mod repair;
mod roundtrip;
mod rules;
mod runtime_common;

mod runtime_control;
mod runtime_pool;
mod runtime_receipt;
mod script_analysis;
mod script_dialect;
mod script_edit;
mod script_renumber;
mod script_replace;
mod script_sources;
mod script_structure_diff;
mod script_symbols;
mod semantic_diff;
mod sequence_plan;
mod sequence_stage;
mod server;
mod sidecar_script;
mod source_write;
mod spatial_query;
mod streams;
mod strip;
mod structured_audit;
mod structured_table;
mod studio;
mod table_conventions;
mod table_create;
mod table_plan;
mod table_reference;
mod table_review;
mod timer_audit;
mod tool_profiles;
mod transaction;
mod tree_diff;
mod typed_property;
mod visual_compare;
mod vpinball_docs;
mod vpmu_audit;
mod vpw_parts;
mod vpw_resources;
mod win32;
mod window_capture;
mod worker;
mod workspace;

use anyhow::Result;
use rmcp::{ServiceExt, transport::stdio};
use server::VpxServer;
use std::ffi::OsString;

fn main() -> std::process::ExitCode {
    match run() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("Error: {error:?}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn run() -> Result<std::process::ExitCode> {
    let mut args = std::env::args_os().skip(1).peekable();
    if let Some(arg) = args.next() {
        if matches!(arg.to_str(), Some("-v" | "--verbose")) {
            // Normalise leading global verbose flags before the root verify
            // dispatch; other embedded commands keep the vendor fallback.
            let mut verbose_prefix = vec![arg];
            while matches!(
                args.peek().and_then(|value| value.to_str()),
                Some("-v" | "--verbose")
            ) {
                if let Some(flag) = args.next() {
                    verbose_prefix.push(flag);
                }
            }
            match args.next() {
                Some(command) if command == "verify" => {
                    return verify_command_cli(args.collect(), verbose_prefix);
                }
                Some(command) if command == "--verify-table" => {
                    return verify_table_cli(args.collect(), verbose_prefix);
                }
                _ => return Ok(run_embedded_vpxtool(vpxtool::cli::run)),
            }
        }
        if arg == "--internal-vpxtool" {
            return Ok(run_embedded_vpxtool(|| {
                vpxtool::cli::run_from(std::iter::once(OsString::from("vpxtool")).chain(args))
            }));
        }
        if arg == "--embedded-vpxtool-provenance" {
            anyhow::ensure!(
                args.next().is_none(),
                "--embedded-vpxtool-provenance takes no arguments"
            );
            let mut provenance: serde_json::Value =
                serde_json::from_str(include_str!("../vendor/vpxtool/UPSTREAM.json"))?;
            anyhow::ensure!(
                provenance["version"].as_str() == Some(vpxtool::cli::VERSION),
                "Embedded VPXTool version differs from its provenance"
            );
            provenance["source_sha256"] = vpxtool::cli::SOURCE_SHA256.into();
            println!("{provenance}");
            return Ok(std::process::ExitCode::SUCCESS);
        }
        if arg == "--verify-table" {
            return verify_table_cli(args.collect::<Vec<_>>(), Vec::new());
        }
        if arg == "verify" {
            return verify_command_cli(args.collect::<Vec<_>>(), Vec::new());
        }
        if arg == "--assemble-validate" {
            let code = assemble_validation::cli(args.collect());
            if code != 0 {
                std::process::exit(i32::from(code));
            }
            return Ok(std::process::ExitCode::SUCCESS);
        }
        if arg == "--assemble-tree" {
            let code = assemble_tree::cli(args.collect());
            if code != 0 {
                std::process::exit(i32::from(code));
            }
            return Ok(std::process::ExitCode::SUCCESS);
        }
        if arg == "--init-project" {
            let code = project_config::init_cli(args.collect());
            if code != 0 {
                std::process::exit(i32::from(code));
            }
            return Ok(std::process::ExitCode::SUCCESS);
        }
        if arg == "--list-game-items" {
            let code = gameitems_report::cli(args.collect());
            if code != 0 {
                std::process::exit(i32::from(code));
            }
            return Ok(std::process::ExitCode::SUCCESS);
        }
        if arg == "--verify-roundtrip" || arg == "--verify-identical" {
            let code = roundtrip::cli(args.collect());
            if code != 0 {
                std::process::exit(i32::from(code));
            }
            return Ok(std::process::ExitCode::SUCCESS);
        }
        if arg == "assemble" {
            let rest = args.collect::<Vec<_>>();
            let wants_help = rest
                .iter()
                .any(|value| matches!(value.to_str(), Some("--help" | "-h")));
            let dry_run = rest.iter().any(|value| value.to_str() == Some("--dry-run"));
            if dry_run && !wants_help {
                let code = assemble_validation::assemble_dry_run_cli(rest);
                if code != 0 {
                    std::process::exit(i32::from(code));
                }
                return Ok(std::process::ExitCode::SUCCESS);
            }
            return Ok(run_embedded_vpxtool(|| {
                vpxtool::cli::run_from(
                    std::iter::once(OsString::from("vpxtool"))
                        .chain(std::iter::once(OsString::from("assemble")))
                        .chain(rest),
                )
            }));
        }
        if is_vpxtool_invocation(&arg) {
            if is_top_level_help(&arg, args.peek().is_some()) {
                capabilities::print_help_header();
            }
            return Ok(run_embedded_vpxtool(vpxtool::cli::run));
        }
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?
            .block_on(async_main(std::iter::once(arg).chain(args)))?;
        return Ok(std::process::ExitCode::SUCCESS);
    }
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(async_main(std::iter::empty()))?;
    Ok(std::process::ExitCode::SUCCESS)
}

/// True for `--help`, `-h` and a bare `help`, whose output this executable
/// prefixes with its own header. `help <vpxtool command>` stays upstream.
fn is_top_level_help(command: &OsString, has_following: bool) -> bool {
    match command.to_str() {
        Some("--help") | Some("-h") => true,
        Some("help") => !has_following,
        _ => false,
    }
}

/// `vpx-mcp --verify-table <table.vpx> [--json]`.
fn verify_table_cli(
    args: Vec<OsString>,
    verbose_prefix: Vec<OsString>,
) -> Result<std::process::ExitCode> {
    if verify_wants_help(&args) {
        return verify_help_to_vendor(args, verbose_prefix);
    }
    verify_cli(args, "--verify-table")
}

fn expand_verify_path(raw: OsString) -> Vec<OsString> {
    let Some(text) = raw.to_str() else {
        return vec![raw];
    };
    if !text.contains(['*', '?']) || std::path::Path::new(text).exists() {
        return vec![raw];
    }
    let path = std::path::Path::new(text);
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));
    let Some(pattern) = path.file_name().and_then(|name| name.to_str()) else {
        return vec![raw];
    };
    let Ok(entries) = std::fs::read_dir(parent) else {
        return vec![raw];
    };
    let mut matches: Vec<OsString> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_text) = name.to_str() else {
            continue;
        };
        if !wildcard_match(pattern, name_text) {
            continue;
        }
        let matched = if path.parent().is_some_and(|p| p.as_os_str().is_empty()) {
            std::path::PathBuf::from(&name)
        } else {
            path.parent()
                .unwrap_or_else(|| std::path::Path::new("."))
                .join(&name)
        };
        matches.push(matched.into_os_string());
    }
    if matches.is_empty() {
        return vec![raw];
    }
    matches.sort();
    matches
}

fn wildcard_match(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.to_ascii_lowercase().chars().collect();
    let text: Vec<char> = text.to_ascii_lowercase().chars().collect();
    let (mut p, mut t) = (0usize, 0usize);
    let (mut star, mut retry) = (None, 0usize);
    while t < text.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == text[t]) {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some(p);
            p += 1;
            retry = t;
        } else if let Some(star_index) = star {
            p = star_index + 1;
            retry += 1;
            t = retry;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

/// Root implementation of the embedded `verify <table.vpx> [--json]` command.
/// Runs before the embedded VPXTool fallback so structure/MAC checks are
/// combined with script lint and geometry preflight.
fn verify_command_cli(
    args: Vec<OsString>,
    verbose_prefix: Vec<OsString>,
) -> Result<std::process::ExitCode> {
    if verify_wants_help(&args) {
        return verify_help_to_vendor(args, verbose_prefix);
    }
    verify_cli(args, "verify")
}

fn verify_wants_help(args: &[OsString]) -> bool {
    let mut options_ended = false;
    for value in args {
        if options_ended {
            continue;
        }
        match value.to_str() {
            Some("--") => options_ended = true,
            Some("-h" | "--help") => return true,
            _ => {}
        }
    }
    false
}

fn verify_help_to_vendor(
    args: Vec<OsString>,
    verbose_prefix: Vec<OsString>,
) -> Result<std::process::ExitCode> {
    Ok(run_embedded_vpxtool(|| {
        vpxtool::cli::run_from(
            std::iter::once(OsString::from("vpxtool"))
                .chain(verbose_prefix)
                .chain(std::iter::once(OsString::from("verify")))
                .chain(args),
        )
    }))
}

fn verify_cli(args: Vec<OsString>, command: &str) -> Result<std::process::ExitCode> {
    let mut json = false;
    let mut options_ended = false;
    let mut fail_on = "findings";
    let mut paths: Vec<OsString> = Vec::new();
    let mut iter = args.into_iter().peekable();
    while let Some(arg) = iter.next() {
        if options_ended {
            paths.push(arg);
            continue;
        }
        match arg.to_str() {
            Some("--") => options_ended = true,
            Some("--json") => json = true,
            Some("--structure-only") => fail_on = "structure",
            Some("--fail-on") => {
                let value = iter.next().and_then(|value| value.into_string().ok());
                match value.as_deref() {
                    Some("findings") => fail_on = "findings",
                    Some("structure") => fail_on = "structure",
                    Some("never") => fail_on = "never",
                    _ => {
                        eprintln!("{command} --fail-on expects findings, structure or never");
                        return Ok(std::process::ExitCode::from(2));
                    }
                }
            }
            Some("-v" | "--verbose") => {}
            Some(flag) if flag.starts_with('-') => {
                eprintln!(
                    "{command} accepts table paths, --json, --verbose, --structure-only and --fail-on findings|structure|never; not {flag}"
                );
                return Ok(std::process::ExitCode::from(2));
            }
            _ => paths.push(arg),
        }
    }
    if paths.is_empty() {
        eprintln!("{command} needs at least one table path");
        return Ok(std::process::ExitCode::from(2));
    }

    let mut reports: Vec<(
        crate::structured_table::VerifyReport,
        Option<std::path::PathBuf>,
    )> = Vec::new();
    for raw in paths.into_iter().flat_map(expand_verify_path) {
        let display = raw.to_string_lossy().into_owned();
        let input = std::path::PathBuf::from(&raw);
        match resolve_verify_path(&input) {
            Ok(resolved) => {
                let report = crate::structured_table::verify(&resolved, &display)?;
                reports.push((report, Some(resolved)));
            }
            Err(error) => reports.push((unreadable_verify_report(&display, error), None)),
        }
    }

    if json {
        let values = reports
            .iter()
            .map(|(report, _)| verify_report_json(report))
            .collect::<serde_json::Result<Vec<_>>>()?;
        println!("{}", serde_json::to_string_pretty(&values)?);
    } else {
        for (report, resolved) in &reports {
            print_verify_human(report, resolved.as_deref());
        }
    }

    let unreadable = reports
        .iter()
        .any(|(report, _)| report.error.is_some() || report.mac_state == "unreadable");
    let structure_invalid = reports.iter().any(|(report, _)| !report.valid);
    let with_findings = reports.iter().any(|(report, _)| {
        !report.valid
            || (report.script_lint.available && report.script_lint.findings_count > 0)
            || (report.geometry_preflight.available && report.geometry_preflight.findings_count > 0)
    });
    let code = if unreadable {
        4
    } else if fail_on == "never" {
        0
    } else if fail_on == "structure" {
        if structure_invalid { 3 } else { 0 }
    } else if with_findings {
        3
    } else {
        0
    };
    let status = if unreadable {
        "error"
    } else if structure_invalid {
        "invalid"
    } else if with_findings {
        "advisory"
    } else {
        "ok"
    };
    if !json {
        for report in reports.iter().map(|(report, _)| report) {
            if report.error.is_none() && report.mac_state != "unreadable" {
                eprintln!(
                    "STATUS {} mac={} lint={} geometry={} status={} exit={}",
                    report.path,
                    report.mac_state,
                    report.script_lint.findings_count,
                    report.geometry_preflight.findings_count,
                    status,
                    code
                );
            }
        }
    }
    Ok(std::process::ExitCode::from(code))
}

fn resolve_verify_path(input: &std::path::Path) -> std::result::Result<std::path::PathBuf, String> {
    let resolved;
    let candidate = if input.is_relative()
        && let Some(root) = std::env::var_os("VPX_TABLES_ROOT").filter(|value| !value.is_empty())
    {
        resolved = std::path::PathBuf::from(root).join(input);
        resolved.as_path()
    } else {
        input
    };
    match std::fs::metadata(candidate) {
        Ok(_) => Ok(candidate.to_path_buf()),
        Err(error) => {
            let message = if candidate != input {
                format!(
                    "Failed to read metadata for {} (relative table path resolved against VPX_TABLES_ROOT to {}): {error}",
                    input.display(),
                    candidate.display()
                )
            } else {
                format!("Failed to read metadata for {}: {error}", input.display())
            };
            Err(message)
        }
    }
}

fn unreadable_verify_report(
    display_path: &str,
    error: String,
) -> crate::structured_table::VerifyReport {
    crate::structured_table::VerifyReport {
        schema_version: 1,
        path: display_path.to_string(),
        file_sha256: None,
        file_bytes: None,
        valid: false,
        mac_state: "unreadable".to_string(),
        mac: None,
        computed_mac: None,
        mac_basis: "unavailable".to_string(),
        error: Some(error.clone()),
        warnings: Vec::new(),
        sidecar_script: None,
        script_lint: crate::structured_table::lint_unavailable(&error),
        geometry_preflight: crate::structured_table::GeometryPreflightSummary {
            available: false,
            status: "unavailable".to_string(),
            ball_size: None,
            findings_count: 0,
            findings_truncated: false,
            findings: Vec::new(),
            note: Some(format!("geometry preflight could not run: {error}")),
        },
        runtime_tested: false,
    }
}

fn verify_report_json(
    report: &crate::structured_table::VerifyReport,
) -> serde_json::Result<serde_json::Value> {
    let mut value = serde_json::to_value(report)?;
    if let Some(object) = value.as_object_mut() {
        // Preserve the embedded `verify --json` field name alongside the
        // structured `file_sha256` field.
        object.insert(
            "sha256".to_string(),
            serde_json::to_value(&report.file_sha256)?,
        );
    }
    Ok(value)
}

fn print_verify_human(
    report: &crate::structured_table::VerifyReport,
    resolved: Option<&std::path::Path>,
) {
    for warning in &report.warnings {
        let shared = vpxtool::gamedata_resilience::GamedataWarning {
            code: warning.code.clone(),
            offset: warning.offset,
            residual: warning.residual,
        };
        eprintln!("{}", vpxtool::gamedata_resilience::warning_line(&shared));
    }
    if let (Some(table), Some(sidecar)) = (resolved, &report.sidecar_script) {
        eprintln!("{}", crate::sidecar_script::warning_line(table, sidecar));
    }
    if report.valid {
        let basis = match report.mac_basis.as_str() {
            "as-stored" | "unavailable" | "" => String::new(),
            basis => format!(" basis={basis}"),
        };
        println!(
            "[verify] {} ok mac={}{}",
            report.path, report.mac_state, basis
        );
    } else {
        let reason = match (&report.error, &report.mac, &report.computed_mac) {
            (Some(error), _, _) => error.clone(),
            (None, Some(mac), Some(computed_mac)) => {
                format!("MAC mismatch: {mac} != {computed_mac}")
            }
            _ => "MAC stream not found".to_string(),
        };
        eprintln!(
            "[verify] {} invalid mac={} {}",
            report.path, report.mac_state, reason
        );
    }
    if let Some(line) =
        crate::structured_table::lint_warning_line(&report.path, &report.script_lint)
    {
        eprintln!("{line}");
    }
    if let Some(line) = geometry_warning_line(report) {
        eprintln!("{line}");
    }
}

fn geometry_warning_line(report: &crate::structured_table::VerifyReport) -> Option<String> {
    let geometry = &report.geometry_preflight;
    if !geometry.available || geometry.findings_count == 0 {
        return None;
    }
    let mut codes: Vec<(String, usize)> = Vec::new();
    for finding in &geometry.findings {
        if let Some((_, count)) = codes.iter_mut().find(|(code, _)| *code == finding.code) {
            *count += 1;
        } else if codes.len() < 8 {
            codes.push((finding.code.clone(), 1));
        }
    }
    let listed_count: usize = codes.iter().map(|(_, count)| *count).sum();
    let mut listed = codes
        .iter()
        .map(|(code, count)| {
            if *count > 1 {
                format!("{code} x{count}")
            } else {
                code.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    if geometry.findings_truncated
        || geometry.findings_count > geometry.findings.len()
        || listed_count < geometry.findings_count
    {
        listed.push_str(", ...");
    }
    if listed.is_empty() {
        listed.push_str("details unavailable");
    }
    Some(format!(
        "VPX_GEOMETRY_PREFLIGHT_WARNING: {} geometry preflight finding(s) in {}: {}; static geometry analysis only, not a physics simulation.",
        geometry.findings_count, report.path, listed
    ))
}

fn is_vpxtool_invocation(command: &OsString) -> bool {
    command.to_str().is_some_and(|command| match command {
        "-v" | "--verbose" => true,
        "-V" | "--version" => std::env::current_exe().is_ok_and(|path| {
            path.file_stem()
                .and_then(|stem| stem.to_str())
                .is_some_and(|stem| stem.eq_ignore_ascii_case("vpxtool"))
        }),
        _ => matches!(
            command,
            "info"
                | "table"
                | "diff"
                | "frontend"
                | "index"
                | "capture"
                | "script"
                | "ls"
                | "extract"
                | "extractvbs"
                | "importvbs"
                | "verify"
                | "audit"
                | "optimize"
                | "optimise"
                | "lock"
                | "unlock"
                | "lock-status"
                | "convert"
                | "assemble"
                | "patch"
                | "new"
                | "config"
                | "images"
                | "sounds"
                | "collections"
                | "materials"
                | "gameitems"
                | "gamedata"
                | "dipswitches"
                | "romname"
                | "nvram"
                | "scores"
                | "export"
                | "help"
                | "--help"
                | "-h"
        ),
    })
}

fn run_embedded_vpxtool(
    run: impl FnOnce() -> std::io::Result<std::process::ExitCode>,
) -> std::process::ExitCode {
    // Keep the command's own exit code: 2 for a usage or lock conflict, 3 for
    // findings, 4 for an unreadable table.
    vpxtool::fixprint::safe_main(run)
}

async fn async_main(args: impl IntoIterator<Item = OsString>) -> Result<()> {
    let mut args = args.into_iter();
    if let Some(arg) = args.next() {
        if let Some(
            cmd @ ("--analyze-compatibility"
            | "--generate-compatibility-snapshot"
            | "--compare-table-compatibility"
            | "--list-compatibility-rules"),
        ) = arg.to_str()
        {
            if args.next().is_some() {
                eprintln!("No additional arguments accepted");
                std::process::exit(2);
            }
            match compatibility::cli(cmd).await {
                Ok(true) => return Ok(()),
                Ok(false) => std::process::exit(3),
                Err(e) => {
                    eprintln!("VPX_COMPATIBILITY_ERROR: {e:#}");
                    std::process::exit(2);
                }
            }
        }
        if arg == "--compare-compatibility-findings" {
            if args.next().is_some() {
                eprintln!("VPX_COMPARE_INVALID_INPUT: option takes no arguments");
                std::process::exit(2);
            }
            let exit_code = compatibility_finding_diff::cli();
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--table-review" {
            let exit_code = table_review::cli(args.collect()).await;
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--editor-import" {
            let exit_code = editor_import::cli(args.collect()).await;
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--doctor" {
            let rest: Vec<OsString> = args.collect();
            let mut deep = false;
            let mut show_paths = false;
            for flag in &rest {
                match flag.to_str() {
                    Some("--deep") => deep = true,
                    Some("--show-paths") => show_paths = true,
                    // `--doctor` always prints JSON; `--json` is accepted for
                    // symmetry with the other commands.
                    Some("--json") => {}
                    _ => anyhow::bail!(
                        "--doctor takes no arguments other than --deep, --json and --show-paths"
                    ),
                }
            }
            return doctor::cli_options(deep, show_paths).await;
        }
        if arg == "--doctor-table" {
            let exit_code = doctor::table_cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--tasks" {
            return capabilities::tasks_cli(&args.collect::<Vec<_>>());
        }
        if arg == "--capabilities" {
            return capabilities::cli(&args.collect::<Vec<_>>());
        }
        if arg == "--vpin-differential" {
            let exit_code = baseline::cli(args.collect()).await;
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--runtime-receipt" {
            if args.next().is_some() {
                eprintln!("VPX_RECEIPT_INVALID_INPUT: option takes no arguments");
                std::process::exit(2);
            }
            let exit_code = runtime_receipt::cli();
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--evidence-check" {
            if args.next().is_some() {
                eprintln!("VPX_EVIDENCE_INVALID_INPUT: option takes no arguments");
                std::process::exit(2);
            }
            let exit_code = evidence::cli();
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--manual-extract" {
            let exit_code = manual::cli_extract(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--evidence-reconcile" {
            let exit_code = manual::cli_reconcile(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--input-pack-check" {
            let exit_code = manual::cli_input_pack(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--evidence-register" {
            let exit_code = manual::cli_evidence_register(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--runtime-control" {
            if args.next().is_some() {
                eprintln!("VPX_RUNTIME_CONTROL_INVALID_INPUT: option takes no arguments");
                std::process::exit(2);
            }
            let exit_code = runtime_control::cli();
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--design-compile" {
            let exit_code = design::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--studio" {
            let exit_code = studio::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--build-receipt" {
            let exit_code = build_receipt::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--rules-compile" {
            let exit_code = rules::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--controller-codegen" {
            let exit_code = controller_codegen::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--design-plan" {
            let exit_code = design_plan::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--design-check" {
            let exit_code = design_spec::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--layout-check" {
            let exit_code = layout_check::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--describe-controller" {
            let exit_code = controller_description::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--script-symbols" {
            let exit_code = script_symbols::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--object-index" {
            let exit_code = object_index::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--overlay-objects" {
            let exit_code = overlay::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--primitive-validate" {
            let exit_code = primitive_validate::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--primitive-import" {
            let exit_code = primitive_import::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--query-nearby-objects" {
            let exit_code = spatial_query::cli_query(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--report-collisions" {
            let exit_code = spatial_query::cli_collisions(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--runtime-pool" {
            let exit_code = runtime_pool::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--image-metrics" {
            let exit_code = image_metrics::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--tree-diff" {
            let exit_code = tree_diff::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--export-image" {
            let exit_code = image_export::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--backup-create" {
            let exit_code = labelled_backup::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--validate-playfield-image" {
            let exit_code = playfield_audit::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--playfield-preview" {
            let exit_code = playfield_preview::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--vpmu-audit" {
            let exit_code = vpmu_audit::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--conversion-audit" {
            let exit_code = conversion_audit::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--script-lint" {
            let exit_code = script_dialect::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--table-conventions" {
            let exit_code = table_conventions::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--script-replace" {
            let exit_code = script_replace::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--script-edit" {
            let exit_code = script_edit::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--script-renumber" {
            let exit_code = script_renumber::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--script-structure-diff" {
            let exit_code = script_structure_diff::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--device-map" {
            let exit_code = device_map::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--headless-sim" {
            let exit_code = headless_sim::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }

        if arg == "--player-session" {
            let exit_code = player_session::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--window-capture" {
            let exit_code = window_capture::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--player-log" {
            let exit_code = player_log::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--list-controller-profiles" {
            let exit_code = controller_profiles::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--vpw-resources-doctor" {
            let exit_code = vpw_resources::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--vpw-parts" {
            let exit_code = vpw_parts::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--blender-jobs" {
            let exit_code = blender_jobs::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--photocraft-recipe" {
            let exit_code = photocraft::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--cinemagi-plan" {
            let exit_code = cinemagi::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--controller-adapter" {
            let exit_code = controller_adapter::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--repair-plan" {
            let exit_code = repair::cli(args.collect());
            if exit_code != 0 {
                std::process::exit(i32::from(exit_code));
            }
            return Ok(());
        }
        if arg == "--version" && args.next().is_none() {
            println!("vpx-mcp {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        if arg == "--apply-reviewed-plan" {
            anyhow::bail!("Use --approve-reviewed-plan followed by --apply-transaction");
        }
        if [
            "--approve-reviewed-plan",
            "--apply-transaction",
            "--transaction-status",
            "--discard-transaction",
            "--inspect-transaction",
        ]
        .iter()
        .any(|command| arg == *command)
        {
            return transaction::cli(&arg, args);
        }
        if arg == "--native-worker" && args.next().is_none() {
            return worker::entry();
        }
        anyhow::bail!("Unexpected command-line argument");
    }
    compatibility_rules::validate_bundled()?;
    // stdout is exclusively MCP transport. Never inherit CLI stdout or stderr.
    let server = VpxServer::from_env()?;
    let service = server.serve(stdio()).await?;
    service.waiting().await?;
    Ok(())
}

#[cfg(test)]
mod dispatch_tests {
    use super::is_vpxtool_invocation;
    use std::ffi::OsString;

    #[test]
    fn vpxtool_global_options_dispatch_before_commands() {
        assert!(is_vpxtool_invocation(&OsString::from("-v")));
        assert!(is_vpxtool_invocation(&OsString::from("--verbose")));
        assert!(is_vpxtool_invocation(&OsString::from("new")));
    }

    #[test]
    fn mcp_version_remains_reserved_for_mcp_binary() {
        assert!(!is_vpxtool_invocation(&OsString::from("--unknown")));
        assert_eq!(
            is_vpxtool_invocation(&OsString::from("--version")),
            std::env::current_exe().is_ok_and(|path| {
                path.file_stem()
                    .and_then(|stem| stem.to_str())
                    .is_some_and(|stem| stem.eq_ignore_ascii_case("vpxtool"))
            })
        );
    }
}
