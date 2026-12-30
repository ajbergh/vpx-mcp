// Modified by VPX MCP. See ../UPSTREAM.md.
use std::path::{Path, PathBuf};

use crate::menu::{KeyMap, MenuKeys};
use crate::vpinball_config::VPinballConfig;
use dialoguer::Select;
use dialoguer::theme::ColorfulTheme;
use figment::{
    Figment,
    providers::{Format, Toml},
};
use log::warn;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::{env, io};

const CONFIGURATION_FILE_NAME: &str = "vpxtool.cfg";
const VPINBALL_10_9: (u32, u32) = (10, 9);

#[derive(Deserialize, Serialize, Debug, PartialEq, Clone, Eq)]
pub struct LaunchTemplate {
    pub name: String,
    pub executable: PathBuf,
    pub arguments: Option<Vec<String>>,
    pub env: Option<HashMap<String, String>>,
    pub vpinball_config: Option<PathBuf>,
}

#[derive(Deserialize, Serialize, Default)]
#[serde(deny_unknown_fields)]
pub struct FrontendConfig {
    pub keys: Option<MenuKeys>,
}

#[derive(Deserialize, Serialize)]
pub struct Config {
    pub vpx_executable: PathBuf,
    pub vpx_config: Option<PathBuf>,
    pub tables_folder: Option<PathBuf>,
    pub tables_scan_max_depth: Option<usize>,
    pub diff: Option<String>,
    pub editor: Option<String>,
    pub launch_templates: Option<Vec<LaunchTemplate>>,
    pub vpxz_excludes: Option<Vec<String>>,
    pub frontend: Option<FrontendConfig>,
}

#[derive(PartialEq, Debug, Clone)]
pub struct ResolvedConfig {
    pub vpx_executable: PathBuf,
    pub launch_templates: Vec<LaunchTemplate>,
    pub vpx_config: PathBuf,
    pub tables_folder: PathBuf,
    pub tables_index_path: PathBuf,
    pub tables_scan_max_depth: Option<usize>,
    pub diff: Option<String>,
    pub editor: Option<String>,
    pub vpxz_excludes: Vec<String>,
    pub menu_keys: KeyMap,
}

pub fn default_vpxz_excludes() -> Vec<String> {
    vec![
        "Downloads/".to_string(),
        "downloads/".to_string(),
        "cache/".to_string(),
        "**/Thumbs.db".to_string(),
        "**/.DS_Store".to_string(),
        "**/*.bak".to_string(),
        "**/*~".to_string(),
    ]
}

impl ResolvedConfig {
    pub fn global_pinmame_folder(&self) -> PathBuf {
        if cfg!(target_os = "windows") {
            self.vpx_executable.parent().unwrap().join("VPinMAME")
        } else {
            dirs::home_dir().unwrap().join(".pinmame")
        }
    }

    /// The ini to pass to vpinball as `-Ini` when launching with this template.
    ///
    /// Without a template ini, `vpx_config` is only passed when vpinball would
    /// not find that file by itself. Forcing a versioned default would pin
    /// launches to the settings of an older vpinball after an upgrade.
    pub fn launch_ini<'a>(&'a self, template: &'a LaunchTemplate) -> Option<&'a Path> {
        if let Some(ini) = &template.vpinball_config {
            return Some(ini);
        }
        let custom = self.vpx_config.exists()
            && !vpinball_finds_ini_itself(&self.vpx_config, &self.vpx_executable);
        custom.then_some(self.vpx_config.as_path())
    }

    /// This path can be absolute or relative.
    /// In case it is relative, it will need to be resolved relative to the table vpx file.
    pub fn configured_pinmame_folder(&self) -> Option<PathBuf> {
        // first we try to read the ini file
        if !self.vpx_config.exists() {
            return None;
        }
        // Tolerate a broken VPinballX.ini: the file is owned by vpinball
        // (vpxtool only reads it for `PinMAMEPath`) and vpinball has been
        // known to emit malformed lines. The empty key in the [Version]
        // section (vpinball#776) is skipped by VPinballConfig, for anything
        // else we can't parse, fall back to None - the caller treats that as "no
        // configured PinMAMEPath" and still searches the global and
        // per-table pinmame folders.
        let vpinball_config = match VPinballConfig::read(&self.vpx_config) {
            Ok(config) => config,
            Err(e) => {
                warn!(
                    "Unable to parse vpinball ini {}: {}. Continuing without the configured PinMAMEPath; \
                     rom/altsound/altcolor lookups fall back to the global and per-table pinmame folders.",
                    self.vpx_config.display(),
                    e,
                );
                return None;
            }
        };
        if let Some(value) = vpinball_config.get_pinmame_path() {
            if value.trim().is_empty() {
                return None;
            }
            let path = PathBuf::from(value);
            return Some(path);
        }
        None
    }
}

pub fn config_path() -> Option<PathBuf> {
    let home_directory_configuration_path = home_config_path();
    if home_directory_configuration_path.exists() {
        return Some(home_directory_configuration_path);
    }
    // migrate old config file if it exists
    let old_config_path = old_home_config_path();
    if old_config_path.exists() {
        crate::println!(
            "Migrating config file from {old_config_path:?} to {home_directory_configuration_path:?}"
        ).ok();
        std::fs::create_dir_all(home_directory_configuration_path.parent().unwrap()).ok()?;
        std::fs::rename(&old_config_path, &home_directory_configuration_path).ok()?;
        return Some(home_directory_configuration_path);
    }
    let local_configuration_path = local_config_path();
    if local_configuration_path.exists() {
        return Some(local_configuration_path);
    }
    None
}

pub enum SetupConfigResult {
    Configured(PathBuf),
    Existing(PathBuf),
}

