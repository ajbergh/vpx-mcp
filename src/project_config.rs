//! Bounded project-level `.vpx-mcp.toml` discovery, parsing and initialisation.
//!
//! The configuration file is discovered upward from an explicitly supplied
//! file/table/project directory (or the current directory). It may define
//! optional roots, tool profiles and write-gate booleans. Environment
//! variables always take precedence over configuration values. Reporting
//! helpers in this module never change the active write gates: this build
//! continues to enforce the `VPX_ENABLE_*` environment variables only.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::{
    env,
    ffi::OsString,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

pub const CONFIG_FILE_NAME: &str = ".vpx-mcp.toml";
pub const SCHEMA_VERSION: u32 = 1;
const MAX_CONFIG_BYTES: u64 = 256 * 1024;
const MAX_DISCOVERY_DEPTH: usize = 32;

const ROOT_KEYS: [(&str, &str); 4] = [
    ("tables_root", "VPX_TABLES_ROOT"),
    ("projects_root", "VPX_PROJECTS_ROOT"),
    ("assets_root", "VPX_ASSETS_ROOT"),
    ("output_root", "VPX_OUTPUT_ROOT"),
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct WriteGateConfig {
    #[serde(default)]
    pub mcp_writes: Option<bool>,
    #[serde(default)]
    pub source_writes: Option<bool>,
    #[serde(default)]
    pub project_writes: Option<bool>,
    /// Corresponds to the local `VPX_ENABLE_WRITES` gate (copy/apply tools).
    #[serde(default)]
    pub copy_writes: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum ProfilesValue {
    One(String),
    Many(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct ProjectConfig {
    #[serde(default)]
    pub tables_root: Option<String>,
    #[serde(default)]
    pub projects_root: Option<String>,
    #[serde(default)]
    pub assets_root: Option<String>,
    #[serde(default)]
    pub output_root: Option<String>,
    #[serde(default)]
    pub tool_profiles: Option<ProfilesValue>,
    #[serde(default)]
    pub write_gates: WriteGateConfig,
}

impl ProjectConfig {
    pub fn profile_names(&self) -> Result<Option<Vec<String>>> {
        let Some(value) = &self.tool_profiles else {
            return Ok(None);
        };
        let names = match value {
            ProfilesValue::One(value) => value
                .split(',')
                .map(str::trim)
                .map(str::to_string)
                .collect::<Vec<_>>(),
            ProfilesValue::Many(values) => values.clone(),
        };
        if names.is_empty() || names.iter().any(|name| name.is_empty()) {
            bail!("tool_profiles must be a comma-separated list or array of profile names");
        }
        validate_profiles(&names)?;
        Ok(Some(names))
    }

    pub fn validate(&self) -> Result<()> {
        for (key, value) in [
            ("tables_root", &self.tables_root),
            ("projects_root", &self.projects_root),
            ("assets_root", &self.assets_root),
            ("output_root", &self.output_root),
        ] {
            if let Some(value) = value {
                if value.trim().is_empty() || value.chars().any(char::is_control) {
                    bail!("{key} must be a non-empty single-line path");
                }
                if Path::new(value)
                    .components()
                    .any(|part| matches!(part, std::path::Component::ParentDir))
                {
                    bail!("{key} must not contain parent-directory traversal");
                }
            }
        }
        self.profile_names()?;
        Ok(())
    }
}

fn validate_profiles(names: &[String]) -> Result<()> {
    let mut seen = std::collections::HashSet::new();
    let mut has_full = false;
    for name in names {
        if !matches!(
            name.as_str(),
            "inspect"
                | "audit"
                | "author"
                | "optimize"
                | "project"
                | "cabinet"
                | "runtime"
                | "full"
        ) {
            bail!(
                "Unsupported tool_profiles entry '{name}'; available profiles are inspect, audit, author, optimize, project, cabinet, runtime and full"
            );
        }
        if !seen.insert(name.as_str()) {
            bail!("Duplicate tool_profiles entry '{name}'");
        }
        has_full |= name == "full";
    }
    if has_full && names.len() != 1 {
        bail!("The full tool profile cannot be combined with other profiles");
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveredConfig {
    pub path: PathBuf,
    pub directory: PathBuf,
    pub config: ProjectConfig,
}

fn load_config(path: &Path) -> Result<DiscoveredConfig> {
    let metadata = fs::metadata(path)
        .with_context(|| format!("Cannot inspect project config {}", path.display()))?;
    if !metadata.is_file() {
        bail!("Project config {} is not a file", path.display());
    }
    if metadata.len() > MAX_CONFIG_BYTES {
        bail!(
            "Project config {} exceeds the {} byte limit",
            path.display(),
            MAX_CONFIG_BYTES
        );
    }
    let text = fs::read_to_string(path)
        .with_context(|| format!("Cannot read project config {}", path.display()))?;
    let config: ProjectConfig = toml::from_str(&text)
        .with_context(|| format!("Invalid project config {}", path.display()))?;
    config.validate()?;
    let directory = dunce::canonicalize(
        path.parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new(".")),
    )
    .context("Cannot resolve project config directory")?;
    let path = dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    Ok(DiscoveredConfig {
        path,
        directory,
        config,
    })
}

fn search_up(start: &Path) -> Result<Option<DiscoveredConfig>> {
    let mut current = dunce::canonicalize(start)
        .with_context(|| format!("Cannot resolve config search start {}", start.display()))?;
    for _ in 0..MAX_DISCOVERY_DEPTH {
        let candidate = current.join(CONFIG_FILE_NAME);
        match fs::symlink_metadata(&candidate) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() {
                    bail!(
                        "Refusing project config through a symbolic link: {}",
                        candidate.display()
                    );
                }
                if !metadata.is_file() {
                    bail!(
                        "Project config {} is not a regular file",
                        candidate.display()
                    );
                }
                return load_config(&candidate).map(Some);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("Cannot inspect {}", candidate.display()));
            }
        }
        match current.parent() {
            Some(parent) if parent != current => current = parent.to_path_buf(),
            _ => break,
        }
    }
    Ok(None)
}

/// Discovers `.vpx-mcp.toml` upward, starting from an explicit config file,
/// table file, project directory, or ordinary directory.
pub fn discover(start: &Path) -> Result<Option<DiscoveredConfig>> {
    let metadata = fs::symlink_metadata(start)
        .with_context(|| format!("Cannot inspect config search start {}", start.display()))?;
    if metadata.file_type().is_symlink() {
        // Resolve the target so a symlinked user project path still searches
        // from the real location.
        let resolved = dunce::canonicalize(start)?;
        return discover(&resolved);
    }
    if metadata.is_file() {
        if start.file_name().and_then(|name| name.to_str()) == Some(CONFIG_FILE_NAME) {
            return load_config(start).map(Some);
        }
        let parent = start
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        return search_up(parent);
    }
    if metadata.is_dir() {
        return search_up(start);
    }
    bail!("Unsupported config search start {}", start.display())
}

/// Discovers a config for reporting from the current working directory.
pub fn report_current_dir() -> ProjectConfigReport {
    let start = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    report_from(Some(&start))
}

/// Builds an effective-configuration report for `--doctor` and
/// `--capabilities`. Discovery errors are reported rather than failing the
/// read-only diagnostic.
pub fn report_from(start: Option<&Path>) -> ProjectConfigReport {
    let start = start
        .map(Path::to_path_buf)
        .or_else(|| env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    let discovered = match discover(&start) {
        Ok(discovered) => discovered,
        Err(error) => {
            let mut report = empty_report(&start, None);
            report.error = Some(error.to_string());
            return report;
        }
    };
    let mut report = empty_report(&start, discovered.as_ref());
    if let Some(found) = &discovered {
        report.config_file = Some(found.path.to_string_lossy().replace('\\', "/"));
        report.config_directory = Some(found.directory.to_string_lossy().replace('\\', "/"));
    }
    report.effective_roots = effective_roots(discovered.as_ref());
    report.tool_profiles = effective_tool_profiles(discovered.as_ref());
    report.write_gates = effective_write_gates(discovered.as_ref());
    report
}

fn empty_report(start: &Path, discovered: Option<&DiscoveredConfig>) -> ProjectConfigReport {
    ProjectConfigReport {
        schema_version: SCHEMA_VERSION,
        config_file: None,
        config_directory: None,
        searched_from: start.to_string_lossy().replace('\\', "/"),
        config_found: discovered.is_some(),
        error: None,
        effective_roots: effective_roots(discovered),
        tool_profiles: effective_tool_profiles(discovered),
        write_gates: effective_write_gates(discovered),
        notes: vec![
            "Configuration values are reported for planning; active write gates remain enforced only by the VPX_ENABLE_* environment variables in this build.".into(),
        ],
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EffectiveRoot {
    pub key: String,
    pub env_var: String,
    pub path: Option<String>,
    pub source: String,
    pub exists: Option<bool>,
    pub is_directory: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EffectiveToolProfiles {
    pub value: Option<String>,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EffectiveWriteGate {
    pub key: String,
    pub env_var: String,
    pub enabled: bool,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectConfigReport {
    pub schema_version: u32,
    pub config_file: Option<String>,
    pub config_directory: Option<String>,
    pub searched_from: String,
    pub config_found: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub effective_roots: Vec<EffectiveRoot>,
    pub tool_profiles: EffectiveToolProfiles,
    pub write_gates: Vec<EffectiveWriteGate>,
    pub notes: Vec<String>,
}

impl ProjectConfigReport {
    /// Redacts absolute file paths for startup-independent `--doctor` output.
    pub fn redacted(mut self) -> Self {
        self.config_file = self
            .config_file
            .as_ref()
            .and_then(|path| Path::new(path).file_name())
            .and_then(|name| name.to_str())
            .map(str::to_string);
        self.config_directory = None;
        for root in &mut self.effective_roots {
            root.path = None;
            root.exists = None;
            root.is_directory = None;
        }
        self
    }
}

fn resolve_config_path(directory: &Path, value: &str) -> PathBuf {
    let path = Path::new(value);
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        directory.join(path)
    };
    dunce::canonicalize(&joined).unwrap_or(joined)
}

fn effective_roots(discovered: Option<&DiscoveredConfig>) -> Vec<EffectiveRoot> {
    ROOT_KEYS
        .iter()
        .map(|(key, env_var)| {
            let env_value = env::var_os(env_var).filter(|value| !value.is_empty());
            let (path, source) = if let Some(value) = env_value {
                (Some(PathBuf::from(value)), "environment")
            } else if let Some(found) = discovered {
                let config_value = match *key {
                    "tables_root" => found.config.tables_root.as_deref(),
                    "projects_root" => found.config.projects_root.as_deref(),
                    "assets_root" => found.config.assets_root.as_deref(),
                    "output_root" => found.config.output_root.as_deref(),
                    _ => None,
                };
                match config_value {
                    Some(value) => (Some(resolve_config_path(&found.directory, value)), "config"),
                    None => (None, "unset"),
                }
            } else {
                (None, "unset")
            };
            let display = path
                .as_ref()
                .map(|path| path.to_string_lossy().replace('\\', "/"));
            let exists = path.as_ref().map(|path| path.exists());
            let is_directory = path.as_ref().map(|path| path.is_dir());
            EffectiveRoot {
                key: (*key).into(),
                env_var: (*env_var).into(),
                path: display,
                source: source.into(),
                exists,
                is_directory,
            }
        })
        .collect()
}

fn effective_tool_profiles(discovered: Option<&DiscoveredConfig>) -> EffectiveToolProfiles {
    if let Some(value) = env::var("VPX_TOOL_PROFILES")
        .ok()
        .filter(|value| !value.is_empty())
    {
        return EffectiveToolProfiles {
            value: Some(value),
            source: "environment".into(),
        };
    }
    if let Some(found) = discovered
        && let Ok(Some(names)) = found.config.profile_names()
    {
        return EffectiveToolProfiles {
            value: Some(names.join(",")),
            source: "config".into(),
        };
    }
    EffectiveToolProfiles {
        value: None,
        source: "unset".into(),
    }
}

fn env_enabled(variable: &str) -> Option<bool> {
    env::var_os(variable).map(|value| value == "1")
}

fn effective_write_gates(discovered: Option<&DiscoveredConfig>) -> Vec<EffectiveWriteGate> {
    let config = discovered.map(|found| &found.config.write_gates);
    let entries: [(&str, &str, Option<bool>); 4] = [
        (
            "mcp_writes",
            "VPX_ENABLE_MCP_WRITES",
            config.and_then(|gates| gates.mcp_writes),
        ),
        (
            "source_writes",
            "VPX_ENABLE_SOURCE_WRITES",
            config.and_then(|gates| gates.source_writes),
        ),
        (
            "project_writes",
            "VPX_ENABLE_PROJECT_WRITES",
            config.and_then(|gates| gates.project_writes),
        ),
        (
            "copy_writes",
            "VPX_ENABLE_WRITES",
            config.and_then(|gates| gates.copy_writes),
        ),
    ];
    entries
        .into_iter()
        .map(|(key, env_var, configured)| {
            let (enabled, source) = if let Some(value) = env_enabled(env_var) {
                (value, "environment")
            } else if let Some(value) = configured {
                (value, "config")
            } else {
                (false, "unset")
            };
            EffectiveWriteGate {
                key: key.into(),
                env_var: env_var.into(),
                enabled,
                source: source.into(),
            }
        })
        .collect()
}

fn starter_template() -> &'static str {
    "# vpx-mcp project configuration.\n\
# Discovered upward from an explicit file/table/project directory or the current directory.\n\
# Relative roots resolve from this file's directory. VPX_* environment variables override these values.\n\
#\n\
# tables_root = \"tables\"\n\
# projects_root = \"projects\"\n\
# assets_root = \"assets\"\n\
# output_root = \"out\"\n\
# tool_profiles = \"full\"\n\
\n\
[write_gates]\n\
# These values are reported by --doctor/--capabilities for planning only.\n\
# Active write gates in this build remain the VPX_ENABLE_* environment variables.\n\
mcp_writes = false\n\
source_writes = false\n\
project_writes = false\n\
copy_writes = false\n"
}

fn is_reparse(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        let _ = metadata;
        false
    }
}

/// Creates a starter `.vpx-mcp.toml` in an existing directory without
/// clobbering an existing file, symlink or reparse point.
pub fn init_project(root: Option<&Path>) -> Result<PathBuf> {
    let root = match root {
        Some(path) => {
            let absolute = if path.is_absolute() {
                path.to_path_buf()
            } else {
                env::current_dir()
                    .context("Cannot resolve the current directory")?
                    .join(path)
            };
            absolute
        }
        None => env::current_dir().context("Cannot resolve the current directory")?,
    };
    let metadata = fs::symlink_metadata(&root)
        .with_context(|| format!("Cannot inspect project directory {}", root.display()))?;
    if !metadata.is_dir() {
        bail!("{} is not a directory", root.display());
    }
    let directory = dunce::canonicalize(&root)
        .with_context(|| format!("Cannot resolve project directory {}", root.display()))?;
    let target = directory.join(CONFIG_FILE_NAME);
    if let Ok(metadata) = fs::symlink_metadata(&target) {
        let kind = if metadata.file_type().is_symlink() || is_reparse(&metadata) {
            "link/reparse point"
        } else if metadata.is_dir() {
            "directory"
        } else {
            "file"
        };
        bail!(
            "{} already exists as a {kind}; refusing to clobber it",
            target.display()
        );
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target)
        .with_context(|| format!("Cannot create {}", target.display()))?;
    file.write_all(starter_template().as_bytes())?;
    file.flush()?;
    file.sync_all()?;
    Ok(target)
}

#[derive(Debug, Serialize)]
struct InitReport {
    schema_version: u32,
    status: String,
    created: bool,
    config_file: String,
    directory: String,
    write_gates_enabled: bool,
}

fn parse_init(args: Vec<OsString>) -> Result<(Option<PathBuf>, bool)> {
    let mut root = None;
    let mut json = false;
    let mut iter = args.into_iter();
    while let Some(value) = iter.next() {
        let text = value
            .into_string()
            .map_err(|_| anyhow::anyhow!("arguments must be Unicode"))?;
        match text.as_str() {
            "--json" => json = true,
            "--root" => {
                let value = iter
                    .next()
                    .and_then(|value| value.into_string().ok())
                    .ok_or_else(|| anyhow::anyhow!("--root requires a directory"))?;
                if root.replace(PathBuf::from(value)).is_some() {
                    bail!("--root may be supplied once");
                }
            }
            other if other.starts_with('-') => bail!("unknown option {other}"),
            other => bail!("unexpected argument {other}"),
        }
    }
    Ok((root, json))
}

/// Entry point for `vpx-mcp --init-project [--root <dir>] [--json]`.
pub fn init_cli(args: Vec<OsString>) -> u8 {
    let (root, json) = match parse_init(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_INIT_PROJECT_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let target = match init_project(root.as_deref()) {
        Ok(target) => target,
        Err(error) => {
            let message = format!("{error:#}");
            if message.contains("already exists") || message.contains("is not a directory") {
                eprintln!("VPX_INIT_PROJECT_INVALID_INPUT: {message}");
                return 2;
            }
            eprintln!("VPX_INIT_PROJECT_OUTPUT_ERROR: {message}");
            return 4;
        }
    };
    let directory = target
        .parent()
        .map(|path| path.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    let report = InitReport {
        schema_version: SCHEMA_VERSION,
        status: "created".into(),
        created: true,
        config_file: target.to_string_lossy().replace('\\', "/"),
        directory,
        write_gates_enabled: false,
    };
    if json {
        match serde_json::to_string_pretty(&report) {
            Ok(text) => println!("{text}"),
            Err(error) => {
                eprintln!("VPX_INIT_PROJECT_OUTPUT_ERROR: {error}");
                return 4;
            }
        }
    } else {
        println!(
            "created {} (write gates stay disabled until VPX_ENABLE_* variables are set)",
            report.config_file
        );
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static ENV: Mutex<()> = Mutex::new(());

    fn write_config(dir: &Path, text: &str) -> Result<()> {
        fs::write(dir.join(CONFIG_FILE_NAME), text)?;
        Ok(())
    }

    #[test]
    fn discovers_upward_and_parses_roots_profiles_and_gates() -> Result<()> {
        let root = tempfile::tempdir()?;
        let nested = root.path().join("projects").join("demo");
        fs::create_dir_all(&nested)?;
        write_config(
            root.path(),
            "tables_root = \"tables\"\n\
             projects_root = \"projects\"\n\
             assets_root = \"assets\"\n\
             output_root = \"out\"\n\
             tool_profiles = [\"inspect\", \"project\"]\n\
             \n[write_gates]\n\
             mcp_writes = true\n\
             source_writes = false\n\
             project_writes = true\n\
             copy_writes = false\n",
        )?;
        let found = discover(&nested)?.expect("config discovered");
        assert_eq!(found.directory, dunce::canonicalize(root.path())?);
        assert_eq!(found.config.tables_root.as_deref(), Some("tables"));
        assert_eq!(
            found.config.profile_names()?,
            Some(vec!["inspect".into(), "project".into()])
        );
        assert_eq!(found.config.write_gates.mcp_writes, Some(true));
        assert_eq!(found.config.write_gates.source_writes, Some(false));
        assert!(found.config.validate().is_ok());

        // A table file starts discovery from its parent directory.
        let table = nested.join("Demo.vpx");
        fs::write(&table, b"fixture")?;
        let from_table = discover(&table)?.expect("config discovered from table");
        assert_eq!(from_table.path, found.path);

        // Explicit config file loads directly.
        let explicit = discover(&found.path)?.expect("explicit config");
        assert_eq!(explicit.path, found.path);
        Ok(())
    }

    #[test]
    fn environment_overrides_config_and_write_gate_reporting() -> Result<()> {
        let _guard = ENV.lock().unwrap();
        let root = tempfile::tempdir()?;
        let env_tables = root.path().join("env-tables");
        fs::create_dir_all(&env_tables)?;
        write_config(
            root.path(),
            "tables_root = \"configured-tables\"\n\
             projects_root = \"projects\"\n\
             tool_profiles = \"inspect\"\n\
             \n[write_gates]\n\
             mcp_writes = false\n\
             source_writes = false\n\
             project_writes = true\n\
             copy_writes = false\n",
        )?;
        let previous_tables = env::var_os("VPX_TABLES_ROOT");
        let previous_profiles = env::var_os("VPX_TOOL_PROFILES");
        let previous_mcp = env::var_os("VPX_ENABLE_MCP_WRITES");
        let previous_projects = env::var_os("VPX_PROJECTS_ROOT");
        unsafe {
            env::set_var("VPX_TABLES_ROOT", &env_tables);
            env::set_var("VPX_TOOL_PROFILES", "audit,author");
            env::set_var("VPX_ENABLE_MCP_WRITES", "1");
            env::remove_var("VPX_PROJECTS_ROOT");
        }
        let report = report_from(Some(root.path()));
        unsafe {
            match previous_tables {
                Some(value) => env::set_var("VPX_TABLES_ROOT", value),
                None => env::remove_var("VPX_TABLES_ROOT"),
            }
            match previous_profiles {
                Some(value) => env::set_var("VPX_TOOL_PROFILES", value),
                None => env::remove_var("VPX_TOOL_PROFILES"),
            }
            match previous_mcp {
                Some(value) => env::set_var("VPX_ENABLE_MCP_WRITES", value),
                None => env::remove_var("VPX_ENABLE_MCP_WRITES"),
            }
            if let Some(value) = previous_projects {
                env::set_var("VPX_PROJECTS_ROOT", value);
            }
        }
        assert!(report.config_found, "{report:?}");
        let tables = report
            .effective_roots
            .iter()
            .find(|root| root.key == "tables_root")
            .unwrap();
        assert_eq!(tables.source, "environment");
        assert_eq!(
            tables.path.as_deref(),
            Some(env_tables.to_string_lossy().replace('\\', "/").as_str())
        );
        let projects = report
            .effective_roots
            .iter()
            .find(|root| root.key == "projects_root")
            .unwrap();
        assert_eq!(projects.source, "config");
        let expected_projects = std::fs::canonicalize(root.path().join("projects"))
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        assert_eq!(
            projects
                .path
                .as_deref()
                .map(|path| path.to_ascii_lowercase()),
            Some(expected_projects.to_ascii_lowercase())
        );
        assert_eq!(report.tool_profiles.source, "environment");
        assert_eq!(report.tool_profiles.value.as_deref(), Some("audit,author"));
        let mcp = report
            .write_gates
            .iter()
            .find(|gate| gate.key == "mcp_writes")
            .unwrap();
        assert!(mcp.enabled);
        assert_eq!(mcp.source, "environment");
        let project = report
            .write_gates
            .iter()
            .find(|gate| gate.key == "project_writes")
            .unwrap();
        assert!(project.enabled);
        assert_eq!(project.source, "config");
        Ok(())
    }

    #[test]
    fn init_project_creates_starter_once_and_never_clobbers() -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = init_project(Some(root.path()))?;
        assert_eq!(
            path,
            dunce::canonicalize(root.path())?.join(CONFIG_FILE_NAME)
        );
        let text = fs::read_to_string(&path)?;
        assert!(text.contains("[write_gates]"));
        assert!(text.contains("mcp_writes = false"));
        let loaded = discover(root.path())?.expect("starter parses");
        assert!(!loaded.config.write_gates.mcp_writes.unwrap_or(true));
        let error = init_project(Some(root.path())).expect_err("no clobber");
        assert!(format!("{error:#}").contains("already exists"), "{error:#}");
        assert_eq!(fs::read_to_string(&path)?, text);
        Ok(())
    }

    #[test]
    fn init_project_rejects_missing_or_non_directory_roots() -> Result<()> {
        let root = tempfile::tempdir()?;
        let file = root.path().join("not-a-dir");
        fs::write(&file, b"x")?;
        assert!(init_project(Some(&file)).is_err());
        assert!(init_project(Some(&root.path().join("missing"))).is_err());
        Ok(())
    }

    #[test]
    fn malformed_or_unknown_config_is_reported() -> Result<()> {
        let root = tempfile::tempdir()?;
        write_config(root.path(), "unknown_key = true\n")?;
        assert!(discover(root.path()).is_err());
        let report = report_from(Some(root.path()));
        assert!(report.error.is_some());
        assert_eq!(report.effective_roots.len(), 4);
        Ok(())
    }
}
