mod backend;
mod native;
mod catalog;
mod assets;
mod asset_audit;
mod timer_audit;
mod references;
mod script_analysis;
mod server;
mod workspace;
mod worker;
mod object_properties;
mod structured_audit;
mod change_plan;
mod changeset;
mod merge_analysis;
mod apply_plan;
mod transaction;
mod property_plan;
mod apply_property;
mod asset_plan;
mod asset_patch;
mod apply_asset;
mod table_plan;
mod apply_table;
mod batch_plan;
mod sequence_plan;
mod sequence_stage;
mod apply_batch;
mod source_write;
mod semantic_diff;
mod backup;
mod named_diff;
mod field_diff;
mod coverage_diff;
mod editor_review;
mod item_create;
mod geometry;
mod geometry_edit;
mod mesh_asset;
mod mesh_edit;
mod mesh_inspect;
mod consistency;
mod collection_edit;
mod group_transform;
mod catalog_remove;
mod item_rename;
mod asset_remove;
mod apply_item;
mod item_remove;
mod table_create;
mod asset_create;
mod apply_asset_create;
mod item_patch;
mod reference_edit;
mod gamedata_records;
mod material_create;
mod typed_property;
mod modern_material;
mod table_reference;
mod tool_profiles;
mod doctor;
mod project;
mod performance;
mod visual_compare;
mod cabinet;

use anyhow::Result;
use rmcp::{ServiceExt, transport::stdio};
use server::VpxServer;

#[tokio::main]
async fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    if let Some(arg) = args.next() {
        if arg == "--doctor" {
            if args.next().is_some() {
                anyhow::bail!("--doctor takes no arguments");
            }
            return doctor::cli().await;
        }
        if arg == "--version" && args.next().is_none() {
            println!("vpx-mcp {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        if arg == "--apply-reviewed-plan" {
            anyhow::bail!("Use --approve-reviewed-plan followed by --apply-transaction");
        }
        if ["--approve-reviewed-plan", "--apply-transaction", "--transaction-status", "--discard-transaction", "--inspect-transaction"]
            .iter().any(|command| arg == *command) {
            return transaction::cli(&arg, args);
        }
        if arg == "--native-worker" && args.next().is_none() {
            return worker::entry();
        }
        anyhow::bail!("Unexpected command-line argument");
    }
    // stdout is exclusively MCP transport. Never inherit CLI stdout or stderr.
    let server = VpxServer::from_env()?;
    let service = server.serve(stdio()).await?;
    service.waiting().await?;
    Ok(())
}