/// Setup the config file if it doesn't exist
///
/// This might require user input!
pub fn setup_config() -> io::Result<SetupConfigResult> {
    // TODO check if the config file already exists
    let existing_config_path = config_path();
    match existing_config_path {
        Some(path) => Ok(SetupConfigResult::Existing(path)),
        None => {
            // TODO avoid stdout interaction here
            crate::println!("Warning: Failed find a config file.")?;
            let new_config = create_default_config()?;
            Ok(SetupConfigResult::Configured(new_config.0))
        }
    }
}

/// Load the config file if it exists, otherwise create a new one
///
/// This might require user input!
pub fn load_or_setup_config() -> io::Result<(PathBuf, ResolvedConfig)> {
    match load_config()? {
        Some(loaded) => Ok(loaded),
        None => {
            // TODO avoid stdout interaction here
            crate::println!("Warning: Failed find a config file.")?;
            create_default_config()
        }
    }
}

pub fn load_config() -> io::Result<Option<(PathBuf, ResolvedConfig)>> {
    match config_path() {
        Some(config_path) => {
            let config = read_config(&config_path)?;
            Ok(Some((config_path, config)))
        }
        None => Ok(None),
    }
}

fn read_config(config_path: &Path) -> io::Result<ResolvedConfig> {
    let figment = Figment::new().merge(Toml::file(config_path));
    let config: Config = figment.extract().map_err(|e| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Failed to load config file: {e}"),
        )
    })?;
    // apply defaults
    // TODO we might want to suggest the value in the config file by having it empty with a comment
    let tables_folder = config
        .tables_folder
        .unwrap_or(default_tables_root(&config.vpx_executable));
    let vpx_config = config
        .vpx_config
        .unwrap_or_else(|| default_vpinball_ini_file(&config.vpx_executable));

    // generate launch templates if not set
    let launch_templates = config.launch_templates.unwrap_or_else(|| {
        // normal, force fullscreen, force windowed
        generate_default_launch_templates(&config.vpx_executable)
    });

    let menu_keys = KeyMap::new(
        &config
            .frontend
            .and_then(|frontend| frontend.keys)
            .unwrap_or_default(),
    )
    .map_err(|e| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Failed to load config file: {e}"),
        )
    })?;

    let resolved_config = ResolvedConfig {
        vpx_executable: config.vpx_executable,
        launch_templates,
        vpx_config,
        tables_folder: tables_folder.clone(),
        tables_index_path: tables_index_path(&tables_folder),
        tables_scan_max_depth: config.tables_scan_max_depth,
        diff: config.diff,
        editor: config.editor,
        vpxz_excludes: config.vpxz_excludes.unwrap_or_else(default_vpxz_excludes),
        menu_keys,
    };
    Ok(resolved_config)
}

fn generate_default_launch_templates(vpx_executable: &Path) -> Vec<LaunchTemplate> {
    // Only the basic Launch template is shipped by default. The previous
    // "Launch Fullscreen"/"Launch Windowed" templates relied on
    // -EnableTrueFullscreen/-DisableTrueFullscreen, which are deprecated and
    // not compiled into modern (BGFX) vpinball builds. Users who want forced
    // modes can define extra templates pointing at their own ini variants
    // via vpinball_config (passed to vpinball as -Ini <path>).
    let default_env = HashMap::from([
        ("SDL_VIDEODRIVER".to_string(), "".to_string()),
        ("SDL_RENDER_DRIVER".to_string(), "".to_string()),
    ]);

    vec![LaunchTemplate {
        name: "Launch".to_string(),
        executable: vpx_executable.to_owned(),
        arguments: None,
        env: Some(default_env),
        vpinball_config: None,
    }]
}

pub fn tables_index_path(tables_folder: &Path) -> PathBuf {
    tables_folder.join("vpxtool_index.json")
}

pub fn clear_config() -> io::Result<Option<PathBuf>> {
    let config_path = config_path();
    match config_path {
        Some(path) => {
            std::fs::remove_file(&path)?;
            Ok(Some(path))
        }
        None => Ok(None),
    }
}

fn local_config_path() -> PathBuf {
    Path::new(CONFIGURATION_FILE_NAME).to_path_buf()
}

fn old_home_config_path() -> PathBuf {
    dirs::config_dir().unwrap().join(CONFIGURATION_FILE_NAME)
}

fn home_config_path() -> PathBuf {
    dirs::config_dir()
        .unwrap()
        .join("vpxtool")
        .join(CONFIGURATION_FILE_NAME)
}

fn default_vpinball_ini_file(vpx_executable_path: &Path) -> PathBuf {
    // Batocera ships an opinionated layout that pre-dates the SDL pref-path
    // scheme; honour it when the marker exists.
    let batocera_path = PathBuf::from("/userdata/system/configs/vpinball/VPinballX.ini");
    if batocera_path.exists() {
        return batocera_path;
    }

    // Modern vpinball stores its ini at
    //   <SDL_GetPrefPath("VPinballX")>/<MAJOR>.<MINOR>/VPinballX.ini
    // SDL_GetPrefPath maps to dirs::data_dir() on all three platforms (Linux
    // ~/.local/share, macOS ~/Library/Application Support, Windows %AppData%).
    // VPX tool target configuration is 10.9, stored in the 10.9 SDL
    // preference directory.
    if let Some(data_dir) = dirs::data_dir()
        && let Some(path) = vpinball_10_9_ini(&data_dir.join("VPinballX"))
    {
        return path;
    }

    legacy_vpinball_ini(vpx_executable_path)
}

