//! Task-to-surface map for agents that cannot list MCP tools.
//!
//! An agent that only sees the command line finds the embedded VPXTool
//! commands and can miss the MCP tools and vpx-mcp's own `--flag` CLI. This
//! module prints the three surfaces, the write gates with the surface that
//! enforces each variable and a task table; the MCP column is checked against
//! the live tool registry so it cannot drift. The embedded VPXTool passthrough
//! is explicitly ungated.
use crate::{server, source_write};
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
            "vpx_extract_script",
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
        task: "inspect the raw CFB container streams",
        mcp: &["vpx_list_streams"],
        cli: "—",
        embedded: "ls --streams",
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
        task: "observe a player run (opt-in, gated MCP or CLI)",
        mcp: &["vpx_player_session_run"],
        cli: "--player-session (needs VPX_ENABLE_PLAYER_SESSION=1), --player-log, --window-capture",
        embedded: "capture",
    },
    Task {
        task: "run a display-less headless simulation (CLI only, opt-in)",
        mcp: &[],
        cli: "--headless-sim (needs VPX_ENABLE_HEADLESS_SIM=1; engine from VPX_PLAYER_EXE)",
        embedded: "—",
    },
    Task {
        task: "run headless simulation from MCP (gated runtime profile, off by default)",
        mcp: &[
            "vpx_headless_sim_run",
            "vpx_headless_sim_read",
            "vpx_headless_sim_validate",
        ],
        cli: "--headless-sim (CLI); MCP runtime tools need VPX_ENABLE_RUNTIME_MCP=1 and VPX_ENABLE_HEADLESS_SIM=1",
        embedded: "—",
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
        "embedded VPXTool CLI, the commands `--help` lists (extractvbs, ls, romname, verify, …); ungated by the write variables below (importvbs writes with none set)",
    ),
];

/// One write-gate variable, the surface that enforces it and what it allows.
struct WriteGate {
    variable: &'static str,
    surface: &'static str,
    summary: &'static str,
    scope: &'static str,
    pairs_with: &'static [&'static str],
}

/// Environment variables that gate writes, grouped by the surface that reads
/// them. The embedded VPXTool passthrough reads none of them.
const WRITE_GATES: &[WriteGate] = &[
    WriteGate {
        variable: "VPX_ENABLE_MCP_WRITES",
        surface: "MCP server, --script-replace apply and --script-edit apply",
        summary: "server opt-in for in-place source writes, paired with VPX_ENABLE_SOURCE_WRITES",
        scope: "Server-side in-place source replacement, restore and table creation (vpx_apply_source_edit, vpx_restore_backup, vpx_create_table) and the CLI --script-replace apply and --script-edit apply, which share the source-write gate. Both VPX_ENABLE_MCP_WRITES=1 and VPX_ENABLE_SOURCE_WRITES=1 are required; neither alone enables a source write.",
        pairs_with: &["VPX_ENABLE_SOURCE_WRITES"],
    },
    WriteGate {
        variable: "VPX_ENABLE_SOURCE_WRITES",
        surface: "MCP server, --script-replace apply and --script-edit apply",
        summary: "source-replacement opt-in, paired with VPX_ENABLE_MCP_WRITES",
        scope: "Paired with VPX_ENABLE_MCP_WRITES for in-place source writes (plan, approve, backup, replace); both must be exactly 1. This is not the local VPX_ENABLE_WRITES gate.",
        pairs_with: &["VPX_ENABLE_MCP_WRITES"],
    },
    WriteGate {
        variable: "VPX_ENABLE_WRITES",
        surface: "vpx-mcp CLI and MCP copy-apply tools",
        summary: "opt-in for local approval and copy-apply commands",
        scope: "Local approval, apply and discard commands (--approve-reviewed-plan, --apply-transaction, --discard-transaction, --editor-import apply|discard) and copy-apply MCP tools (vpx_changeset_apply, vpx_merge_apply, vpx_project_apply_import). Not a substitute for the paired MCP source-write flags.",
        pairs_with: &[],
    },
    WriteGate {
        variable: "VPX_ENABLE_PROJECT_WRITES",
        surface: "MCP server",
        summary: "host opt-in for project pipeline writes",
        scope: "Project initialization, extraction, assembly and working-copy creation. Never enables source-table replacement.",
        pairs_with: &[],
    },
];

