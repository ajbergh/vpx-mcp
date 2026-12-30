//! Opt-in source replacement using the existing verified copy engines.
//! Cooperating writers use an exclusive marker; external editors must be closed.
use crate::{
    apply_asset, apply_plan, asset_plan,
    change_plan::{self, Fingerprint},
    transaction::{self, ReviewedPlan},
    workspace::Workspace,
};
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    env,
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct LargeScriptReplacement {
    /// True when VPX_ASSETS_ROOT and VPX_OUTPUT_ROOT are set to existing,
    /// disjoint directories and large-script replacement planning can run.
    pub ready: bool,
    pub assets_root: Option<String>,
    pub output_root: Option<String>,
    /// Missing or invalid environment variable / overlap, when not ready.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issue: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remedy: Option<String>,
}

/// One configured or unset environment root, reported without requiring the
/// caller to probe several tools. `path` is omitted by doctor's redacted view.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct EnvironmentRoot {
    pub variable: String,
    pub configured: bool,
    pub available: bool,
    /// One of `available`, `unset`, `unavailable` or `overlap`.
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issue: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remedy: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct EnvironmentReport {
    pub roots: Vec<EnvironmentRoot>,
    pub configured: Vec<String>,
    pub unset: Vec<String>,
    pub unavailable: Vec<String>,
    pub notes: Vec<String>,
}

impl EnvironmentReport {
    pub fn root(&self, variable: &str) -> Option<&EnvironmentRoot> {
        self.roots.iter().find(|root| root.variable == variable)
    }