fn vpinball_10_9_ini(base: &Path) -> Option<PathBuf> {
    let dir = base.join(format!("{}.{}", VPINBALL_10_9.0, VPINBALL_10_9.1));
    let ini = dir.join("VPinballX.ini");
    ini.exists().then_some(ini)
}

fn parse_major_minor(s: &str) -> Option<(u32, u32)> {
    let mut parts = s.splitn(2, '.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    Some((major, minor))
}

fn vpinball_finds_ini_itself(ini: &Path, vpx_executable: &Path) -> bool {
    ini == legacy_vpinball_ini(vpx_executable)
        || dirs::data_dir().is_some_and(|d| is_versioned_pref_ini(ini, &d.join("VPinballX")))
}

/// Whether `ini` is `<base>/<MAJOR>.<MINOR>/VPinballX.ini`
fn is_versioned_pref_ini(ini: &Path, base: &Path) -> bool {
    ini.file_name().is_some_and(|name| name == "VPinballX.ini")
        && ini.parent().is_some_and(|dir| {
            dir.parent() == Some(base)
                && dir
                    .file_name()
                    .and_then(|name| name.to_str())
                    .and_then(parse_major_minor)
                    .is_some()
        })
}

/// If the saved `vpx_config` is the legacy auto-generated default and the
/// resolver would now pick something different (typically because the user
/// upgraded vpinball and it migrated to the SDL pref path), return the
/// modern path so callers can prompt the user to update their config.
///
/// Returns None if the saved path is custom (not the legacy default), or if
/// the resolver agrees with the saved path.
pub fn stale_vpx_config_suggestion(saved: &Path, vpx_executable: &Path) -> Option<PathBuf> {
    if saved != legacy_vpinball_ini(vpx_executable) {
        return None;
    }
    let resolved = default_vpinball_ini_file(vpx_executable);
    (resolved != saved).then_some(resolved)
}

/// Rewrite the saved vpxtool config with `vpx_config` set to the given path.
/// All other fields are preserved from the on-disk file, along with comments,
/// blank lines, and field ordering (uses `toml_edit` for in-place edits).
pub fn rewrite_vpx_config(config_file: &Path, vpx_config: &Path) -> io::Result<()> {
    let toml_str = std::fs::read_to_string(config_file)?;
    let mut doc: toml_edit::DocumentMut = toml_str.parse().map_err(io::Error::other)?;
    doc["vpx_config"] = toml_edit::value(vpx_config.to_string_lossy().into_owned());
    std::fs::write(config_file, doc.to_string())
}

fn legacy_vpinball_ini(vpx_executable_path: &Path) -> PathBuf {
    if cfg!(target_os = "windows") {
        vpx_executable_path.parent().unwrap().join("VPinballX.ini")
    } else {
        dirs::home_dir()
            .unwrap()
            .join(".vpinball")
            .join("VPinballX.ini")
    }
}

/// Create a default config file
///
/// This requires user input!
fn create_default_config() -> io::Result<(PathBuf, ResolvedConfig)> {
    let local_configuration_path = local_config_path();
    let home_directory_configuration_path = home_config_path();
    let choices: Vec<(&str, String)> = vec![
        (
            "Home",
            home_directory_configuration_path
                .to_string_lossy()
                .to_string(),
        ),
        (
            "Local",
            local_configuration_path.to_string_lossy().to_string(),
        ),
    ];

    let selection_opt = Select::with_theme(&ColorfulTheme::default())
        .with_prompt("Choose a configuration location:")
        .default(0)
        .items(
            choices
                .iter()
                .map(|(choice, description)| format!("{choice} \x1b[90m{description}\x1b[0m"))
                .collect::<Vec<_>>(),
        )
        .interact_opt()?;

    let config_file = if let Some(index) = selection_opt {
        let (_selected_choice, path) = (&choices[index].0, &choices[index].1);
        PathBuf::from(path)
    } else {
        unreachable!("Failed to select a configuration file path.");
    };

    let mut vpx_executable = default_vpinball_executable();

    if !vpx_executable.exists() {
        crate::println!("Warning: Failed to detect the vpinball executable.")?;
        crate::print!("vpinball executable path: ")?;
        io::stdout().flush().expect("Failed to flush stdout");

        let mut new_executable_path = String::new();
        io::stdin()
            .read_line(&mut new_executable_path)
            .expect("Failed to read line");

        vpx_executable = PathBuf::from(new_executable_path.trim().to_string());

        if !vpx_executable.exists() {
            crate::println!("Error: input file path wasn't found.")?;
            crate::println!("Executable path is not set. ")?;
            std::process::exit(1);
        }
    }

    write_default_config(&config_file, &vpx_executable)?;

    let resolved_config = read_config(&config_file)?;
    Ok((config_file, resolved_config))
}

fn write_default_config(config_file: &Path, vpx_executable: &Path) -> io::Result<()> {
    let launch_templates = generate_default_launch_templates(vpx_executable);

    let vpx_config = default_vpinball_ini_file(vpx_executable);
    let tables_folder = default_tables_root(vpx_executable);
    let config = Config {
        vpx_executable: vpx_executable.to_owned(),
        launch_templates: Some(launch_templates),
        vpx_config: Some(vpx_config.clone()),
        tables_folder: Some(tables_folder.clone()),
        tables_scan_max_depth: None,
        diff: None,
        editor: None,
        vpxz_excludes: None,
        frontend: None,
    };
    write_config(config_file, &config)?;
    Ok(())
}

fn write_config(config_file: &Path, config: &Config) -> io::Result<()> {
    let toml = toml::to_string(&config).unwrap();
    // make sure the parent directory exists
    if let Some(parent) = config_file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = File::create(config_file)?;
    file.write_all(toml.as_bytes())
}

pub fn default_tables_root(vpx_executable: &Path) -> PathBuf {
    // when on macos we assume that the tables are in ~/.vpinball/tables
    if cfg!(target_os = "macos") {
        dirs::home_dir().unwrap().join(".vpinball").join("tables")
    } else {
        vpx_executable.parent().unwrap().join("tables")
    }
}

/// Overrides and search hints for resolving a player/config without prompting.
///
/// Used by headless commands (notably `capture`) that must work in a plain
/// shell where no `vpxtool.cfg` exists and stdin is not a terminal.
#[derive(Debug, Clone, Default)]
pub struct CaptureConfigOverrides {
    pub vpx_executable: Option<PathBuf>,
    pub vpx_config: Option<PathBuf>,
    pub tables_folder: Option<PathBuf>,
    pub search_dirs: Vec<PathBuf>,
}

#[derive(Debug)]
pub struct CaptureConfig {
    /// Where the player executable came from: `--vpinball`,
    /// `VPX_PLAYER_EXE`, `vpxtool config`, or `auto-discovered`.
    pub origin: String,
    /// Existing config file that was loaded, if any. Headless resolution never
    /// creates or rewrites a config file.
    pub config_path: Option<PathBuf>,
    pub config: ResolvedConfig,
}

/// Player executable names recognised during non-interactive discovery,
/// newest/typical first.
pub const DISCOVERABLE_VPINBALL_NAMES: &[&str] = &[
    "VPinballX_BGFX64.exe",
    "VPinballX64.exe",
    "VPinballX.exe",
    "VPinballX_BGFX.exe",
    "VPinballX_GL.exe",
    "VPinballX_BGFX",
    "VPinballX_GL",
    "vpinball",
];

/// Find a Visual Pinball executable in the given directories.
///
/// Search is deterministic: directories in order, then
/// [`DISCOVERABLE_VPINBALL_NAMES`] in order. Returns the first existing file.
pub fn discover_vpinball_executable(dirs: &[PathBuf]) -> Option<PathBuf> {
    for dir in dirs {
        if !dir.is_dir() {
            continue;
        }
        for name in DISCOVERABLE_VPINBALL_NAMES {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Directories worth searching for a player executable when no config file
/// exists: explicit hints first, then the current directory and the directory
/// holding the running binary.
pub fn capture_search_dirs(extra: &[PathBuf]) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut push = |path: PathBuf| {
        if !path.as_os_str().is_empty() && !dirs.iter().any(|existing| existing == &path) {
            dirs.push(path);
        }
    };
    for dir in extra {
        push(dir.clone());
    }
    if let Ok(cwd) = env::current_dir() {
        push(cwd);
    }
    if let Ok(exe) = env::current_exe()
        && let Some(parent) = exe.parent()
    {
        push(parent.to_path_buf());
    }
    dirs
}

fn missing_player_error(detail: &str, checked: &[PathBuf]) -> io::Error {
    let mut message = format!(
        "{detail}. Pass --vpinball <path> to the capture command, set VPX_PLAYER_EXE to the Visual Pinball executable, \
         or place VPinballX_BGFX64.exe beside the table/vpx-mcp (or set vpx_executable in vpxtool.cfg)"
    );
    if !checked.is_empty() {
        message.push_str("; searched: ");
        message.push_str(
            &checked
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(", "),
        );
    }
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

/// Resolve the player/config for a non-interactive command such as `capture`.
///
/// Resolution order (never prompts and never writes a config file):
/// 1. explicit override (`--vpinball` / `--vpinball-ini` / `--tables-folder`);
/// 2. `VPX_PLAYER_EXE` environment variable;
/// 3. an existing `vpxtool.cfg`;
/// 4. auto-discovery beside the table, in the current directory, beside the
///    running executable, or at the platform default location.
///
/// Missing inputs produce an actionable error naming the remedy instead of
/// opening an interactive prompt.
pub fn resolve_capture_config(overrides: &CaptureConfigOverrides) -> io::Result<CaptureConfig> {
    let loaded = load_config()?;
    let (config_path, existing) = match loaded {
        Some((path, config)) => (Some(path), Some(config)),
        None => (None, None),
    };

    let mut searched = Vec::new();
    let (vpx_executable, origin) = if let Some(explicit) = &overrides.vpx_executable {
        if !explicit.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "vpinball executable not found at {} (from --vpinball); pass an existing Visual Pinball executable",
                    explicit.display()
                ),
            ));
        }
        (explicit.clone(), "--vpinball".to_string())
    } else if let Some(env_player) = env::var_os("VPX_PLAYER_EXE").filter(|v| !v.is_empty()) {
        let path = PathBuf::from(env_player);
        if !path.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "VPX_PLAYER_EXE points to a missing file {}; set it to the Visual Pinball executable or pass --vpinball <path>",
                    path.display()
                ),
            ));
        }
        (path, "VPX_PLAYER_EXE".to_string())
    } else if let Some(configured) = existing
        .as_ref()
        .map(|config| config.vpx_executable.clone())
        .filter(|path| path.is_file())
    {
        (configured, "vpxtool config".to_string())
    } else {
        let mut dirs = capture_search_dirs(&overrides.search_dirs);
        if let Some(configured) = existing
            .as_ref()
            .map(|config| config.vpx_executable.clone())
        {
            if let Some(parent) = configured.parent() {
                dirs.push(parent.to_path_buf());
            }
            searched.push(configured);
        }
        let default = default_vpinball_executable();
        if let Some(parent) = default.parent() {
            dirs.push(parent.to_path_buf());
        }
        searched.extend(dirs.iter().cloned());
        match discover_vpinball_executable(&dirs) {
            Some(found) => (found, "auto-discovered".to_string()),
            None => {
                if default.is_file() {
                    (default, "default location".to_string())
                } else {
                    return Err(missing_player_error(
                        "cannot find the Visual Pinball executable",
                        &searched,
                    ));
                }
            }
        }
    };

    let vpx_config = if let Some(explicit_ini) = &overrides.vpx_config {
        if !explicit_ini.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "vpinball ini not found at {} (from --vpinball-ini); pass an existing VPinballX.ini or omit the flag",
                    explicit_ini.display()
                ),
            ));
        }
        explicit_ini.clone()
    } else if let Some(configured_ini) = existing
        .as_ref()
        .map(|config| config.vpx_config.clone())
        .filter(|path| path.is_file())
    {
        configured_ini
    } else {
        default_vpinball_ini_file(&vpx_executable)
    };

    let tables_folder = overrides
        .tables_folder
        .clone()
        .or_else(|| existing.as_ref().map(|config| config.tables_folder.clone()))
        .unwrap_or_else(|| default_tables_root(&vpx_executable));
    let tables_index_path = tables_index_path(&tables_folder);

    let config = if let Some(mut config) = existing {
        config.vpx_executable = vpx_executable;
        config.vpx_config = vpx_config;
        config.tables_folder = tables_folder;
        config.tables_index_path = tables_index_path;
        config
    } else {
        let launch_templates = generate_default_launch_templates(&vpx_executable);
        ResolvedConfig {
            vpx_executable: vpx_executable.clone(),
            launch_templates,
            vpx_config,
            tables_folder,
            tables_index_path,
            tables_scan_max_depth: None,
            diff: None,
            editor: None,
            vpxz_excludes: default_vpxz_excludes(),
            menu_keys: KeyMap::new(&MenuKeys::default()).map_err(|e| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("Invalid menu keys: {e}"),
                )
            })?,
        }
    };

    Ok(CaptureConfig {
        origin,
        config_path,
        config,
    })
}

