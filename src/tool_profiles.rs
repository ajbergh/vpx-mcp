use anyhow::{Result, bail};
use std::{collections::HashSet, env};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Profile {
    Inspect,
    Audit,
    Author,
    Optimize,
    Project,
    Cabinet,
    Runtime,
}

impl Profile {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "inspect" => Some(Self::Inspect),
            "audit" => Some(Self::Audit),
            "author" => Some(Self::Author),
            "optimize" => Some(Self::Optimize),
            "project" => Some(Self::Project),
            "cabinet" => Some(Self::Cabinet),
            "runtime" => Some(Self::Runtime),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ToolProfiles {
    all: bool,
    selected: HashSet<Profile>,
}

impl Default for ToolProfiles {
    fn default() -> Self {
        Self {
            all: true,
            selected: HashSet::new(),
        }
    }
}

impl ToolProfiles {
    pub fn from_env() -> Result<Self> {
        let Some(value) = env::var_os("VPX_TOOL_PROFILES") else {
            return Ok(Self::default());
        };
        let value = value
            .into_string()
            .map_err(|_| anyhow::anyhow!("VPX_TOOL_PROFILES must be valid Unicode"))?;
        Self::parse(&value)
    }

    fn parse(value: &str) -> Result<Self> {
        let names: Vec<_> = value.split(',').map(str::trim).collect();
        if names.is_empty() || names.iter().any(|name| name.is_empty()) {
            bail!("VPX_TOOL_PROFILES must be a comma-separated list of profile names");
        }
        if names.contains(&"full") {
            if names.len() != 1 {
                bail!("The full profile cannot be combined with other profiles");
            }
            return Ok(Self::default());
        }

        let mut selected = HashSet::new();
        for name in names {
            let Some(profile) = Profile::parse(name) else {
                bail!(
                    "Unsupported VPX_TOOL_PROFILES entry '{name}'; available profiles are inspect, audit, author, optimize, project, cabinet, runtime and full"
                );
            };
            if !selected.insert(profile) {
                bail!("Duplicate VPX_TOOL_PROFILES entry '{name}'");
            }
        }
        Ok(Self {
            all: false,
            selected,
        })
    }

