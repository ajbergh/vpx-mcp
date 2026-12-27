//! Task-to-surface map for agents that cannot list MCP tools.
//!
//! An agent that only sees the command line finds the embedded VPXTool
//! commands and can miss the MCP tools and vpx-mcp's own `--flag` CLI. This
//! module prints the three surfaces, the write gates and a task table; the MCP
//! column is checked against the live tool registry so it cannot drift.
use crate::server;
use anyhow::{Result, bail};
use serde::Serialize;
use std::ffi::OsString;

/// One row of the task table. `mcp` lists the tools that answer the task, or is
/// empty when only the CLI does.
struct Task {
    /// What the caller wants to do.
    task: &'static str,
    /// MCP tools that answer it; checked against the registry.
    mcp: &'static [&'static str],
    /// vpx-mcp CLI flags, as static text.
    cli: &'static str,
    /// Embedded VPXTool commands, as static text.
    embedded: &'static str,
}

const TASKS: &[Task] = &[
    Task {
        task: "environment and readiness",
        mcp: &["vpx_get_write_capabilities"],
        cli: "--doctor, --capabilities",
        embedded: "—",
    },
    Task {
        task: "read the embedded script",
        mcp: &[
            "vpx_get_script",
            "vpx_read_script_page",
            "vpx_search_script",
        ],
        cli: "—",
        embedded: "extractvbs / script show",
    },
    Task {
        task: "verify structure and MAC",
        mcp: &["vpx_verify_table"],
        cli: "--verify-table",
        embedded: "verify",
    },
    Task {
        task: "controller and ROM name",
        mcp: &["vpx_get_rom_name", "vpx_describe_controller"],
        cli: "--describe-controller",
        embedded: "romname",
    },
    Task {
        task: "script device numbers",
        mcp: &["vpx_extract_script_symbols"],
        cli: "--script-symbols",
        embedded: "—",
    },
    Task {
        task: "object positions",
        mcp: &["vpx_export_object_index"],
        cli: "--object-index",
        embedded: "extract --only 'gameitems/*.json'",
    },
    Task {
        task: "read an image payload",
        mcp: &["vpx_export_image"],
        cli: "--export-image",
        embedded: "extract --only images/…",
    },
    Task {
        task: "list table objects and assets",
        mcp: &[
            "vpx_list_game_items",
            "vpx_get_object_properties",
            "vpx_image_catalog",
            "vpx_sound_catalog",
        ],
        cli: "—",
        embedded: "gameitems list / images list / sounds list",
    },
    Task {
        task: "extract the container to files",
        mcp: &[],
        cli: "—",
        embedded: "extract [--only GLOB]",
    },
    Task {
        task: "replace the whole script (reviewed)",
        mcp: &[
            "vpx_plan_full_script",
            "vpx_plan_script_replace",
            "vpx_plan_script_edit",
            "vpx_apply_source_edit",
        ],
        cli: "--script-replace plan|apply",
        embedded: "importvbs (no backup, no plan)",
    },
    Task {
        task: "diff two scripts by structure",
        mcp: &["vpx_diff_script_structure"],
        cli: "--script-structure-diff",
        embedded: "diff",
    },
    Task {
        task: "plan and audit a device map",
        mcp: &["vpx_plan_device_map", "vpx_validate_device_map"],
        cli: "--device-map plan|audit",
        embedded: "—",
    },
    Task {
        task: "plan a script renumbering from a device map",
        mcp: &["vpx_plan_script_renumber"],
        cli: "--script-renumber plan, --script-edit plan|apply",
        embedded: "—",
    },
    Task {
        task: "lint the script for Windows VBScript traps",
        mcp: &["vpx_audit_script_dialect"],
        cli: "--script-lint",
        embedded: "—",
    },
    Task {
        task: "audit table conventions (timers, layers, flasher names)",
        mcp: &["vpx_audit_table_conventions"],
        cli: "--table-conventions",
        embedded: "—",
    },
    Task {
        task: "observe a player run (CLI only, opt-in)",
        mcp: &[],
        cli: "--player-session, --player-log, --window-capture",
        embedded: "capture",
    },
    Task {
        task: "audit and compatibility",
        mcp: &[
            "vpx_audit_table",
            "vpx_audit_structured",
            "vpx_audit_conversion",
            "vpx_analyze_compatibility",
            "vpx_list_compatibility_rules",
        ],
        cli: "--analyze-compatibility, --conversion-audit",
        embedded: "audit",
    },
    Task {
        task: "backups",
        mcp: &[
            "vpx_list_backups",
            "vpx_inspect_backup",
            "vpx_create_backup",
            "vpx_restore_backup",
        ],
        cli: "--backup-create",
        embedded: "—",
    },
];

/// The three ways this executable is invoked.
const SURFACES: [(&str, &str); 3] = [
    (
        "(no arguments)",
        "stdio MCP server; the vpx_* tools are only visible to an MCP client",
    ),
    (
        "--<flag> …",
        "vpx-mcp's own CLI, for example --doctor, --capabilities, --verify-table",
    ),
    (
        "<vpxtool command> …",
        "embedded VPXTool CLI, the commands `--help` lists (extractvbs, ls, romname, verify, …)",
    ),
];

/// Environment variables that gate writes.
const WRITE_GATES: [(&str, &str); 3] = [
    ("VPX_ENABLE_WRITES", "host opt-in for reviewed table writes"),
    (
        "VPX_ENABLE_SOURCE_WRITES",
        "host opt-in for source replacement (plan, approve, backup, replace)",
    ),
    (
        "VPX_ENABLE_PROJECT_WRITES",
        "host opt-in for project pipeline writes",
    ),
];