    /// Removes configured absolute paths for startup-independent doctor output.
    pub fn redacted(mut self) -> Self {
        for root in &mut self.roots {
            root.path = None;
        }
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WriteGateEntry {
    pub variable: String,
    pub enabled: bool,
    pub surface: String,
    pub scope: String,
    pub pairs_with: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WriteGatesReport {
    pub mcp_writes_enabled: bool,
    pub source_writes_opt_in: bool,
    pub effective_source_writes: bool,
    pub local_writes_enabled: bool,
    pub project_writes_enabled: bool,
    pub embedded_vpxtool_ungated: bool,
    pub embedded_vpxtool_note: String,
    pub gates: Vec<WriteGateEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AvailabilitySurface {
    pub surface: String,
    pub available: bool,
    /// One of `available` or `blocked`.
    pub status: String,
    pub ungated: bool,
    pub requires: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remedy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AvailabilityReport {
    pub surfaces: Vec<AvailabilitySurface>,
    pub available: Vec<String>,
    pub blocked: Vec<String>,
    pub ungated: Vec<String>,
}

const EMBEDDED_VPXTOOL_UNGATED_NOTE: &str = "ungated: the embedded VPXTool passthrough (importvbs, extract, assemble, verify and other VPXTool commands) reads no VPX_ENABLE_* variable and works without VPX_* roots.";

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Capabilities {
    pub schema_version: u32,
    pub source_writes_enabled: bool,
    pub backup_required: bool,
    pub requires_reviewed_plan_id: bool,
    pub requires_explicit_confirmation: bool,
    pub worker_deadline_seconds: u64,
    pub modes: Vec<String>,
    /// Readiness of VPX_ASSETS_ROOT / VPX_OUTPUT_ROOT for large-script
    /// replacement planning and asset operations.
    pub large_script_replacement: LargeScriptReplacement,
    /// Configured versus unset roots and their availability.
    pub environment: EnvironmentReport,
    /// Effective write gates per surface, including the ungated embedded CLI.
    pub write_gates: WriteGatesReport,
    /// Available and blocked tool surfaces derived from the current environment.
    pub availability: AvailabilityReport,
}

pub(crate) fn enabled() -> bool {
    env::var("VPX_ENABLE_MCP_WRITES").ok().as_deref() == Some("1")
        && env::var("VPX_ENABLE_SOURCE_WRITES").ok().as_deref() == Some("1")
}

pub(crate) fn output_root(root: &Path) -> Result<PathBuf> {
    let configured = PathBuf::from(
        env::var_os("VPX_OUTPUT_ROOT").context("Set VPX_OUTPUT_ROOT for mandatory backups")?,
    );
    apply_plan::output_directory(root, &configured)
}

/// Reports whether external asset and large-script replacement planning has
/// the required environment: an existing VPX_ASSETS_ROOT disjoint from an
/// existing VPX_OUTPUT_ROOT.
pub fn large_script_replacement(root: Option<&Path>) -> LargeScriptReplacement {
    let assets_env = env::var_os("VPX_ASSETS_ROOT")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    let output_env = env::var_os("VPX_OUTPUT_ROOT")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    let mut readiness = LargeScriptReplacement {
        ready: false,
        assets_root: assets_env.as_ref().map(|path| path.display().to_string()),
        output_root: output_env.as_ref().map(|path| path.display().to_string()),
        issue: None,
        remedy: None,
    };
    let Some(assets_path) = assets_env else {
        readiness.issue = Some("VPX_ASSETS_ROOT is not set".into());
        readiness.remedy = Some(
            "Set VPX_ASSETS_ROOT to an existing directory disjoint from VPX_OUTPUT_ROOT, for example a sibling vpx-assets folder. Run `vpx-mcp --doctor` to check readiness.".into(),
        );
        return readiness;
    };
    let assets = match dunce::canonicalize(&assets_path) {
        Ok(path) if path.is_dir() => path,
        _ => {
            readiness.issue = Some(format!(
                "VPX_ASSETS_ROOT ({}) is not an existing directory",
                assets_path.display()
            ));
            readiness.remedy = Some(
                "Create the directory and point VPX_ASSETS_ROOT at it, outside VPX_OUTPUT_ROOT."
                    .into(),
            );
            return readiness;
        }
    };
    let Some(output_path) = output_env else {
        readiness.issue = Some("VPX_OUTPUT_ROOT is not set".into());
        readiness.remedy = Some(
            "Set VPX_OUTPUT_ROOT to an existing directory disjoint from VPX_TABLES_ROOT and VPX_ASSETS_ROOT.".into(),
        );
        return readiness;
    };
    let output = match dunce::canonicalize(&output_path) {
        Ok(path) if path.is_dir() => path,
        _ => {
            readiness.issue = Some(format!(
                "VPX_OUTPUT_ROOT ({}) is not an existing directory",
                output_path.display()
            ));
            readiness.remedy = Some(
                "Create the directory and point VPX_OUTPUT_ROOT at it, disjoint from the tables and assets roots.".into(),
            );
            return readiness;
        }
    };
    if root.is_some_and(|root| {
        dunce::canonicalize(root)
            .is_ok_and(|source| output.starts_with(&source) || source.starts_with(&output))
    }) {
        readiness.issue = Some(format!(
            "VPX_OUTPUT_ROOT ({}) overlaps VPX_TABLES_ROOT",
            output.display()
        ));
        readiness.remedy =
            Some("Move VPX_OUTPUT_ROOT to a separate directory outside VPX_TABLES_ROOT.".into());
        return readiness;
    }
    if assets == output || assets.starts_with(&output) || output.starts_with(&assets) {
        readiness.issue = Some(format!(
            "VPX_ASSETS_ROOT ({}) must be disjoint from VPX_OUTPUT_ROOT ({})",
            assets.display(),
            output.display()
        ));
        readiness.remedy = Some(format!(
            "Move one of the roots so they do not overlap; for example use {} and {}.",
            assets.display(),
            output.join("output").display()
        ));
        return readiness;
    }
    readiness.ready = true;
    readiness
}

fn configured_root(variable: &str) -> Option<PathBuf> {
    env::var_os(variable)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn canonical_directory(path: &Path) -> Option<PathBuf> {
    dunce::canonicalize(path).ok().filter(|path| path.is_dir())
}

fn roots_overlap(first: &Path, second: &Path) -> bool {
    first == second || first.starts_with(second) || second.starts_with(first)
}

fn root_status(
    variable: &str,
    configured: Option<&Path>,
    canonical: Option<&Path>,
    unset_remedy: &str,
    invalid_remedy: &str,
) -> EnvironmentRoot {
    let path = configured.map(|path| path.display().to_string());
    match (configured, canonical) {
        (None, _) => EnvironmentRoot {
            variable: variable.into(),
            configured: false,
            available: false,
            status: "unset".into(),
            path: None,
            issue: Some(format!("{variable} is not set")),
            remedy: Some(unset_remedy.into()),
        },
        (Some(_), Some(_)) => EnvironmentRoot {
            variable: variable.into(),
            configured: true,
            available: true,
            status: "available".into(),
            path,
            issue: None,
            remedy: None,
        },
        (Some(_), None) => EnvironmentRoot {
            variable: variable.into(),
            configured: true,
            available: false,
            status: "unavailable".into(),
            path,
            issue: Some(format!("{variable} is not an existing readable directory")),
            remedy: Some(invalid_remedy.into()),
        },
    }
}

fn mark_unavailable(root: &mut EnvironmentRoot, status: &str, issue: &str, remedy: &str) {
    root.available = false;
    root.status = status.into();
    root.issue = Some(issue.into());
    root.remedy = Some(remedy.into());
}

/// Environment root report shared by `vpx_get_write_capabilities` and a
/// redacted `--doctor` view.
pub fn environment_report() -> EnvironmentReport {
    let tables_env = configured_root("VPX_TABLES_ROOT");
    let projects_env = configured_root("VPX_PROJECTS_ROOT");
    let assets_env = configured_root("VPX_ASSETS_ROOT");
    let output_env = configured_root("VPX_OUTPUT_ROOT");
    let tables = tables_env.as_deref().and_then(canonical_directory);
    let projects = projects_env.as_deref().and_then(canonical_directory);
    let assets = assets_env.as_deref().and_then(canonical_directory);
    let output = output_env.as_deref().and_then(canonical_directory);

    let table_root = root_status(
        "VPX_TABLES_ROOT",
        tables_env.as_deref(),
        tables.as_deref(),
        "Set VPX_TABLES_ROOT to an existing readable table directory before starting the MCP server or calling rooted table tools.",
        "Point VPX_TABLES_ROOT at an existing readable table directory.",
    );
    let mut projects_root = root_status(
        "VPX_PROJECTS_ROOT",
        projects_env.as_deref(),
        projects.as_deref(),
        "Set VPX_PROJECTS_ROOT to an existing directory separate from VPX_TABLES_ROOT to enable the Project tools; call vpx_get_write_capabilities or run --doctor after configuring it.",
        "Point VPX_PROJECTS_ROOT at an existing directory separate from VPX_TABLES_ROOT.",
    );
    let mut assets_root = root_status(
        "VPX_ASSETS_ROOT",
        assets_env.as_deref(),
        assets.as_deref(),
        "Set VPX_ASSETS_ROOT to an existing directory disjoint from VPX_OUTPUT_ROOT (for example a sibling assets folder) to enable asset and large-script replacement planning.",
        "Point VPX_ASSETS_ROOT at an existing directory disjoint from VPX_OUTPUT_ROOT.",
    );
    let mut output_root = root_status(
        "VPX_OUTPUT_ROOT",
        output_env.as_deref(),
        output.as_deref(),
        "Set VPX_OUTPUT_ROOT to an existing directory disjoint from VPX_TABLES_ROOT and VPX_ASSETS_ROOT for backups, reviewed outputs and asset operations.",
        "Point VPX_OUTPUT_ROOT at an existing directory disjoint from VPX_TABLES_ROOT and VPX_ASSETS_ROOT.",
    );

    if projects_root.available
        && table_root.available
        && let (Some(projects), Some(tables)) = (projects.as_deref(), tables.as_deref())
        && roots_overlap(projects, tables)
    {
        mark_unavailable(
            &mut projects_root,
            "overlap",
            "VPX_PROJECTS_ROOT overlaps VPX_TABLES_ROOT",
            "Move VPX_PROJECTS_ROOT to a separate directory outside VPX_TABLES_ROOT.",
        );
    }
    if projects_root.available
        && output_root.available
        && let (Some(projects), Some(output)) = (projects.as_deref(), output.as_deref())
        && roots_overlap(projects, output)
    {
        mark_unavailable(
            &mut projects_root,
            "overlap",
            "VPX_PROJECTS_ROOT overlaps VPX_OUTPUT_ROOT",
            "Move VPX_PROJECTS_ROOT to a separate directory outside VPX_OUTPUT_ROOT.",
        );
    }
    if projects_root.available
        && assets_root.available
        && let (Some(projects), Some(assets)) = (projects.as_deref(), assets.as_deref())
        && roots_overlap(projects, assets)
    {
        mark_unavailable(
            &mut projects_root,
            "overlap",
            "VPX_PROJECTS_ROOT overlaps VPX_ASSETS_ROOT",
            "Move VPX_PROJECTS_ROOT to a separate directory outside VPX_ASSETS_ROOT.",
        );
    }
    if output_root.available
        && table_root.available
        && let (Some(output), Some(tables)) = (output.as_deref(), tables.as_deref())
        && roots_overlap(output, tables)
    {
        mark_unavailable(
            &mut output_root,
            "overlap",
            "VPX_OUTPUT_ROOT overlaps VPX_TABLES_ROOT",
            "Move VPX_OUTPUT_ROOT to a separate directory outside VPX_TABLES_ROOT.",
        );
    }
    if assets_root.available
        && output_root.available
        && let (Some(assets), Some(output)) = (assets.as_deref(), output.as_deref())
        && roots_overlap(assets, output)
    {
        mark_unavailable(
            &mut assets_root,
            "overlap",
            "VPX_ASSETS_ROOT overlaps VPX_OUTPUT_ROOT",
            "Move VPX_ASSETS_ROOT and VPX_OUTPUT_ROOT so they do not overlap.",
        );
    }
    let roots = vec![table_root, projects_root, assets_root, output_root];
    let configured = roots
        .iter()
        .filter(|root| root.configured)
        .map(|root| root.variable.clone())
        .collect();
    let unset = roots
        .iter()
        .filter(|root| !root.configured)
        .map(|root| root.variable.clone())
        .collect();
    let unavailable = roots
        .iter()
        .filter(|root| root.configured && !root.available)
        .map(|root| root.variable.clone())
        .collect();
    EnvironmentReport {
        roots,
        configured,
        unset,
        unavailable,
        notes: vec![
            "Rooted MCP table tools require an available VPX_TABLES_ROOT; the embedded VPXTool passthrough works with no roots set.".into(),
        ],
    }
}

fn gate_enabled(variable: &str) -> bool {
    env::var(variable).ok().as_deref() == Some("1")
}

fn write_gates(active: bool) -> WriteGatesReport {
    let mcp_writes = gate_enabled("VPX_ENABLE_MCP_WRITES");
    let source_writes = gate_enabled("VPX_ENABLE_SOURCE_WRITES");
    let local_writes = gate_enabled("VPX_ENABLE_WRITES");
    let project_writes = gate_enabled("VPX_ENABLE_PROJECT_WRITES");
    WriteGatesReport {
        mcp_writes_enabled: mcp_writes,
        source_writes_opt_in: source_writes,
        effective_source_writes: active,
        local_writes_enabled: local_writes,
        project_writes_enabled: project_writes,
        embedded_vpxtool_ungated: true,
        embedded_vpxtool_note: EMBEDDED_VPXTOOL_UNGATED_NOTE.into(),
        gates: vec![
            WriteGateEntry {
                variable: "VPX_ENABLE_MCP_WRITES".into(),
                enabled: mcp_writes,
                surface: "MCP server, --script-replace apply and --script-edit apply".into(),
                scope: "Server-side in-place source replacement, restore and table creation; paired with VPX_ENABLE_SOURCE_WRITES and requires an available VPX_OUTPUT_ROOT.".into(),
                pairs_with: vec!["VPX_ENABLE_SOURCE_WRITES".into()],
            },
            WriteGateEntry {
                variable: "VPX_ENABLE_SOURCE_WRITES".into(),
                enabled: source_writes,
                surface: "MCP server, --script-replace apply and --script-edit apply".into(),
                scope: "Source replacement opt-in paired with VPX_ENABLE_MCP_WRITES; both must be exactly 1.".into(),
                pairs_with: vec!["VPX_ENABLE_MCP_WRITES".into()],
            },
            WriteGateEntry {
                variable: "VPX_ENABLE_WRITES".into(),
                enabled: local_writes,
                surface: "vpx-mcp CLI and MCP copy-apply tools".into(),
                scope: "Local approval, copy-apply and editor-import publication commands; not a substitute for the paired MCP source-write flags.".into(),
                pairs_with: vec![],
            },
            WriteGateEntry {
                variable: "VPX_ENABLE_PROJECT_WRITES".into(),
                enabled: project_writes,
                surface: "MCP server".into(),
                scope: "Project initialization, extraction, assembly and working-copy creation; never enables source-table replacement.".into(),
                pairs_with: vec![],
            },
        ],
    }
}

fn surface(
    name: &str,
    available: bool,
    ungated: bool,
    requires: &[&str],
    reason: Option<String>,
    remedy: Option<String>,
    note: Option<String>,
) -> AvailabilitySurface {
    AvailabilitySurface {
        surface: name.into(),
        available,
        status: if available { "available" } else { "blocked" }.into(),
        ungated,
        requires: requires.iter().map(|item| (*item).into()).collect(),
        reason,
        remedy,
        note,
    }
}

fn availability(
    environment: &EnvironmentReport,
    large_script: &LargeScriptReplacement,
    active: bool,
    gates: &WriteGatesReport,
) -> AvailabilityReport {
    let table = environment.root("VPX_TABLES_ROOT").cloned();
    let projects = environment.root("VPX_PROJECTS_ROOT").cloned();
    let assets = environment.root("VPX_ASSETS_ROOT").cloned();
    let output = environment.root("VPX_OUTPUT_ROOT").cloned();
    let table_ok = table.as_ref().is_some_and(|root| root.available);
    let projects_ok = projects.as_ref().is_some_and(|root| root.available);
    let assets_ok = assets.as_ref().is_some_and(|root| root.available);
    let output_ok = output.as_ref().is_some_and(|root| root.available);
    let project_reads = table_ok && projects_ok;

    let table_reason = table.as_ref().and_then(|root| root.issue.clone());
    let table_remedy = table.as_ref().and_then(|root| root.remedy.clone());
    let projects_reason = projects.as_ref().and_then(|root| root.issue.clone());
    let output_reason = output.as_ref().and_then(|root| root.issue.clone());

    let source_reason = if !gates.mcp_writes_enabled {
        Some("VPX_ENABLE_MCP_WRITES is not set to 1".to_string())
    } else if !gates.source_writes_opt_in {
        Some("VPX_ENABLE_SOURCE_WRITES is not set to 1".to_string())
    } else if !table_ok {
        table_reason.clone()
    } else if !output_ok {
        output_reason.clone()
    } else {
        None
    };
    let source_remedy = if source_reason.is_some() {
        Some("Set VPX_ENABLE_MCP_WRITES=1 and VPX_ENABLE_SOURCE_WRITES=1, configure an available VPX_TABLES_ROOT and a disjoint VPX_OUTPUT_ROOT, then use a reviewed plan with explicit confirmation.".into())
    } else {
        None
    };
    let project_reason = if !projects_ok {
        projects_reason.clone()
    } else if !table_ok {
        table_reason.clone()
    } else {
        None
    };
    let project_remedy = if project_reason.is_some() {
        Some("Configure VPX_TABLES_ROOT and an existing VPX_PROJECTS_ROOT separate from it, then restart the MCP server; call vpx_get_write_capabilities or run --doctor to recheck.".into())
    } else {
        None
    };
    let project_writes_reason = if !project_reads {
        project_reason.clone()
    } else if !gates.project_writes_enabled {
        Some("VPX_ENABLE_PROJECT_WRITES is not set to 1".to_string())
    } else {
        None
    };
    let project_writes_remedy = if project_writes_reason.is_some() {
        Some("Configure the Project roots and set VPX_ENABLE_PROJECT_WRITES=1 to enable Project initialization, extraction, assembly and working copies.".into())
    } else {
        None
    };
    let working_copy_reason = if !project_reads {
        project_reason.clone()
    } else if !gates.project_writes_enabled {
        Some("VPX_ENABLE_PROJECT_WRITES is not set to 1".to_string())
    } else if !output_ok {
        output_reason.clone()
    } else {
        None
    };
    let working_copy_remedy = if working_copy_reason.is_some() {
        Some("Configure the Project roots, set VPX_ENABLE_PROJECT_WRITES=1 and set VPX_OUTPUT_ROOT to an existing directory disjoint from the Table and Project roots.".into())
    } else {
        None
    };
    let assemble_projects_available = gates.local_writes_enabled && projects_ok && output_ok;
    let assemble_projects_reason = if !gates.local_writes_enabled {
        Some("VPX_ENABLE_WRITES is not set to 1".to_string())
    } else if !projects_ok {
        projects_reason
            .clone()
            .or_else(|| Some("VPX_PROJECTS_ROOT is not available".into()))
    } else if !output_ok {
        output_reason.clone()
    } else {
        None
    };
    let assemble_projects_remedy = if assemble_projects_reason.is_some() {
        Some("Set VPX_ENABLE_WRITES=1 and configure an available VPX_PROJECTS_ROOT and disjoint VPX_OUTPUT_ROOT for vpx_apply_assemble_tree root=projects.".into())
    } else {
        None
    };
    let assets_reason = assets.as_ref().and_then(|root| root.issue.clone());
    let assets_remedy = assets.as_ref().and_then(|root| root.remedy.clone());
    let assemble_assets_available = gates.local_writes_enabled && assets_ok && output_ok;
    let assemble_assets_reason = if !gates.local_writes_enabled {
        Some("VPX_ENABLE_WRITES is not set to 1".to_string())
    } else if !assets_ok {
        assets_reason
    } else if !output_ok {
        output_reason.clone()
    } else {
        None
    };
    let assemble_assets_remedy = if assemble_assets_reason.is_some() {
        Some(assets_remedy.unwrap_or_else(|| {
            "Set VPX_ENABLE_WRITES=1 and configure an available VPX_ASSETS_ROOT and disjoint VPX_OUTPUT_ROOT for vpx_apply_assemble_tree root=assets.".into()
        }))
    } else {
        None
    };
    let local_apply_available = gates.local_writes_enabled && table_ok && output_ok;
    let local_reason = if !gates.local_writes_enabled {
        Some("VPX_ENABLE_WRITES is not set to 1".to_string())
    } else if !table_ok {
        table_reason.clone()
    } else if !output_ok {
        output_reason.clone()
    } else {
        None
    };
    let local_remedy = if local_reason.is_some() {
        Some("Set VPX_ENABLE_WRITES=1 and configure available VPX_TABLES_ROOT and VPX_OUTPUT_ROOT directories for local approval and copy-apply tools.".into())
    } else {
        None
    };

    let surfaces = vec![
        surface(
            "embedded_vpxtool_passthrough",
            true,
            true,
            &[],
            None,
            None,
            Some(EMBEDDED_VPXTOOL_UNGATED_NOTE.into()),
        ),
        surface(
            "mcp_table_reads",
            table_ok,
            false,
            &["VPX_TABLES_ROOT"],
            if table_ok { None } else { table_reason.clone() },
            if table_ok { None } else { table_remedy.clone() },
            Some("Independent read calls queue for one of the bounded worker/backend slots instead of failing immediately.".into()),
        ),
        surface(
            "mcp_source_writes",
            active,
            false,
            &[
                "VPX_ENABLE_MCP_WRITES=1",
                "VPX_ENABLE_SOURCE_WRITES=1",
                "VPX_TABLES_ROOT",
                "VPX_OUTPUT_ROOT",
            ],
            source_reason,
            source_remedy,
            None,
        ),
        surface(
            "mcp_asset_and_large_script_planning",
            large_script.ready && table_ok,
            false,
            &["VPX_TABLES_ROOT", "VPX_ASSETS_ROOT", "VPX_OUTPUT_ROOT"],
            if !table_ok {
                table_reason.clone()
            } else if large_script.ready {
                None
            } else {
                large_script.issue.clone()
            },
            if !table_ok {
                table_remedy.clone()
            } else if large_script.ready {
                None
            } else {
                large_script.remedy.clone()
            },
            None,
        ),
        surface(
            "mcp_project_reads",
            project_reads,
            false,
            &["VPX_TABLES_ROOT", "VPX_PROJECTS_ROOT"],
            if project_reads {
                None
            } else {
                project_reason.clone()
            },
            if project_reads {
                None
            } else {
                project_remedy.clone()
            },
            None,
        ),
        surface(
            "mcp_project_writes",
            project_reads && gates.project_writes_enabled,
            false,
            &[
                "VPX_TABLES_ROOT",
                "VPX_PROJECTS_ROOT",
                "VPX_ENABLE_PROJECT_WRITES=1",
            ],
            if project_reads && gates.project_writes_enabled {
                None
            } else {
                project_writes_reason
            },
            if project_reads && gates.project_writes_enabled {
                None
            } else {
                project_writes_remedy
            },
            None,
        ),
        surface(
            "mcp_project_working_copies",
            project_reads && gates.project_writes_enabled && output_ok,
            false,
            &[
                "VPX_TABLES_ROOT",
                "VPX_PROJECTS_ROOT",
                "VPX_OUTPUT_ROOT",
                "VPX_ENABLE_PROJECT_WRITES=1",
            ],
            if project_reads && gates.project_writes_enabled && output_ok {
                None
            } else {
                working_copy_reason
            },
            if project_reads && gates.project_writes_enabled && output_ok {
                None
            } else {
                working_copy_remedy
            },
            None,
        ),
        surface(
            "mcp_assemble_tree_projects",
            assemble_projects_available,
            false,
            &["VPX_ENABLE_WRITES=1", "VPX_PROJECTS_ROOT", "VPX_OUTPUT_ROOT"],
            if assemble_projects_available {
                None
            } else {
                assemble_projects_reason
            },
            if assemble_projects_available {
                None
            } else {
                assemble_projects_remedy
            },
            Some("vpx_apply_assemble_tree with root=projects (default); does not require VPX_TABLES_ROOT.".into()),
        ),
        surface(
            "mcp_assemble_tree_assets",
            assemble_assets_available,
            false,
            &["VPX_ENABLE_WRITES=1", "VPX_ASSETS_ROOT", "VPX_OUTPUT_ROOT"],
            if assemble_assets_available {
                None
            } else {
                assemble_assets_reason
            },
            if assemble_assets_available {
                None
            } else {
                assemble_assets_remedy
            },
            Some("vpx_apply_assemble_tree with root=assets; does not require VPX_TABLES_ROOT.".into()),
        ),
        surface(
            "mcp_local_approval_and_copy_apply",
            local_apply_available,
            false,
            &["VPX_ENABLE_WRITES=1", "VPX_TABLES_ROOT", "VPX_OUTPUT_ROOT"],
            if local_apply_available {
                None
            } else {
                local_reason
            },
            if local_apply_available {
                None
            } else {
                local_remedy
            },
            None,
        ),
    ];
    let available = surfaces
        .iter()
        .filter(|surface| surface.available)
        .map(|surface| surface.surface.clone())
        .collect();
    let blocked = surfaces
        .iter()
        .filter(|surface| !surface.available)
        .map(|surface| surface.surface.clone())
        .collect();
    let ungated = surfaces
        .iter()
        .filter(|surface| surface.ungated)
        .map(|surface| surface.surface.clone())
        .collect();
    AvailabilityReport {
        surfaces,
        available,
        blocked,
        ungated,
    }
}

pub(crate) fn capabilities(root: Option<&Path>) -> Capabilities {
    let environment = environment_report();
    let active = enabled() && root.is_some_and(|root| output_root(root).is_ok());
    let large_script_replacement = large_script_replacement(root);
    let gates = write_gates(active);
    let availability = availability(&environment, &large_script_replacement, active, &gates);
    Capabilities {
        schema_version: 1,
        source_writes_enabled: active,
        backup_required: true,
        requires_reviewed_plan_id: true,
        requires_explicit_confirmation: true,
        worker_deadline_seconds: 600,
        modes: if active {
            vec![
                "replace_source_with_backup".into(),
                "restore_backup".into(),
                "create_minimal_table".into(),
            ]
        } else {
            vec![]
        },
        large_script_replacement,
        environment,
        write_gates: gates,
        availability,
    }
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    pub plan: ReviewedPlan,
    pub reviewed_plan_id: String,
    /// Explicitly acknowledges replacing the source path rather than a separate copy.
    pub confirm_source_write: bool,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Receipt {
    pub schema_version: u32,
    pub operation: String,
    pub plan_id: String,
    pub source_path: String,
    pub original: Fingerprint,
    pub updated: Fingerprint,
    /// Relative directory under VPX_OUTPUT_ROOT, containing original.vpx,
    /// candidate.vpx and prepublication.json. Retained for manual recovery.
    pub backup_directory: String,
    pub source_replaced: bool,
    pub candidate_verified: bool,
    pub runtime_tested: bool,
}

#[derive(Serialize)]
struct Evidence<'a> {
    schema_version: u32,
    source_path: &'a str,
    source_root: &'a Path,
    plan_id: &'a str,
    original: &'a Fingerprint,
    candidate: &'a Fingerprint,
    copy_receipt: &'a Value,
    created_at_unix_seconds: u64,
}

pub(crate) struct SourceLock {
    path: PathBuf,
    file: Option<File>,
}
impl SourceLock {
    pub(crate) fn acquire(source: &Path) -> Result<Self> {
        let mut name = OsString::from(".");
        name.push(source.file_name().context("Missing source filename")?);
        name.push(".vpx-mcp-write.lock");
        let path = source.parent().context("Missing parent")?.join(name);
        let file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&path)
            .context("Source write lock exists or could not be created; inspect the lock file PID (a killed or crashed worker can leave a stale lock) before retrying")?;
        let mut lock = Self {
            path,
            file: Some(file),
        };
        let file = lock.file.as_mut().context("Lock handle missing")?;
        writeln!(file, "pid={}", std::process::id())?;
        file.sync_all()?;
        Ok(lock)
    }
}
impl Drop for SourceLock {
    fn drop(&mut self) {
        drop(self.file.take());
        let _ = fs::remove_file(&self.path);
    }
}

pub(crate) fn copy_sync(source: &Path, destination: &mut File) -> Result<()> {
    let mut input = File::open(source)?;
    io::copy(&mut input, destination)?;
    destination.flush()?;
    destination.sync_all()?;
    Ok(())
}

pub(crate) fn apply_from_env(root: &Path, relative: &str, req: &Request) -> Result<Receipt> {
    if !enabled() {
        bail!("Source writes disabled; explicitly enable both MCP and source writes");
    }
    let output = output_root(root)?;
    let assets = if req.plan.needs_assets() {
        Some(asset_plan::configured_root()?)
    } else {
        None
    };
    apply(root, &output, assets.as_deref(), relative, req)
}

fn apply(
    root: &Path,
    output: &Path,
    assets: Option<&Path>,
    relative: &str,
    req: &Request,
) -> Result<Receipt> {
    if !req.confirm_source_write
        || req.reviewed_plan_id != req.plan.id()
        || req.plan.path() != relative
    {
        bail!("Explicit source-write confirmation and matching reviewed plan ID/path required");
    }
    let root = dunce::canonicalize(root)?;
    let output = apply_plan::output_directory(&root, output)?;
    let assets = if req.plan.needs_assets() {
        Some(apply_asset::asset_root(
            &root,
            &output,
            assets.context("Asset root required")?,
        )?)
    } else {
        None
    };
    let workspace = Workspace::new(&root)?;
    let source = workspace.resolve_for_write(relative)?;
    let _lock = SourceLock::acquire(&source)?;
    req.plan.validate(&source, assets.as_deref())?;
    let original = change_plan::fingerprint(&source)?;
    if &original != req.plan.source() {
        bail!("Reviewed source fingerprint mismatch");
    }
    let scratch = tempfile::Builder::new()
        .prefix("source-write-")
        .tempdir_in(&output)?;
    let backup = scratch.path().join("original.vpx");
    {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&backup)?;
        copy_sync(&source, &mut file)?;
    }
    if change_plan::fingerprint(&backup)? != original {
        bail!("Backup fingerprint mismatch");
    }
    // Reuse all existing copy-only gates, including per-step audit for batches.
    let copy_receipt = transaction::apply_reviewed(
        &req.plan,
        &root,
        scratch.path(),
        assets.as_deref(),
        "candidate.vpx",
        |_| Ok(()),
    )?;
    let candidate = scratch.path().join("candidate.vpx");
    let updated = change_plan::fingerprint(&candidate)?;
    let reported: Fingerprint = serde_json::from_value(
        copy_receipt
            .get("output")
            .context("Missing output fingerprint")?
            .clone(),
    )?;
    if updated != reported {
        bail!("Verified candidate fingerprint mismatch");
    }
    apply_plan::require_mac(&candidate)?;
    let parent = source.parent().context("Missing source parent")?;
    // Same-directory temporary file for replacement; no fallback to truncate/write.
    let mut adjacent = tempfile::Builder::new()
        .prefix(".vpx-mcp-source-")
        .suffix(".tmp")
        .tempfile_in(parent)?;
    copy_sync(&candidate, adjacent.as_file_mut())?;
    if change_plan::fingerprint(adjacent.path())? != updated {
        bail!("Adjacent candidate differs");
    }
    adjacent
        .as_file()
        .set_permissions(fs::metadata(&source)?.permissions())?;
    adjacent.as_file().sync_all()?;
    let evidence = Evidence {
        schema_version: 1,
        source_path: relative,
        source_root: &root,
        plan_id: req.plan.id(),
        original: &original,
        candidate: &updated,
        copy_receipt: &copy_receipt,
        created_at_unix_seconds: crate::backup::now_seconds()?,
    };
    {
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(scratch.path().join("prepublication.json"))?;
        serde_json::to_writer_pretty(&mut file, &evidence)?;
        file.sync_all()?;
    }
    // Retain recovery evidence even if the final filesystem operation fails.
    let retained = scratch.keep();
    let backup_directory = retained
        .file_name()
        .and_then(|s| s.to_str())
        .context("Invalid backup directory")?
        .to_owned();
    req.plan
        .validate(&source, assets.as_deref())
        .context("Inputs changed before source replacement; backup retained")?;
    if workspace.resolve_for_write(relative)? != source
        || change_plan::fingerprint(&source)? != original
    {
        bail!("Source changed before replacement; backup retained");
    }
    // No filesystem-independent compare-and-swap exists here. The exclusive
    // marker coordinates this tool only; external processes must be closed.
    adjacent
        .persist(&source)
        .map_err(|e| e.error)
        .context("Source replacement failed; backup retained")?;
    Ok(Receipt {
        schema_version: 1,
        operation: "replace_source_with_backup".into(),
        plan_id: req.plan.id().into(),
        source_path: relative.into(),
        original,
        updated,
        backup_directory,
        source_replaced: true,
        candidate_verified: true,
        runtime_tested: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::change_plan;
    use vpin::vpx;
    #[test]
    fn source_replacement_retains_verified_backup_and_rejects_replay() -> Result<()> {
        let root = tempfile::tempdir()?;
        let output = tempfile::tempdir()?;
        let path = root.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        table.set_script("Option Explicit\r\nConst Value = 1\r\n".into());
        vpx::write(&path, &table)?;
        let before = change_plan::fingerprint(&path)?;
        let plan = change_plan::plan(
            &path,
            "source.vpx",
            &change_plan::Edit {
                expected_source_sha256: before.sha256.clone(),
                old_text: "Value = 1".into(),
                new_text: "Value = 2".into(),
            },
        )?;
        let mut req = Request {
            reviewed_plan_id: plan.plan_id.clone(),
            plan: ReviewedPlan::Script(plan),
            confirm_source_write: false,
        };
        assert!(apply(root.path(), output.path(), None, "source.vpx", &req).is_err());
        req.confirm_source_write = true;
        let lock = SourceLock::acquire(&path)?;
        assert!(apply(root.path(), output.path(), None, "source.vpx", &req).is_err());
        drop(lock);
        let receipt = apply(root.path(), output.path(), None, "source.vpx", &req)?;
        let backup = output.path().join(&receipt.backup_directory);
        assert_eq!(
            change_plan::fingerprint(&backup.join("original.vpx"))?,
            before
        );
        assert_eq!(
            change_plan::fingerprint(&backup.join("candidate.vpx"))?,
            receipt.updated
        );
        assert_eq!(change_plan::fingerprint(&path)?, receipt.updated);
        assert!(backup.join("prepublication.json").is_file());
        assert!(apply(root.path(), output.path(), None, "source.vpx", &req).is_err());
        assert_eq!(fs::read_dir(root.path())?.count(), 1);
        let page = crate::backup::list_at(
            root.path(),
            output.path(),
            "source.vpx",
            &Default::default(),
        )?;
        assert_eq!(page.total_matching, 1);
        let i = crate::backup::inspect_at(
            root.path(),
            output.path(),
            "source.vpx",
            &receipt.backup_directory,
        )?;
        assert!(i.restore_eligible && i.entry.root_bound);
        let mut restore = crate::backup::RestoreRequest {
            backup_directory: receipt.backup_directory,
            expected_current_sha256: receipt.updated.sha256.clone(),
            expected_backup_sha256: before.sha256.clone(),
            confirm_restore: false,
        };
        assert!(
            crate::backup::restore_at(root.path(), output.path(), "source.vpx", &restore).is_err()
        );
        restore.confirm_restore = true;
        let recovered =
            crate::backup::restore_at(root.path(), output.path(), "source.vpx", &restore)?;
        assert_eq!(change_plan::fingerprint(&path)?, before);
        assert_eq!(recovered.restored, before);
        assert!(
            crate::backup::restore_at(root.path(), output.path(), "source.vpx", &restore).is_err()
        );
        let undo = crate::backup::RestoreRequest {
            backup_directory: recovered.backup_directory,
            expected_current_sha256: before.sha256.clone(),
            expected_backup_sha256: receipt.updated.sha256.clone(),
            confirm_restore: true,
        };
        let redo = crate::backup::restore_at(root.path(), output.path(), "source.vpx", &undo)?;
        assert_eq!(redo.restored, receipt.updated);
        assert_eq!(change_plan::fingerprint(&path)?, receipt.updated);
        assert_eq!(
            crate::backup::list_at(
                root.path(),
                output.path(),
                "source.vpx",
                &Default::default()
            )?
            .total_matching,
            3
        );
        Ok(())
    }
}