    pub fn allows(&self, tool_name: &str) -> bool {
        self.all
            || (self.selected.contains(&Profile::Inspect) && is_inspection_tool(tool_name))
            || (self.selected.contains(&Profile::Audit) && is_audit_tool(tool_name))
            || (self.selected.contains(&Profile::Author) && is_authoring_tool(tool_name))
            || (self.selected.contains(&Profile::Optimize) && is_optimization_tool(tool_name))
            || (self.selected.contains(&Profile::Project) && is_project_tool(tool_name))
            || (self.selected.contains(&Profile::Cabinet) && is_cabinet_tool(tool_name))
            || (self.selected.contains(&Profile::Runtime) && is_runtime_tool(tool_name))
    }
}

fn is_authoring_tool(name: &str) -> bool {
    name.starts_with("vpx_plan_")
        || name.starts_with("vpx_validate_")
        || name.starts_with("vpx_apply_")
        || name.starts_with("vpx_changeset_")
        || name.starts_with("vpx_merge_")
        || matches!(
            name,
            "vpx_create_table"
                | "vpx_get_write_capabilities"
                | "vpx_restore_backup"
                | "vpx_create_backup"
        )
}

fn is_audit_tool(name: &str) -> bool {
    name.starts_with("vpx_audit_")
        || name.starts_with("vpx_analyze_")
        || matches!(
            name,
            "vpx_find_asset_references"
                | "vpx_compare_compatibility_findings"
                | "vpx_list_compatibility_rules"
                | "vpx_compare_table_compatibility"
                | "vpx_analyze_compatibility"
                | "vpx_compare_player_versions"
                | "vpx_compare_screenshots"
                | "vpx_find_missing_references"
                | "vpx_find_script_references"
                | "vpx_get_dependency_graph"
                | "vpx_get_unified_dependency_graph"
        )
}

fn is_optimization_tool(name: &str) -> bool {
    matches!(
        name,
        "vpx_optimize_preview"
            | "vpx_audit_meshes"
            | "vpx_audit_performance"
            | "vpx_preview_mesh_optimization"
            | "vpx_inspect_mesh_asset"
            | "vpx_get_primitive_mesh"
            | "vpx_get_primitive_obj_page"
    )
}

fn is_project_tool(name: &str) -> bool {
    name.starts_with("vpx_project_")
}

fn is_runtime_tool(name: &str) -> bool {
    matches!(
        name,
        "vpx_headless_sim_run"
            | "vpx_headless_sim_read"
            | "vpx_headless_sim_validate"
            | "vpx_player_session_run"
    )
}
fn is_cabinet_tool(name: &str) -> bool {
    matches!(
        name,
        "vpx_get_rom_name"
            | "vpx_get_dependency_graph"
            | "vpx_get_unified_dependency_graph"
            | "vpx_find_asset_references"
            | "vpx_find_missing_references"
            | "vpx_find_script_references"
            | "vpx_analyze_event_handlers"
            | "vpx_analyze_script_dependencies"
            | "vpx_audit_table_consistency"
            | "vpx_audit_cabinet_dependencies"
            | "vpx_resolve_active_script"
    )
}

fn is_inspection_tool(name: &str) -> bool {
    if is_authoring_tool(name)
        || is_audit_tool(name)
        || is_optimization_tool(name)
        || is_project_tool(name)
        || is_runtime_tool(name)
    {
        return false;
    }

    name == "vpx_version"
        || name == "vpx_table_summary"
        || name == "vpx_search_script"
        || name == "vpx_resolve_active_script"
        || name == "vpx_find_game_items"
        || name == "vpx_verify_table"
        || name == "vpx_collection_catalog"
        || name == "vpx_image_catalog"
        || name == "vpx_sound_catalog"
        || name == "vpx_material_catalog"
        || name == "vpx_physics_material_catalog"
        || name == "vpx_inspect_replacement_asset"
        || name == "vpx_inspect_backup"
        || name.starts_with("vpx_get_")
        || name.starts_with("vpx_list_")
        || name.starts_with("vpx_read_")
        || name.starts_with("vpx_compare_")
        || name.starts_with("vpx_describe_")
        || name.starts_with("vpx_extract_")
        || name.starts_with("vpx_export_")
        || name.starts_with("vpx_diff_")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_is_default_and_explicit_full() -> Result<()> {
        assert!(ToolProfiles::default().allows("vpx_plan_script_edit"));
        assert!(ToolProfiles::parse("full")?.allows("vpx_audit_table"));
        Ok(())
    }

    #[test]
    fn profile_selection_filters_tools_and_combines_categories() -> Result<()> {
        let inspect = ToolProfiles::parse("inspect")?;
        assert!(inspect.allows("vpx_get_script"));
        assert!(!inspect.allows("vpx_audit_table"));
        assert!(!inspect.allows("vpx_plan_script_edit"));

        let combined = ToolProfiles::parse("audit, author")?;
        assert!(combined.allows("vpx_audit_table"));
        assert!(combined.allows("vpx_compare_compatibility_findings"));
        assert!(combined.allows("vpx_compare_player_versions"));
        assert!(combined.allows("vpx_plan_script_edit"));
        assert!(combined.allows("vpx_plan_group_transform"));
        assert!(!combined.allows("vpx_get_script"));

        let optimize = ToolProfiles::parse("optimize")?;
        assert!(optimize.allows("vpx_preview_mesh_optimization"));
        assert!(optimize.allows("vpx_audit_performance"));
        assert!(!optimize.allows("vpx_get_script"));
        let project = ToolProfiles::parse("project")?;
        assert!(project.allows("vpx_project_discover"));
        assert!(project.allows("vpx_project_check"));
        assert!(project.allows("vpx_project_studio"));
        assert!(!project.allows("vpx_get_script"));
        let cabinet = ToolProfiles::parse("cabinet")?;
        assert!(cabinet.allows("vpx_get_rom_name"));
        assert!(cabinet.allows("vpx_get_unified_dependency_graph"));
        assert!(cabinet.allows("vpx_analyze_script_dependencies"));
        assert!(!cabinet.allows("vpx_plan_script_edit"));
        assert!(!cabinet.allows("vpx_headless_sim_run"));
        assert!(!cabinet.allows("vpx_player_session_run"));
        let runtime = ToolProfiles::parse("runtime")?;
        assert!(runtime.allows("vpx_headless_sim_run"));
        assert!(runtime.allows("vpx_headless_sim_read"));
        assert!(runtime.allows("vpx_headless_sim_validate"));
        assert!(runtime.allows("vpx_player_session_run"));
        assert!(!runtime.allows("vpx_get_script"));
        let combined_runtime = ToolProfiles::parse("inspect, runtime")?;
        assert!(combined_runtime.allows("vpx_headless_sim_run"));
        assert!(combined_runtime.allows("vpx_get_script"));
        assert!(!inspect.allows("vpx_headless_sim_run"));
        assert!(!inspect.allows("vpx_future_tool"));
        Ok(())
    }

    #[test]
    fn invalid_profile_configuration_is_rejected() {
        for value in ["", "inspect,", "inspect,inspect", "full,audit", "bogus"] {
            assert!(ToolProfiles::parse(value).is_err(), "{value}");
        }
    }
}
