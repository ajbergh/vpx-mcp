mod apply_asset;
mod apply_asset_create;
mod apply_batch;
mod apply_item;
mod apply_plan;
mod apply_property;
mod apply_table;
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
mod cabinet;
mod catalog;
mod catalog_remove;
mod change_plan;
mod changeset;
mod cinemagi;
mod collection_edit;
mod compatibility;
mod compatibility_finding_diff;
mod compatibility_rules;
mod consistency;
mod controller_adapter;
mod coverage_diff;
mod design;
mod doctor;
mod editor_import;
mod editor_review;
mod evidence;
mod field_diff;
mod gamedata_records;
mod geometry;
mod geometry_edit;
mod group_transform;
mod item_create;
mod item_patch;
mod item_remove;
mod item_rename;
mod layout_check;
mod lighting_analysis;
mod material_create;
mod merge_analysis;
mod mesh_asset;
mod mesh_edit;
mod mesh_inspect;
mod modern_material;
mod named_diff;
mod native;
mod object_properties;
mod performance;
mod photocraft;
mod physics_analysis;
mod project;
mod project_deployment;
mod project_preservation;
mod project_provenance;
mod property_plan;
mod reference_edit;
mod references;
mod repair;
mod runtime_control;
mod runtime_receipt;
mod script_analysis;
mod script_sources;
mod semantic_diff;
mod sequence_plan;
mod sequence_stage;
mod server;
mod source_write;
mod strip;
mod structured_audit;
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
mod worker;
mod workspace;

use anyhow::Result;
use rmcp::{ServiceExt, transport::stdio};
use server::VpxServer;
use std::ffi::OsString;

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    if let Some(arg) = args.next() {
        if arg == "--internal-vpxtool" {
            return run_embedded_vpxtool(|| {
                vpxtool::cli::run_from(std::iter::once(OsString::from("vpxtool")).chain(args))
            });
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
            return Ok(());
        }
        if is_vpxtool_invocation(&arg) {
            return run_embedded_vpxtool(vpxtool::cli::run);
        }
        return tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?
            .block_on(async_main(std::iter::once(arg).chain(args)));
    }
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(async_main(std::iter::empty()))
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
) -> Result<()> {
    let code = vpxtool::fixprint::safe_main(run);
    if code != std::process::ExitCode::SUCCESS {
        std::process::exit(1);
    }
    Ok(())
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
            if args.next().is_some() {
                anyhow::bail!("--doctor takes no arguments");
            }
            return doctor::cli().await;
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
        if arg == "--layout-check" {
            let exit_code = layout_check::cli(args.collect());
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
