mod apply_asset;
mod apply_asset_create;
mod apply_batch;
mod apply_item;
mod apply_plan;
mod apply_property;
mod apply_table;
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
mod geometry;
mod geometry_edit;
mod geometry_preflight;
mod group_transform;
mod image_export;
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
mod object_properties;
mod performance;
mod photocraft;
mod physics_analysis;
mod player_log;
mod player_session;
mod project;
mod project_deployment;
mod project_preservation;
mod project_provenance;
mod property_plan;
mod reference_edit;
mod references;
mod repair;
mod roundtrip;
mod rules;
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
mod table_conventions;
mod table_create;
mod table_plan;
mod table_reference;
mod table_review;
mod timer_audit;
mod tool_profiles;
mod transaction;
mod typed_property;
mod visual_compare;
mod vpinball_docs;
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
            // Runs before the async runtime: the embedded VPXTool command tree
            // is built on this thread, which has the full main stack.
            return verify_table_cli(args.collect::<Vec<_>>());
        }
        if arg == "--assemble-validate" {
            let code = assemble_validation::cli(args.collect());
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

/// `vpx-mcp --verify-table <table.vpx> [--json]`: the same check as the embedded
/// `verify`, with structure and MAC semantics only.
fn verify_table_cli(args: Vec<OsString>) -> Result<std::process::ExitCode> {
    let mut json = false;
    let mut paths: Vec<OsString> = Vec::new();
    for arg in args {
        match arg.to_str() {
            Some("--json") => json = true,
            Some(flag) if flag.starts_with("--") => {
                anyhow::bail!("--verify-table accepts table paths and --json, not {flag}")
            }
            _ => paths.push(arg),
        }
    }
    anyhow::ensure!(
        !paths.is_empty(),
        "--verify-table needs at least one table path"
    );
    let code = vpxtool::fixprint::safe_main(|| {
        let mut argv = vec![OsString::from("vpxtool"), OsString::from("verify")];
        if json {
            argv.push(OsString::from("--json"));
        }
        argv.extend(paths);
        vpxtool::cli::run_from(argv)
    });
    if code != std::process::ExitCode::SUCCESS {
        std::process::exit(exit_code_number(code));
    }
    Ok(std::process::ExitCode::SUCCESS)
}

/// The numeric value of an `ExitCode`, which the standard library keeps
/// private. Only the codes this executable produces are mapped; anything else
/// is a failure.
fn exit_code_number(code: std::process::ExitCode) -> i32 {
    if code == std::process::ExitCode::SUCCESS {
        return 0;
    }
    // `ExitCode` has no accessor; its `Debug` form carries the value.
    let rendered = format!("{code:?}");
    rendered
        .split(|ch: char| !ch.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .next_back()
        .and_then(|part| part.parse::<i32>().ok())
        .unwrap_or(1)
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
            for flag in &rest {
                match flag.to_str() {
                    Some("--deep") => deep = true,
                    // `--doctor` always prints JSON; `--json` is accepted for
                    // symmetry with the other commands.
                    Some("--json") => {}
                    _ => anyhow::bail!("--doctor takes no arguments other than --deep and --json"),
                }
            }
            return doctor::cli(deep).await;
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