#[derive(Serialize)]
struct SurfaceRow {
    invocation: &'static str,
    meaning: &'static str,
}

#[derive(Serialize)]
struct TaskRow {
    task: &'static str,
    mcp_tools: Vec<&'static str>,
    /// MCP tools named by the static table that this build does not register.
    missing_mcp_tools: Vec<&'static str>,
    cli: &'static str,
    embedded_vpxtool: &'static str,
}

#[derive(Serialize)]
struct Capabilities {
    schema_version: u32,
    vpx_mcp_version: &'static str,
    embedded_vpxtool_version: &'static str,
    surfaces: Vec<SurfaceRow>,
    write_gates: Vec<SurfaceRow>,
    tasks: Vec<TaskRow>,
    /// Every tool the server registers in the full profile, sorted.
    mcp_tools: Vec<String>,
}

fn registered_tool_names() -> Vec<String> {
    let mut names: Vec<String> = server::registered_tools()
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    names.sort();
    names
}

fn capabilities() -> Capabilities {
    let registered = registered_tool_names();
    let tasks = TASKS
        .iter()
        .map(|task| {
            let missing = task
                .mcp
                .iter()
                .filter(|tool| !registered.iter().any(|name| name == *tool))
                .copied()
                .collect();
            TaskRow {
                task: task.task,
                mcp_tools: task.mcp.to_vec(),
                missing_mcp_tools: missing,
                cli: task.cli,
                embedded_vpxtool: task.embedded,
            }
        })
        .collect();
    Capabilities {
        schema_version: 1,
        vpx_mcp_version: env!("CARGO_PKG_VERSION"),
        embedded_vpxtool_version: vpxtool::cli::VERSION,
        surfaces: SURFACES
            .iter()
            .map(|(invocation, meaning)| SurfaceRow {
                invocation,
                meaning,
            })
            .collect(),
        write_gates: WRITE_GATES
            .iter()
            .map(|(invocation, meaning)| SurfaceRow {
                invocation,
                meaning,
            })
            .collect(),
        tasks,
        mcp_tools: registered,
    }
}

/// The short header printed before the embedded VPXTool help.
pub fn print_help_header() {
    println!(
        "vpx-mcp {} (embedded VPXTool {})",
        env!("CARGO_PKG_VERSION"),
        vpxtool::cli::VERSION
    );
    println!("MCP server, CLI and table tools for Visual Pinball (.vpx) files.");
    println!();
    println!("This executable has three surfaces:");
    for (invocation, meaning) in SURFACES {
        println!("  {invocation:<20} {meaning}");
    }
    println!();
    println!("Task table, write gates and the full list: vpx-mcp --capabilities");
    println!("Full CLI reference: docs/CLI_REFERENCE.md");
    println!("Writes need VPX_ENABLE_WRITES=1 and (for source changes)");
    println!("VPX_ENABLE_SOURCE_WRITES=1, a reviewed plan, explicit approval and VPX_OUTPUT_ROOT.");
    println!();
    println!("Embedded VPXTool commands:");
}

/// `vpx-mcp --capabilities [--json]`.
pub fn cli(args: &[OsString]) -> Result<()> {
    let json = match args {
        [] => false,
        [flag] if flag == "--json" => true,
        _ => bail!("--capabilities accepts only --json"),
    };
    let data = capabilities();
    if json {
        println!("{}", serde_json::to_string_pretty(&data)?);
        return Ok(());
    }
    println!(
        "vpx-mcp {} (embedded VPXTool {})",
        data.vpx_mcp_version, data.embedded_vpxtool_version
    );
    println!();
    println!("Surfaces of this executable");
    for surface in &data.surfaces {
        println!("  {:<20} {}", surface.invocation, surface.meaning);
    }
    println!();
    println!("Write gates (source writes also need a reviewed plan and approval)");
    for gate in &data.write_gates {
        println!("  {:<26} {}", gate.invocation, gate.meaning);
    }
    println!();
    println!("Task -> surface");
    println!(
        "  {:<34} {:<44} {:<26} {}",
        "Task", "MCP tool", "CLI", "Embedded VPXTool"
    );
    for task in &data.tasks {
        let mcp = if task.mcp_tools.is_empty() {
            "—".to_string()
        } else {
            task.mcp_tools.join(", ")
        };
        println!(
            "  {:<34} {:<44} {:<26} {}",
            task.task, mcp, task.cli, task.embedded_vpxtool
        );
        for missing in &task.missing_mcp_tools {
            println!("    note: {missing} is not registered in this build");
        }
    }
    println!();
    println!(
        "{} MCP tools are registered in the full profile; set VPX_TOOL_PROFILES to narrow them.",
        data.mcp_tools.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_task_names_a_registered_tool_or_a_cli_surface() {
        let registered = registered_tool_names();
        for task in TASKS {
            assert!(
                !task.mcp.is_empty() || task.cli != "—" || task.embedded != "—",
                "{} names no surface",
                task.task
            );
            for tool in task.mcp {
                assert!(
                    registered.iter().any(|name| name == tool),
                    "{} names an unregistered tool {tool}",
                    task.task
                );
            }
        }
    }

    #[test]
    fn capabilities_lists_three_surfaces() {
        let data = capabilities();
        assert_eq!(data.surfaces.len(), 3);
        assert!(!data.mcp_tools.is_empty());
    }

    #[test]
    fn capabilities_rejects_unknown_arguments() {
        assert!(cli(&[OsString::from("--deep")]).is_err());
        assert!(cli(&[]).is_ok());
    }
}
