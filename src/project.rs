//! Read-only project discovery. Path validation does not defend against adversarial filesystem races.

use anyhow::{Context, Result, bail};
use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    cell::Cell,
    env, fs,
    io::Read,
    path::{Component, Path, PathBuf},
};
use walkdir::WalkDir;

pub const MANIFEST_FILE: &str = "vpx-project.toml";
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
const MAX_ENTRIES: usize = 10_000;

#[derive(Clone, Debug)]
pub struct ProjectWorkspace {
    root: PathBuf,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectManifest {
    pub project: Project,
    pub source: Source,
    pub build: Build,
    pub toolchain: Toolchain,
    pub validation: Validation,
    pub safety: Safety,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub name: String,
    pub version: String,
    pub schema_version: u32,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub directory: String,
    pub format: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Build {
    pub directory: String,
    pub filename: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Toolchain {
    pub vpxtool: String,
    pub vpx_target: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Validation {
    pub verify_structure: bool,
    pub audit_references: bool,
    pub check_missing_assets: bool,
    pub check_script_dependencies: bool,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Safety {
    pub allow_source_overwrite: bool,
    pub require_backup: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ProjectInfo {
    pub path: String,
    pub manifest: ProjectManifest,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ProjectSummary {
    pub path: String,
    pub name: String,
    pub version: String,
    pub schema_version: u32,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ProjectIssue {
    pub path: String,
    pub code: &'static str,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ProjectList {
    pub projects: Vec<ProjectSummary>,
    pub invalid_projects: Vec<ProjectIssue>,
    pub truncated: bool,
    pub skipped_entries: usize,
}

impl ProjectWorkspace {
    pub fn from_env(table_root: &Path) -> Result<Self> {
        let configured_root = env::var_os("VPX_PROJECTS_ROOT")
            .context("Set VPX_PROJECTS_ROOT to an existing project directory")?;
        let root = canonical_directory(&PathBuf::from(configured_root), "VPX_PROJECTS_ROOT")?;
        ensure_disjoint_roots(&root, "VPX_TABLES_ROOT", table_root)?;
        for name in ["VPX_ASSETS_ROOT", "VPX_OUTPUT_ROOT"] {
            if let Some(value) = env::var_os(name) {
                let path = canonical_directory(&PathBuf::from(value), name)?;
                ensure_disjoint_roots(&root, name, &path)?;
            }
        }
        Ok(Self { root })
    }

    pub fn open(&self, input: &str) -> Result<ProjectInfo> {
        let project_path = self.resolve(input)?;
        let manifest = read_manifest(&project_path)?;
        validate_declared_directories(&project_path, &manifest)?;
        Ok(ProjectInfo {
            path: input.replace('\\', "/"),
            manifest,
        })
    }

    pub fn discover(&self, max_depth: usize, limit: usize) -> Result<ProjectList> {
        if !(1..=8).contains(&max_depth) || !(1..=1000).contains(&limit) {
            bail!("max_depth must be 1–8 and limit must be 1–1000");
        }

        let mut projects = Vec::new();
        let mut invalid_projects = Vec::new();
        let mut skipped_entries = 0;
        let skipped_linked_entries = Cell::new(0);
        let mut truncated = false;
        for (index, entry) in WalkDir::new(&self.root)
            .follow_links(false)
            .max_depth(max_depth)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|entry| {
                if entry.depth() == 0 {
                    return true;
                }
                if entry.file_type().is_symlink() {
                    skipped_linked_entries.set(skipped_linked_entries.get() + 1);
                    return false;
                }
                if !entry.file_type().is_dir() {
                    return true;
                }
                match fs::symlink_metadata(entry.path()) {
                    Ok(metadata) if !is_reparse(&metadata) => true,
                    _ => {
                        skipped_linked_entries.set(skipped_linked_entries.get() + 1);
                        false
                    }
                }
            })
            .enumerate()
        {
            if index >= MAX_ENTRIES {
                truncated = true;
                break;
            }
            let Ok(entry) = entry else {
                skipped_entries += 1;
                continue;
            };
            if entry.depth() == 0 {
                continue;
            }
            if entry.file_type().is_symlink() {
                skipped_entries += 1;
                continue;
            }
            if !entry.file_type().is_dir() {
                continue;
            }
            let Ok(metadata) = fs::symlink_metadata(entry.path()) else {
                skipped_entries += 1;
                continue;
            };
            if is_reparse(&metadata) {
                skipped_entries += 1;
                continue;
            }
            let relative = match entry.path().strip_prefix(&self.root) {
                Ok(path) => match relative_text(path) {
                    Ok(path) => path,
                    Err(_) => {
                        skipped_entries += 1;
                        continue;
                    }
                },
                Err(_) => {
                    skipped_entries += 1;
                    continue;
                }
            };
            let manifest_path = entry.path().join(MANIFEST_FILE);
            match fs::symlink_metadata(&manifest_path) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => {
                    skipped_entries += 1;
                    continue;
                }
                Ok(_) => {}
            }
            if projects.len() + invalid_projects.len() >= limit {
                truncated = true;
                break;
            }
            match self.open(&relative) {
                Ok(info) => projects.push(ProjectSummary {
                    path: info.path,
                    name: info.manifest.project.name,
                    version: info.manifest.project.version,
                    schema_version: info.manifest.project.schema_version,
                }),
                Err(_) => invalid_projects.push(ProjectIssue {
                    path: relative,
                    code: "PROJECT_MANIFEST_INVALID",
                }),
            }
        }
        Ok(ProjectList {
            projects,
            invalid_projects,
            truncated,
            skipped_entries: skipped_entries + skipped_linked_entries.get(),
        })
    }

    fn resolve(&self, input: &str) -> Result<PathBuf> {
        let relative = safe_relative_path(input, "project path")?;
        let mut current = self.root.clone();
        for component in relative.components() {
            let Component::Normal(component) = component else {
                bail!("Project path must remain within VPX_PROJECTS_ROOT");
            };
            current.push(component);
            let metadata = fs::symlink_metadata(&current).context("Project path not found")?;
            if is_reparse(&metadata) {
                bail!("Project paths through symlinks or reparse points are refused");
            }
        }
        let path = dunce::canonicalize(&current).context("Project path not found")?;
        if !path.starts_with(&self.root) || !path.is_dir() {
            bail!("Expected a project directory within VPX_PROJECTS_ROOT");
        }
        Ok(path)
    }
}

fn canonical_directory(path: &Path, name: &str) -> Result<PathBuf> {
    let path = dunce::canonicalize(path).with_context(|| format!("Cannot resolve {name}"))?;
    if !path.is_dir() {
        bail!("{name} must be a directory");
    }
    Ok(path)
}

fn ensure_disjoint_roots(root: &Path, other_name: &str, other: &Path) -> Result<()> {
    if root.starts_with(other) || other.starts_with(root) {
        bail!("VPX_PROJECTS_ROOT must be separate from {other_name}");
    }
    Ok(())
}

fn read_manifest(project_path: &Path) -> Result<ProjectManifest> {
    let path = project_path.join(MANIFEST_FILE);
    let metadata = fs::symlink_metadata(&path).context("Project manifest not found")?;
    if !metadata.file_type().is_file() || is_reparse(&metadata) {
        bail!("Project manifest must be a regular file, not a link or reparse point");
    }
    if metadata.len() > MAX_MANIFEST_BYTES {
        bail!("Project manifest exceeds the size limit");
    }
    let mut contents = Vec::new();
    fs::File::open(path)
        .context("Project manifest is not readable")?
        .take(MAX_MANIFEST_BYTES + 1)
        .read_to_end(&mut contents)?;
    if contents.len() as u64 > MAX_MANIFEST_BYTES {
        bail!("Project manifest exceeds the size limit");
    }
    let contents = String::from_utf8(contents).context("Project manifest is not readable UTF-8")?;
    let manifest: ProjectManifest =
        toml::from_str(&contents).context("Project manifest is invalid TOML")?;
    validate_manifest(&manifest)?;
    Ok(manifest)
}

fn validate_manifest(manifest: &ProjectManifest) -> Result<()> {
    if manifest.project.schema_version != 1 {
        bail!("Unsupported project manifest schema version");
    }
    if manifest.project.name.trim().is_empty()
        || manifest.project.name.len() > 128
        || manifest.project.name.chars().any(char::is_control)
        || manifest.project.version.trim().is_empty()
        || manifest.project.version.len() > 64
        || manifest.project.version.chars().any(char::is_control)
    {
        bail!("Project name or version is invalid");
    }
    if manifest.source.format != "vpxtool" {
        bail!("Unsupported project source format");
    }
    if manifest.toolchain.vpxtool.trim().is_empty()
        || manifest.toolchain.vpxtool.len() > 64
        || manifest.toolchain.vpxtool.chars().any(char::is_control)
        || manifest.toolchain.vpx_target.trim().is_empty()
        || manifest.toolchain.vpx_target.len() > 32
        || manifest.toolchain.vpx_target.chars().any(char::is_control)
    {
        bail!("Project toolchain versions must not be empty");
    }
    if manifest.safety.allow_source_overwrite || !manifest.safety.require_backup {
        bail!("Project manifests cannot relax host write and backup policy");
    }

    let source = safe_relative_path(&manifest.source.directory, "source directory")?;
    let build = safe_relative_path(&manifest.build.directory, "build directory")?;
    if paths_overlap(&source, &build) {
        bail!("Project source and build directories must be separate");
    }
    let filename = safe_relative_path(&manifest.build.filename, "build filename")?;
    if filename.components().count() != 1
        || !filename
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("vpx"))
    {
        bail!("Build filename must be a single .vpx filename");
    }
    Ok(())
}

fn validate_declared_directories(project_path: &Path, manifest: &ProjectManifest) -> Result<()> {
    for directory in [&manifest.source.directory, &manifest.build.directory] {
        let mut current = project_path.to_path_buf();
        let relative = safe_relative_path(directory, "project directory")?;
        for component in relative.components() {
            let Component::Normal(component) = component else {
                bail!("Project directories must remain within the project root");
            };
            current.push(component);
            match fs::symlink_metadata(&current) {
                Ok(metadata) if is_reparse(&metadata) => {
                    bail!("Project directories through symlinks or reparse points are refused")
                }
                Ok(metadata) if !metadata.is_dir() => {
                    bail!("Project source and build paths must be directories")
                }
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
                Err(error) => return Err(error.into()),
            }
        }
    }
    let output = project_path
        .join(&manifest.build.directory)
        .join(&manifest.build.filename);
    match fs::symlink_metadata(output) {
        Ok(metadata) if is_reparse(&metadata) => {
            bail!("Project build output cannot be a symlink or reparse point")
        }
        Ok(metadata) if !metadata.file_type().is_file() => {
            bail!("Existing project build output must be a regular file")
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

fn safe_relative_path(input: &str, description: &str) -> Result<PathBuf> {
    let path = Path::new(input);
    if input.is_empty()
        || input.chars().any(char::is_control)
        || input.contains(['\\', ':', '*', '?', '[', ']'])
        || path.is_absolute()
        || path.components().any(|component| match component {
            Component::Normal(part) => part
                .to_str()
                .is_none_or(|part| is_unsafe_windows_component(part)),
            _ => true,
        })
    {
        bail!("{description} must be a safe relative path using forward slashes");
    }
    Ok(path.to_path_buf())
}

fn is_unsafe_windows_component(component: &str) -> bool {
    if component.ends_with([' ', '.']) {
        return true;
    }
    let stem = component
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || (stem.len() == 4
        && (stem.starts_with("COM") || stem.starts_with("LPT"))
        && matches!(stem.as_bytes()[3], b'1'..=b'9'))
}

fn paths_overlap(left: &Path, right: &Path) -> bool {
    let left = normalized_components(left);
    let right = normalized_components(right);
    left.starts_with(&right) || right.starts_with(&left)
}

fn normalized_components(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|component| match component {
            Component::Normal(part) => {
                #[cfg(windows)]
                {
                    Some(part.to_string_lossy().to_lowercase())
                }
                #[cfg(not(windows))]
                {
                    Some(part.to_string_lossy().into_owned())
                }
            }
            _ => None,
        })
        .collect()
}

fn relative_text(path: &Path) -> Result<String> {
    path.to_str()
        .map(|path| path.replace('\\', "/"))
        .context("Project path is not valid Unicode")
}

fn is_reparse(metadata: &fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const MANIFEST: &str = r#"
[project]
name = "Example Table"
version = "1.0.0"
schema_version = 1

[source]
directory = "src/table"
format = "vpxtool"

[build]
directory = "build"
filename = "Example Table.vpx"

[toolchain]
vpxtool = "0.40.6"
vpx_target = "10.9"

[validation]
verify_structure = true
audit_references = true
check_missing_assets = true
check_script_dependencies = true

[safety]
allow_source_overwrite = false
require_backup = true
"#;

    #[test]
    fn accepts_manifest_and_rejects_unsafe_layouts() -> Result<()> {
        let manifest: ProjectManifest = toml::from_str(MANIFEST)?;
        validate_manifest(&manifest)?;

        let traversal = MANIFEST.replace("src/table", "../outside");
        let manifest: ProjectManifest = toml::from_str(&traversal)?;
        assert!(validate_manifest(&manifest).is_err());

        let overlap = MANIFEST.replace("directory = \"build\"", "directory = \"src/table/build\"");
        let manifest: ProjectManifest = toml::from_str(&overlap)?;
        assert!(validate_manifest(&manifest).is_err());

        let unsupported = MANIFEST.replace("schema_version = 1", "schema_version = 2");
        let manifest: ProjectManifest = toml::from_str(&unsupported)?;
        assert!(validate_manifest(&manifest).is_err());

        let unsafe_policy = MANIFEST.replace(
            "allow_source_overwrite = false",
            "allow_source_overwrite = true",
        );
        let manifest: ProjectManifest = toml::from_str(&unsafe_policy)?;
        assert!(validate_manifest(&manifest).is_err());
        assert!(safe_relative_path("build/NUL.vpx", "path").is_err());
        assert!(safe_relative_path("build/output.", "path").is_err());
        Ok(())
    }

    #[test]
    fn discovers_valid_and_reports_invalid_projects() -> Result<()> {
        let root = tempfile::tempdir()?;
        let project = root.path().join("valid");
        fs::create_dir_all(&project)?;
        fs::write(project.join(MANIFEST_FILE), MANIFEST)?;
        let invalid = root.path().join("invalid");
        fs::create_dir_all(&invalid)?;
        fs::write(
            invalid.join(MANIFEST_FILE),
            MANIFEST.replace("src/table", "../outside"),
        )?;

        let workspace = ProjectWorkspace {
            root: dunce::canonicalize(root.path())?,
        };
        let list = workspace.discover(3, 10)?;
        assert_eq!(list.projects.len(), 1);
        assert_eq!(list.projects[0].path, "valid");
        assert_eq!(list.invalid_projects.len(), 1);
        assert_eq!(list.invalid_projects[0].code, "PROJECT_MANIFEST_INVALID");
        assert!(workspace.open("../outside").is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn rejects_project_directory_and_manifest_symlinks() -> Result<()> {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir()?;
        let outside = tempfile::tempdir()?;
        fs::write(outside.path().join(MANIFEST_FILE), MANIFEST)?;
        symlink(outside.path(), root.path().join("linked-project"))?;
        let project = root.path().join("linked-manifest");
        fs::create_dir(&project)?;
        symlink(
            outside.path().join(MANIFEST_FILE),
            project.join(MANIFEST_FILE),
        )?;
        let workspace = ProjectWorkspace {
            root: dunce::canonicalize(root.path())?,
        };
        assert!(workspace.open("linked-project").is_err());
        assert!(workspace.open("linked-manifest").is_err());
        assert!(workspace.discover(3, 10)?.projects.is_empty());

        let linked_source = root.path().join("linked-source");
        fs::create_dir_all(&linked_source)?;
        fs::write(linked_source.join(MANIFEST_FILE), MANIFEST)?;
        let external_source = outside.path().join("source");
        fs::create_dir(&external_source)?;
        symlink(&external_source, linked_source.join("src"))?;
        assert!(workspace.open("linked-source").is_err());
        Ok(())
    }
}