fn default_vpinball_executable() -> PathBuf {
    if cfg!(target_os = "windows") {
        // baller installer default
        let dir = PathBuf::from("c:\\vPinball\\VisualPinball");
        let exe = dir.join("VPinballX64.exe");

        // Check current directory
        let local = env::current_dir().unwrap();
        if local.join("VPinballX64.exe").exists() {
            local.join("VPinballX64.exe")
        } else if local.join("VPinballX.exe").exists() {
            local.join("VPinballX.exe")
        } else if exe.exists() {
            exe
        } else {
            dir.join("VPinballX.exe")
        }
    } else if cfg!(target_os = "macos") {
        let dmg_install =
            PathBuf::from("/Applications/VPinballX_GL.app/Contents/MacOS/VPinballX_GL");
        if dmg_install.exists() {
            dmg_install
        } else {
            let mut local = env::current_dir().unwrap();
            local = local.join("VPinballX_GL");
            local
        }
    } else {
        let mut local = env::current_dir().unwrap();
        local = local.join("VPinballX_GL");

        if local.exists() {
            local
        } else {
            let home = dirs::home_dir().unwrap();
            home.join("vpinball").join("vpinball").join("VPinballX_GL")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use testdir::testdir;

    fn launch_ini_config(vpx_config: PathBuf) -> ResolvedConfig {
        ResolvedConfig {
            vpx_executable: PathBuf::from("/opt/vpinball/VPinballX_BGFX"),
            launch_templates: vec![],
            vpx_config,
            tables_folder: PathBuf::from("/tables"),
            tables_index_path: PathBuf::from("/tables/vpxtool_index.json"),
            tables_scan_max_depth: None,
            diff: None,
            editor: None,
            vpxz_excludes: vec![],
            menu_keys: KeyMap::default(),
        }
    }

    fn launch_ini_template(vpinball_config: Option<PathBuf>) -> LaunchTemplate {
        LaunchTemplate {
            name: "Launch".to_string(),
            executable: PathBuf::from("/opt/vpinball/VPinballX_BGFX"),
            arguments: None,
            env: None,
            vpinball_config,
        }
    }

    #[test]
    fn test_discover_vpinball_executable_finds_bgfx_and_respects_order() -> io::Result<()> {
        let root = testdir!();
        let old_dir = root.join("old");
        let bgfx_dir = root.join("bgfx");
        let both_dir = root.join("both");
        std::fs::create_dir_all(&old_dir)?;
        std::fs::create_dir_all(&bgfx_dir)?;
        std::fs::create_dir_all(&both_dir)?;
        std::fs::write(old_dir.join("VPinballX.exe"), b"fixture")?;
        std::fs::write(bgfx_dir.join("VPinballX_BGFX64.exe"), b"fixture")?;
        std::fs::write(both_dir.join("VPinballX.exe"), b"fixture")?;
        std::fs::write(both_dir.join("VPinballX_BGFX64.exe"), b"fixture")?;
        // Directory order is honoured.
        assert_eq!(
            discover_vpinball_executable(&[old_dir.clone(), bgfx_dir.clone()]),
            Some(old_dir.join("VPinballX.exe"))
        );
        // Within one directory the BGFX name wins over the older exe name.
        assert_eq!(
            discover_vpinball_executable(&[both_dir.clone()]),
            Some(both_dir.join("VPinballX_BGFX64.exe"))
        );
        // Missing names are skipped.
        assert_eq!(
            discover_vpinball_executable(&[root.join("empty"), bgfx_dir.clone()]),
            Some(bgfx_dir.join("VPinballX_BGFX64.exe"))
        );
        Ok(())
    }

    #[test]
    fn test_resolve_capture_config_uses_explicit_overrides() -> io::Result<()> {
        let dir = testdir!();
        let player = dir.join("VPinballX_BGFX64.cmd");
        let ini = dir.join("VPinballX.ini");
        let tables = dir.join("tables");
        std::fs::create_dir_all(&tables)?;
        std::fs::write(&player, b"stub")?;
        std::fs::write(&ini, b"[Version]\n")?;
        let resolved = resolve_capture_config(&CaptureConfigOverrides {
            vpx_executable: Some(player.clone()),
            vpx_config: Some(ini.clone()),
            tables_folder: Some(tables.clone()),
            search_dirs: vec![],
        })?;
        assert_eq!(resolved.origin, "--vpinball");
        assert_eq!(resolved.config.vpx_executable, player);
        assert_eq!(resolved.config.vpx_config, ini);
        assert_eq!(resolved.config.tables_folder, tables);
        Ok(())
    }

    #[test]
    fn test_resolve_capture_config_missing_explicit_player_names_remedy() -> io::Result<()> {
        let dir = testdir!();
        let missing = dir.join("does-not-exist.exe");
        let err = resolve_capture_config(&CaptureConfigOverrides {
            vpx_executable: Some(missing.clone()),
            ..CaptureConfigOverrides::default()
        })
        .unwrap_err();
        let message = err.to_string();
        assert!(message.contains("does-not-exist.exe"), "{message}");
        assert!(message.contains("--vpinball"), "{message}");
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        Ok(())
    }

    #[test]
    fn test_launch_ini_prefers_template_ini() -> io::Result<()> {
        let custom = testdir!().join("custom.ini");
        File::create(&custom)?;
        let template_ini = PathBuf::from("/does/not/exist/template.ini");
        let config = launch_ini_config(custom);
        let template = launch_ini_template(Some(template_ini.clone()));
        assert_eq!(config.launch_ini(&template), Some(template_ini.as_path()));
        Ok(())
    }

    #[test]
    fn test_launch_ini_falls_back_to_custom_vpx_config() -> io::Result<()> {
        let custom = testdir!().join("custom.ini");
        File::create(&custom)?;
        let config = launch_ini_config(custom.clone());
        let template = launch_ini_template(None);
        assert_eq!(config.launch_ini(&template), Some(custom.as_path()));
        Ok(())
    }

    #[test]
    fn test_launch_ini_skips_missing_vpx_config() {
        let config = launch_ini_config(testdir!().join("missing.ini"));
        assert_eq!(config.launch_ini(&launch_ini_template(None)), None);
    }

    #[test]
    fn test_is_versioned_pref_ini() {
        let base = Path::new("/data/VPinballX");
        assert!(is_versioned_pref_ini(
            Path::new("/data/VPinballX/10.8/VPinballX.ini"),
            base
        ));
        for other in [
            "/data/VPinballX/VPinballX.ini",
            "/data/VPinballX/10.8/fullscreen.ini",
            "/data/VPinballX/custom/VPinballX.ini",
            "/elsewhere/10.8/VPinballX.ini",
        ] {
            assert!(!is_versioned_pref_ini(Path::new(other), base), "{other}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_write_default_config_linux() -> io::Result<()> {
        use std::io::Read;
        let temp_dir = testdir!();
        let config_file = temp_dir.join(CONFIGURATION_FILE_NAME);
        write_default_config(&config_file, &PathBuf::from("/home/me/vpinball"))?;
        // print the config file
        let mut file = File::open(&config_file)?;
        let mut contents = String::new();
        file.read_to_string(&mut contents)?;
        crate::println!("Config file contents: {contents}")?;
        let config = read_config(&config_file)?;
        assert_eq!(
            config,
            ResolvedConfig {
                vpx_executable: PathBuf::from("/home/me/vpinball"),
                launch_templates: vec!(LaunchTemplate {
                    name: "Launch".to_string(),
                    executable: PathBuf::from("/home/me/vpinball"),
                    arguments: None,
                    env: Some(HashMap::from([
                        ("SDL_VIDEODRIVER".to_string(), "".to_string()),
                        ("SDL_RENDER_DRIVER".to_string(), "".to_string()),
                    ])),
                    vpinball_config: None,
                },),

                vpx_config: default_vpinball_ini_file(&PathBuf::from("/home/me/vpinball")),
                tables_folder: PathBuf::from("/home/me/tables"),
                tables_index_path: PathBuf::from("/home/me/tables/vpxtool_index.json"),
                tables_scan_max_depth: None,
                diff: None,
                editor: None,
                vpxz_excludes: default_vpxz_excludes(),
                menu_keys: KeyMap::default(),
            }
        );
        Ok(())
    }

    #[test]
    fn test_read_frontend_keys() -> io::Result<()> {
        let temp_dir = testdir!();
        let config_file = temp_dir.join(CONFIGURATION_FILE_NAME);
        std::fs::write(
            &config_file,
            "vpx_executable = \"/tmp/test/vpinball\"\n\
             [frontend.keys]\n\
             search = [\"s\"]\n",
        )?;
        let config = read_config(&config_file)?;
        assert_eq!(config.menu_keys.label(crate::menu::Action::Search), "s");
        assert_eq!(config.menu_keys.label(crate::menu::Action::Back), "esc/q");
        Ok(())
    }

    #[test]
    fn test_conflicting_frontend_keys_fail_to_load() -> io::Result<()> {
        let temp_dir = testdir!();
        let config_file = temp_dir.join(CONFIGURATION_FILE_NAME);
        std::fs::write(
            &config_file,
            "vpx_executable = \"/tmp/test/vpinball\"\n\
             [frontend.keys]\n\
             search = [\"q\"]\n",
        )?;
        let error = read_config(&config_file).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert!(error.to_string().contains("bound to both"), "{error}");
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_read_launch_template_with_vpinball_config() -> io::Result<()> {
        let temp_dir = testdir!();
        let config_file = temp_dir.join(CONFIGURATION_FILE_NAME);
        let mut file = File::create(&config_file)?;
        file.write_all(
            b"vpx_executable = \"/tmp/test/vpinball\"\n\
              \n\
              [[launch_templates]]\n\
              name = \"Launch BGFX\"\n\
              executable = \"/tmp/test/VPinballX_BGFX\"\n\
              vpinball_config = \"/tmp/test/VPinballX_BGFX.ini\"\n\
              \n\
              [[launch_templates]]\n\
              name = \"Launch GL\"\n\
              executable = \"/tmp/test/VPinballX_GL\"\n",
        )?;

        let config = read_config(&config_file)?;

        assert_eq!(
            config.launch_templates,
            vec![
                LaunchTemplate {
                    name: "Launch BGFX".to_string(),
                    executable: PathBuf::from("/tmp/test/VPinballX_BGFX"),
                    arguments: None,
                    env: None,
                    vpinball_config: Some(PathBuf::from("/tmp/test/VPinballX_BGFX.ini")),
                },
                LaunchTemplate {
                    name: "Launch GL".to_string(),
                    executable: PathBuf::from("/tmp/test/VPinballX_GL"),
                    arguments: None,
                    env: None,
                    vpinball_config: None,
                },
            ]
        );
        Ok(())
    }

    #[test]
    fn test_read_config_with_tables_scan_max_depth() -> io::Result<()> {
        let temp_dir = testdir!();
        let config_file = temp_dir.join(CONFIGURATION_FILE_NAME);
        let mut file = File::create(&config_file)?;
        file.write_all(
            b"vpx_executable = \"/tmp/test/vpinball\"\n\
              tables_scan_max_depth = 2\n",
        )?;

        let config = read_config(&config_file)?;
        assert_eq!(config.tables_scan_max_depth, Some(2));
        Ok(())
    }

    // test that we can read an incomplete config file with missing tables_folder
    #[cfg(target_os = "linux")]
    #[test]
    fn test_read_incomplete_config_linux() -> io::Result<()> {
        let temp_dir = testdir!();
        let config_file = temp_dir.join(CONFIGURATION_FILE_NAME);
        let mut file = File::create(&config_file)?;
        file.write_all(b"vpx_executable = \"/tmp/test/vpinball\"")?;

        let config = read_config(&config_file)?;

        assert_eq!(
            config,
            ResolvedConfig {
                vpx_executable: PathBuf::from("/tmp/test/vpinball"),
                launch_templates: vec!(LaunchTemplate {
                    name: "Launch".to_string(),
                    executable: PathBuf::from("/tmp/test/vpinball"),
                    arguments: None,
                    env: Some(HashMap::from([
                        ("SDL_VIDEODRIVER".to_string(), "".to_string()),
                        ("SDL_RENDER_DRIVER".to_string(), "".to_string()),
                    ])),
                    vpinball_config: None,
                },),
                vpx_config: default_vpinball_ini_file(&PathBuf::from("/tmp/test/vpinball")),
                tables_folder: PathBuf::from("/tmp/test/tables"),
                tables_index_path: PathBuf::from("/tmp/test/tables/vpxtool_index.json"),
                tables_scan_max_depth: None,
                diff: None,
                editor: None,
                vpxz_excludes: default_vpxz_excludes(),
                menu_keys: KeyMap::default(),
            }
        );
        Ok(())
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn test_read_incomplete_config_macos() -> io::Result<()> {
        let temp_dir = testdir!();
        let config_file = temp_dir.join(CONFIGURATION_FILE_NAME);
        let mut file = File::create(&config_file)?;
        file.write_all(b"vpx_executable = \"/tmp/test/vpinball\"")?;

        let config = read_config(&config_file)?;

        let expected_tables_dir = dirs::home_dir().unwrap().join(".vpinball").join("tables");
        assert_eq!(
            config,
            ResolvedConfig {
                vpx_executable: PathBuf::from("/tmp/test/vpinball"),
                launch_templates: vec!(LaunchTemplate {
                    name: "Launch".to_string(),
                    executable: PathBuf::from("/tmp/test/vpinball"),
                    arguments: None,
                    env: Some(HashMap::from([
                        ("SDL_VIDEODRIVER".to_string(), "".to_string()),
                        ("SDL_RENDER_DRIVER".to_string(), "".to_string()),
                    ])),
                    vpinball_config: None,
                }),
                vpx_config: default_vpinball_ini_file(&PathBuf::from("/tmp/test/vpinball")),
                tables_folder: expected_tables_dir.clone(),
                tables_index_path: expected_tables_dir.join("vpxtool_index.json"),
                tables_scan_max_depth: None,
                diff: None,
                editor: None,
                vpxz_excludes: default_vpxz_excludes(),
                menu_keys: KeyMap::default(),
            }
        );
        Ok(())
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn test_read_incomplete_config_windows() -> io::Result<()> {
        let temp_dir = testdir!();
        let config_file = temp_dir.join(CONFIGURATION_FILE_NAME);
        let mut file = File::create(&config_file)?;
        file.write_all(b"vpx_executable = \"C:\\\\test\\\\vpinball\"")?;

        let config = read_config(&config_file)?;

        assert_eq!(
            config,
            ResolvedConfig {
                vpx_executable: PathBuf::from("C:\\test\\vpinball"),
                vpx_config: default_vpinball_ini_file(&PathBuf::from("C:\\test\\vpinball")),
                tables_folder: PathBuf::from("C:\\test\\tables"),
                tables_index_path: PathBuf::from("C:\\test\\tables\\vpxtool_index.json"),
                tables_scan_max_depth: None,
                diff: None,
                editor: None,
                vpxz_excludes: default_vpxz_excludes(),
                menu_keys: KeyMap::default(),
                launch_templates: vec!(LaunchTemplate {
                    name: "Launch".to_string(),
                    executable: PathBuf::from("C:\\test\\vpinball"),
                    arguments: None,
                    env: Some(HashMap::from([
                        ("SDL_VIDEODRIVER".to_string(), "".to_string()),
                        ("SDL_RENDER_DRIVER".to_string(), "".to_string()),
                    ])),
                    vpinball_config: None,
                })
            }
        );
        Ok(())
    }

    #[test]
    fn test_parse_major_minor() {
        assert_eq!(parse_major_minor("10.8"), Some((10, 8)));
        assert_eq!(parse_major_minor("10.10"), Some((10, 10)));
        assert_eq!(parse_major_minor("11.0"), Some((11, 0)));
        assert_eq!(parse_major_minor("10"), None);
        assert_eq!(parse_major_minor("10.8.0"), None);
        assert_eq!(parse_major_minor(""), None);
        assert_eq!(parse_major_minor("foo"), None);
    }

    #[test]
    fn test_vpinball_10_9_ini() -> io::Result<()> {
        // Layout under <base>:
        //   10.8/VPinballX.ini
        //   10.9/VPinballX.ini     <- target
        //   10.10/VPinballX.ini
        let base = testdir!().join("VPinballX");
        for version in ["10.8", "10.9", "10.10"] {
            let dir = base.join(version);
            std::fs::create_dir_all(&dir)?;
            File::create(dir.join("VPinballX.ini"))?;
        }

        let picked = vpinball_10_9_ini(&base).expect("expected a 10.9 ini path");
        assert_eq!(picked, base.join("10.9").join("VPinballX.ini"));
        Ok(())
    }

    #[test]
    fn test_vpinball_10_9_ini_returns_none_when_empty() {
        let base = testdir!().join("does-not-exist");
        assert_eq!(vpinball_10_9_ini(&base), None);
    }

    #[test]
    fn test_rewrite_vpx_config_preserves_comments_and_layout() -> io::Result<()> {
        // A user-edited config file: comments, blank lines, and a non-default
        // field ordering. After rewrite_vpx_config swaps the vpx_config value,
        // everything else must come through byte-faithfully.
        let temp_dir = testdir!();
        let config_file = temp_dir.join(CONFIGURATION_FILE_NAME);
        let original = "\
# vpxtool config for the tournament rig

vpx_executable = \"/home/me/vpinball\"

# old default - vpxtool will offer to fix this
vpx_config = \"/home/me/.vpinball/VPinballX.ini\"

# don't recurse beyond two levels
tables_scan_max_depth = 2
";
        std::fs::write(&config_file, original)?;

        let new_path = PathBuf::from("/home/me/.local/share/VPinballX/10.9/VPinballX.ini");
        rewrite_vpx_config(&config_file, &new_path)?;

        let after = std::fs::read_to_string(&config_file)?;
        let expected = original.replace(
            "/home/me/.vpinball/VPinballX.ini",
            "/home/me/.local/share/VPinballX/10.9/VPinballX.ini",
        );
        assert_eq!(after, expected);
        Ok(())
    }

    #[test]
    fn test_configured_pinmame_folder_tolerates_broken_ini() -> io::Result<()> {
        // configured_pinmame_folder must not panic on an ini that can't be
        // parsed; it returns None so downstream lookups fall back to the
        // global / per-table folders.
        let temp_dir = testdir!();
        let ini_path = temp_dir.join("VPinballX.ini");
        std::fs::write(
            &ini_path,
            "[Version\n\
             VPinball = 10819999\n\
             \n\
             [Standalone]\n\
             PinMAMEPath = /tmp/should-not-be-read\n",
        )?;
        let config = ResolvedConfig {
            vpx_executable: PathBuf::from("/tmp/vpinball"),
            vpx_config: ini_path,
            tables_folder: PathBuf::from("/tmp/tables"),
            tables_index_path: PathBuf::from("/tmp/tables/vpxtool_index.json"),
            tables_scan_max_depth: None,
            launch_templates: vec![],
            diff: None,
            editor: None,
            vpxz_excludes: default_vpxz_excludes(),
            menu_keys: KeyMap::default(),
        };

        // Must not panic; the broken ini is treated as unparseable.
        assert_eq!(config.configured_pinmame_folder(), None);
        Ok(())
    }

    #[test]
    fn test_configured_pinmame_folder_skips_empty_key() -> io::Result<()> {
        // Real-world reproducer for vpinball#776: vpinball writes an empty-key
        // line in the [Version] section, which strict INI parsers reject.
        let temp_dir = testdir!();
        let ini_path = temp_dir.join("VPinballX.ini");
        std::fs::write(
            &ini_path,
            "[Version]\n\
             VPinball = 10819999\n\
             SomeTable = 1.0\n\
              = \n\
             \n\
             [Standalone]\n\
             PinMAMEPath = /tmp/pinmame\n",
        )?;
        let config = ResolvedConfig {
            vpx_executable: PathBuf::from("/tmp/vpinball"),
            vpx_config: ini_path,
            tables_folder: PathBuf::from("/tmp/tables"),
            tables_index_path: PathBuf::from("/tmp/tables/vpxtool_index.json"),
            tables_scan_max_depth: None,
            launch_templates: vec![],
            diff: None,
            editor: None,
            vpxz_excludes: default_vpxz_excludes(),
            menu_keys: KeyMap::default(),
        };

        assert_eq!(
            config.configured_pinmame_folder(),
            Some(PathBuf::from("/tmp/pinmame"))
        );
        Ok(())
    }
}