/// The embedded VPXTool passthrough is not gated by any write variable.
const EMBEDDED_VPXTOOL_UNGATED: &str = "ungated: the embedded VPXTool passthrough (importvbs and other VPXTool commands) reads no VPX_ENABLE_* variable and writes with none of them set.";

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
struct WriteGateRow {
    variable: &'static str,
    /// Compatibility alias for schema-version-1 consumers.
    invocation: &'static str,
    surface: &'static str,
    /// Compatibility short summary for schema-version-1 consumers.
    meaning: &'static str,
    scope: &'static str,
    pairs_with: &'static [&'static str],
}

#[derive(Serialize)]
struct Capabilities {
    schema_version: u32,
    vpx_mcp_version: &'static str,
    embedded_vpxtool_version: &'static str,
    surfaces: Vec<SurfaceRow>,
    write_gates: Vec<WriteGateRow>,
    /// The embedded VPXTool passthrough does not enforce any write gate.
    embedded_vpxtool_ungated: bool,
    embedded_vpxtool_note: &'static str,
    tasks: Vec<TaskRow>,
    /// Every tool the server registers in the full profile, sorted.
    mcp_tools: Vec<String>,
    /// Configured versus unset VPX_* roots and their availability.
    environment: source_write::EnvironmentReport,
    /// Effective root/overlap-aware write gates (same shape as vpx_get_write_capabilities).
    effective_write_gates: source_write::WriteGatesReport,
    /// Available/blocked surfaces derived from the current environment.
    availability: source_write::AvailabilityReport,
    /// Large-script/asset root readiness.
    large_script_replacement: source_write::LargeScriptReplacement,
    /// Discovered project config and effective roots/tool profiles/write gates.
    project_config: crate::project_config::ProjectConfigReport,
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
    let table_root = std::env::var_os("VPX_TABLES_ROOT")
        .filter(|value| !value.is_empty())
        .map(std::path::PathBuf::from)
        .and_then(|root| dunce::canonicalize(&root).ok())
        .filter(|root| root.is_dir());
    let source_caps = source_write::capabilities(table_root.as_deref());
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
            .map(|gate| WriteGateRow {
                variable: gate.variable,
                invocation: gate.variable,
                surface: gate.surface,
                meaning: gate.summary,
                scope: gate.scope,
                pairs_with: gate.pairs_with,
            })
            .collect(),
        embedded_vpxtool_ungated: true,
        embedded_vpxtool_note: EMBEDDED_VPXTOOL_UNGATED,
        tasks,
        mcp_tools: registered,
        environment: source_caps.environment.clone(),
        effective_write_gates: source_caps.write_gates,
        availability: source_caps.availability,
        large_script_replacement: source_caps.large_script_replacement,
        project_config: crate::project_config::report_current_dir(),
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
    println!(
        "Task table and write gates: vpx-mcp --capabilities (machine-readable: vpx-mcp --capabilities --json)"
    );
    println!("Task quickstart: vpx-mcp --tasks (one-line recipes for common jobs)");
    println!("Full CLI reference: docs/CLI_REFERENCE.md (in the packaged docs/ folder)");
    println!("Project and issues: https://github.com/ajbergh/vpx-mcp");
    println!(
        "Write gates apply per surface: MCP source writes (and --script-replace apply/--script-edit apply)"
    );
    println!(
        "need VPX_ENABLE_MCP_WRITES=1 and VPX_ENABLE_SOURCE_WRITES=1 (plus a reviewed plan, approval and VPX_OUTPUT_ROOT);"
    );
    println!("local approval/copy commands need VPX_ENABLE_WRITES=1; project artifacts need");
    println!("VPX_ENABLE_PROJECT_WRITES=1. The embedded VPXTool commands below are ungated:");
    println!("importvbs writes a table with none of these variables set.");

    println!(
        "MCP runtime tools (runtime profile) are off by default and require VPX_ENABLE_RUNTIME_MCP=1 plus VPX_ENABLE_HEADLESS_SIM=1 for the three headless tools or VPX_ENABLE_PLAYER_SESSION=1 for vpx_player_session_run."
    );
    println!();
    println!("Embedded VPXTool commands:");
}

/// `vpx-mcp --tasks [--json]`: short task-oriented recipes from the same
/// table `--capabilities` uses, so the MCP column cannot drift from the live
/// registry.
pub fn tasks_cli(args: &[OsString]) -> Result<()> {
    let json = match args {
        [] => false,
        [flag] if flag == "--json" => true,
        _ => bail!("--tasks accepts only --json"),
    };
    let data = capabilities();
    if json {
        let value = serde_json::json!({
            "schema_version": 1,
            "tasks": data.tasks.iter().map(|task| serde_json::json!({
                "task": task.task,
                "mcp_tools": task.mcp_tools,
                "missing_mcp_tools": task.missing_mcp_tools,
                "cli": task.cli,
                "embedded_vpxtool": task.embedded_vpxtool,
            })).collect::<Vec<_>>(),
        });
        println!("{}", serde_json::to_string_pretty(&value)?);
        return Ok(());
    }
    println!("vpx-mcp task quickstart (use --tasks --json for the same table as JSON)");
    println!();
    for task in &data.tasks {
        println!("{}", task.task);
        if !task.cli.is_empty() && task.cli != "—" {
            println!("  CLI:      {}", task.cli);
        }
        if !task.mcp_tools.is_empty() {
            println!("  MCP:      {}", task.mcp_tools.join(", "));
        }
        if !task.embedded_vpxtool.is_empty() && task.embedded_vpxtool != "—" {
            println!("  embedded: {}", task.embedded_vpxtool);
        }
    }
    println!();
    println!("Task table with write gates: vpx-mcp --capabilities");
    println!("Full CLI reference: docs/CLI_REFERENCE.md");
    Ok(())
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
    println!("Write gates by surface (source writes also need a reviewed plan and approval)");
    for gate in &data.write_gates {
        println!("  {:<26} {}", gate.variable, gate.surface);
        println!("    {}", gate.scope);
        if !gate.pairs_with.is_empty() {
            println!("    pairs with: {}", gate.pairs_with.join(", "));
        }
    }
    println!(
        "  {:<26} {}",
        "embedded VPXTool", data.embedded_vpxtool_note
    );
    println!();
    println!("Environment roots (configured vs unset)");
    for root in &data.environment.roots {
        println!(
            "  {:<20} {:<11} configured={} available={}",
            root.variable, root.status, root.configured, root.available
        );
        if !root.available
            && let Some(remedy) = &root.remedy
        {
            println!("    {remedy}");
        }
    }
    println!();
    println!(
        "Project config: {}",
        data.project_config
            .config_file
            .as_deref()
            .unwrap_or("none discovered")
    );
    for root in &data.project_config.effective_roots {
        println!(
            "  {:<20} {:<11} source={} path={}",
            root.key,
            if root.path.is_some() {
                "configured"
            } else {
                "unset"
            },
            root.source,
            root.path.as_deref().unwrap_or("-")
        );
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

    #[test]
    fn write_gates_name_every_variable_surface_and_the_ungated_passthrough() {
        let data = capabilities();
        let variables: Vec<&str> = data.write_gates.iter().map(|gate| gate.variable).collect();
        assert_eq!(
            variables,
            [
                "VPX_ENABLE_MCP_WRITES",
                "VPX_ENABLE_SOURCE_WRITES",
                "VPX_ENABLE_WRITES",
                "VPX_ENABLE_PROJECT_WRITES",
            ]
        );
        for gate in &data.write_gates {
            assert!(!gate.surface.is_empty(), "{} has no surface", gate.variable);
            assert!(!gate.scope.is_empty(), "{} has no scope", gate.variable);
        }
        let mcp = &data.write_gates[0];
        assert_eq!(mcp.pairs_with, ["VPX_ENABLE_SOURCE_WRITES"]);
        let source = &data.write_gates[1];
        assert_eq!(source.pairs_with, ["VPX_ENABLE_MCP_WRITES"]);
        assert!(data.embedded_vpxtool_ungated);
        assert!(data.embedded_vpxtool_note.contains("ungated"));
        assert!(data.embedded_vpxtool_note.contains("importvbs"));
    }
}
