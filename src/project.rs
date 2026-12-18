//! Project discovery, staged authoring helpers, and file/tree comparison.
//! Path validation does not defend against adversarial filesystem races.

use anyhow::{Context, Result, bail};
use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    cell::Cell,
    env, fs,
    io::{Read, Write},
    path::{Component, Path, PathBuf},
};
use tempfile::NamedTempFile;
use walkdir::WalkDir;

pub const MANIFEST_FILE: &str = "vpx-project.toml";
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
const MAX_ENTRIES: usize = 10_000;
const MAX_PROJECT_ENTRIES: usize = 100_000;

#[derive(Clone, Debug)]
pub struct ProjectWorkspace {
    root: PathBuf,
}

#[derive(Clone, Debug)]
pub struct ProjectLayout {
    pub relative_path: String,
    pub root: PathBuf,
    pub source_directory: PathBuf,
    pub build_output: PathBuf,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DirectorySummary {
    pub file_count: usize,
    pub total_bytes: u64,
    pub sha256: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DirectoryDifference {
    pub index: usize,
    pub path: String,
    pub change: String,
    pub before_is_directory: Option<bool>,
    pub before_bytes: Option<u64>,
    pub before_sha256: Option<String>,
    pub after_is_directory: Option<bool>,
    pub after_bytes: Option<u64>,
    pub after_sha256: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DirectoryComparison {
    pub exact_match: bool,
    pub before: DirectorySummary,
    pub after: DirectorySummary,
    pub total_differences: usize,
    pub differences: Vec<DirectoryDifference>,
    pub next_index: Option<usize>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ProjectArtifactReport {
    pub schema_version: u32,
    pub operation: String,
    pub project_path: String,
    pub input_path: String,
    pub output_path: String,
    pub vpxtool_version: String,
    pub file_count: usize,
    pub total_bytes: u64,
    pub sha256: String,
    pub verification: String,
}

#[derive(Clone, PartialEq, Eq)]
struct TreeEntry {
    is_directory: bool,
    bytes: u64,
    sha256: String,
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

    pub fn layout(&self, input: &str) -> Result<ProjectLayout> {
        let root = self.resolve(input)?;
        let manifest = read_manifest(&root)?;
        validate_declared_directories(&root, &manifest)?;
        Ok(ProjectLayout {
            relative_path: input.replace('\\', "/"),
            source_directory: root.join(&manifest.source.directory),
            build_output: root
                .join(&manifest.build.directory)
                .join(&manifest.build.filename),
            root,
        })
    }

    pub fn resolve_file(&self, input: &str) -> Result<PathBuf> {
        let relative = safe_relative_path(input, "project file path")?;
        let mut current = self.root.clone();
        for component in relative.components() {
            let Component::Normal(component) = component else {
                bail!("Project file path must remain within VPX_PROJECTS_ROOT");
            };
            current.push(component);
            let metadata = fs::symlink_metadata(&current).context("Project file not found")?;
            if is_reparse(&metadata) {
                bail!("Project file paths through symlinks or reparse points are refused");
            }
        }
        let path = dunce::canonicalize(&current).context("Project file not found")?;
        let metadata = fs::symlink_metadata(&path)?;
        if !path.starts_with(&self.root) || !metadata.is_file() || is_reparse(&metadata) {
            bail!("Expected a regular project file within VPX_PROJECTS_ROOT");
        }
        Ok(path)
    }

    pub fn relative_file_path(&self, path: &Path) -> Result<String> {
        let canonical = dunce::canonicalize(path)?;
        if !canonical.starts_with(&self.root) {
            bail!("Project file is outside VPX_PROJECTS_ROOT");
        }
        let relative = canonical.strip_prefix(&self.root)?;
        let text = relative_text(relative)?;
        safe_relative_path(&text, "project file path")?;
        Ok(text)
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

pub fn directory_summary(path: &Path) -> Result<DirectorySummary> {
    let entries = directory_inventory(path)?;
    let mut digest = Sha256::new();
    let mut total_bytes = 0u64;
    let mut file_count = 0;
    for (name, entry) in &entries {
        digest.update(name.as_bytes());
        digest.update([0]);
        digest.update([u8::from(entry.is_directory)]);
        digest.update(entry.bytes.to_le_bytes());
        digest.update(entry.sha256.as_bytes());
        if !entry.is_directory {
            file_count += 1;
            total_bytes = total_bytes.saturating_add(entry.bytes);
        }
    }
    Ok(DirectorySummary {
        file_count,
        total_bytes,
        sha256: format!("{:x}", digest.finalize()),
    })
}

pub fn compare_directories(
    before: &Path,
    after: &Path,
    start_index: usize,
    limit: usize,
) -> Result<DirectoryComparison> {
    if !(1..=100).contains(&limit) {
        bail!("limit must be 1–100");
    }
    let before_entries = directory_inventory(before)?;
    let after_entries = directory_inventory(after)?;
    let before_summary = directory_summary(before)?;
    let after_summary = directory_summary(after)?;
    let paths: std::collections::BTreeSet<_> = before_entries
        .keys()
        .chain(after_entries.keys())
        .collect();
    let mut total_differences = 0usize;
    let mut differences = Vec::new();
    let mut next_index = None;
    for path in paths {
        let left = before_entries.get(path);
        let right = after_entries.get(path);
        if left == right {
            continue;
        }
        let index = total_differences;
        total_differences += 1;
        if index < start_index {
            continue;
        }
        if differences.len() >= limit {
            next_index.get_or_insert(index);
            continue;
        }
        let change = match (left, right) {
            (None, Some(_)) => "added",
            (Some(_), None) => "removed",
            _ => "modified",
        };
        differences.push(DirectoryDifference {
            index,
            path: path.clone(),
            change: change.into(),
            before_is_directory: left.map(|entry| entry.is_directory),
            before_bytes: left.map(|entry| entry.bytes),
            before_sha256: left.map(|entry| entry.sha256.clone()),
            after_is_directory: right.map(|entry| entry.is_directory),
            after_bytes: right.map(|entry| entry.bytes),
            after_sha256: right.map(|entry| entry.sha256.clone()),
        });
    }
    Ok(DirectoryComparison {
        exact_match: before_entries == after_entries,
        before: before_summary,
        after: after_summary,
        total_differences,
        differences,
        next_index,
    })
}

pub fn publish_extracted_directory(
    project_root: &Path,
    staged_directory: &Path,
    destination: &Path,
) -> Result<DirectorySummary> {
    let summary = directory_summary(staged_directory)?;
    ensure_project_parent(project_root, destination.parent().context("Missing project output parent")?)?;
    match fs::symlink_metadata(destination) {
        Ok(_) => bail!("Project extraction destination already exists"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    fs::create_dir(destination).context("Cannot reserve project extraction destination without overwrite")?;
    let result = copy_directory_contents(staged_directory, destination);
    if let Err(error) = result {
        return match fs::remove_dir_all(destination) {
            Ok(()) => Err(error.context("Extraction publication failed; reserved destination was removed")),
            Err(cleanup) => Err(error.context(format!(
                "Extraction publication failed and reserved destination cleanup failed: {cleanup}"
            ))),
        };
    }
    let published = match directory_summary(destination) {
        Ok(summary) => summary,
        Err(error) => {
            return match fs::remove_dir_all(destination) {
                Ok(()) => Err(error.context("Published extraction could not be verified; destination was removed")),
                Err(cleanup) => Err(error.context(format!(
                    "Published extraction could not be verified and cleanup failed: {cleanup}"
                ))),
            };
        }
    };
    if published.file_count != summary.file_count
        || published.total_bytes != summary.total_bytes
        || published.sha256 != summary.sha256
    {
        fs::remove_dir_all(destination)
            .context("Published extraction differs from staging and could not be cleaned up")?;
        bail!("Published extraction differs from its validated staging tree; destination was removed");
    }
    Ok(published)
}

pub fn publish_assembled_file(
    project_root: &Path,
    staged_file: &Path,
    destination: &Path,
) -> Result<(u64, String)> {
    ensure_project_parent(project_root, destination.parent().context("Missing project output parent")?)?;
    match fs::symlink_metadata(destination) {
        Ok(_) => bail!("Project build destination already exists"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let staged_metadata = fs::symlink_metadata(staged_file)
        .context("VPXTool assembly output is missing")?;
    if !staged_metadata.is_file() || is_reparse(&staged_metadata) {
        bail!("VPXTool assembly output must be a regular file");
    }
    let mut staged = fs::File::open(staged_file).context("VPXTool assembly output is missing")?;
    let mut temporary = NamedTempFile::new_in(destination.parent().context("Missing build directory")?)?;
    let mut digest = Sha256::new();
    let mut bytes = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let count = staged.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        temporary.write_all(&buffer[..count])?;
        digest.update(&buffer[..count]);
        bytes = bytes.saturating_add(count as u64);
    }
    temporary.as_file().sync_all()?;
    temporary
        .persist_noclobber(destination)
        .map_err(|error| error.error)
        .context("Cannot publish project build without overwrite")?;
    Ok((bytes, format!("{:x}", digest.finalize())))
}

fn ensure_project_parent(project_root: &Path, parent: &Path) -> Result<()> {
    let relative = parent
        .strip_prefix(project_root)
        .context("Project output parent escaped the project root")?;
    let relative_text = relative_text(relative)?;
    let safe = safe_relative_path(&relative_text, "project output directory")?;
    let mut current = project_root.to_path_buf();
    for component in safe.components() {
        let Component::Normal(component) = component else {
            bail!("Project output directory must remain within the project root");
        };
        current.push(component);
        match fs::symlink_metadata(&current) {
            Ok(metadata) if is_reparse(&metadata) || !metadata.is_dir() => {
                bail!("Project output path contains a link or non-directory")
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&current).context("Cannot create project output directory")?;
            }
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

fn copy_directory_contents(source: &Path, destination: &Path) -> Result<()> {
    let mut count = 0usize;
    for entry in WalkDir::new(source).follow_links(false).sort_by_file_name() {
        let entry = entry.context("Cannot inspect staged extraction tree")?;
        if entry.path() == source {
            continue;
        }
        count += 1;
        if count > MAX_PROJECT_ENTRIES {
            bail!("Staged extraction exceeds the project entry limit");
        }
        let metadata = fs::symlink_metadata(entry.path())?;
        if is_reparse(&metadata) {
            bail!("Staged extraction contains a link or reparse point");
        }
        let relative = entry.path().strip_prefix(source)?;
        let relative = relative_text(relative)?;
        let relative = safe_relative_path(&relative, "extracted path")?;
        let target = destination.join(relative);
        if entry.file_type().is_dir() {
            fs::create_dir_all(&target)?;
        } else if entry.file_type().is_file() {
            let parent = target.parent().context("Missing staged file parent")?;
            fs::create_dir_all(parent)?;
            fs::copy(entry.path(), target)?;
        } else {
            bail!("Staged extraction contains an unsupported filesystem entry");
        }
    }
    Ok(())
}

fn directory_inventory(path: &Path) -> Result<std::collections::BTreeMap<String, TreeEntry>> {
    let metadata = fs::symlink_metadata(path).context("Project source directory is missing")?;
    if !metadata.is_dir() || is_reparse(&metadata) {
        bail!("Expected a regular project directory without links");
    }
    let mut entries = std::collections::BTreeMap::new();
    for entry in WalkDir::new(path).follow_links(false).sort_by_file_name() {
        let entry = entry.context("Cannot inspect project directory")?;
        if entry.path() == path {
            continue;
        }
        if entries.len() >= MAX_PROJECT_ENTRIES {
            bail!("Project directory exceeds the file entry limit");
        }
        let metadata = fs::symlink_metadata(entry.path())?;
        if is_reparse(&metadata) {
            bail!("Project directory contains a link or unsupported filesystem entry");
        }
        let relative = entry.path().strip_prefix(path)?;
        let name = relative_text(relative)?;
        safe_relative_path(&name, "project file path")?;
        if entry.file_type().is_dir() {
            entries.insert(
                name,
                TreeEntry {
                    is_directory: true,
                    bytes: 0,
                    sha256: String::new(),
                },
            );
            continue;
        }
        if !metadata.is_file() {
            bail!("Project directory contains an unsupported filesystem entry");
        }
        let mut file = fs::File::open(entry.path())?;
        let mut digest = Sha256::new();
        let mut bytes = 0u64;
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let count = file.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            digest.update(&buffer[..count]);
            bytes = bytes.saturating_add(count as u64);
        }
        entries.insert(
            name,
            TreeEntry {
                is_directory: false,
                bytes,
                sha256: format!("{:x}", digest.finalize()),
            },
        );
    }
    if !entries.values().any(|entry| !entry.is_directory) {
        bail!("Project directory contains no files");
    }
    Ok(entries)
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

    #[test]
    fn publishes_extracted_tree_only_to_an_absent_destination() -> Result<()> {
        let project = tempfile::tempdir()?;
        let staged = tempfile::tempdir()?;
        fs::create_dir_all(staged.path().join("Images"))?;
        fs::write(staged.path().join("Images").join("playfield.png"), b"image")?;
        let destination = project.path().join("src").join("table");

        let summary =
            publish_extracted_directory(project.path(), staged.path(), &destination)?;
        assert_eq!(summary.file_count, 1);
        assert_eq!(summary.total_bytes, 5);
        assert_eq!(
            fs::read(destination.join("Images").join("playfield.png"))?,
            b"image"
        );

        fs::write(destination.join("keep.txt"), b"keep")?;
        assert!(publish_extracted_directory(project.path(), staged.path(), &destination).is_err());
        assert_eq!(fs::read(destination.join("keep.txt"))?, b"keep");
        Ok(())
    }

    #[test]
    fn publishes_assembled_file_without_overwrite() -> Result<()> {
        let project = tempfile::tempdir()?;
        let staging = tempfile::tempdir()?;
        let candidate = staging.path().join("candidate.vpx");
        fs::write(&candidate, b"verified VPX bytes")?;
        let destination = project.path().join("build").join("Example.vpx");

        let (bytes, hash) = publish_assembled_file(project.path(), &candidate, &destination)?;
        assert_eq!(bytes, 18);
        assert_eq!(hash, crate::change_plan::sha(b"verified VPX bytes"));
        assert_eq!(fs::read(&destination)?, b"verified VPX bytes");

        assert!(publish_assembled_file(project.path(), &candidate, &destination).is_err());
        assert_eq!(fs::read(destination)?, b"verified VPX bytes");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn refuses_links_in_staged_extraction_before_publication() -> Result<()> {
        use std::os::unix::fs::symlink;

        let project = tempfile::tempdir()?;
        let staged = tempfile::tempdir()?;
        let outside = tempfile::tempdir()?;
        fs::write(outside.path().join("outside.bin"), b"outside")?;
        symlink(outside.path().join("outside.bin"), staged.path().join("linked.bin"))?;
        let destination = project.path().join("src").join("table");

        assert!(publish_extracted_directory(project.path(), staged.path(), &destination).is_err());
        assert!(!destination.exists());
        Ok(())
    }

    #[test]
    fn directory_summary_is_deterministic_and_tracks_file_content() -> Result<()> {
        let left = tempfile::tempdir()?;
        let right = tempfile::tempdir()?;
        fs::create_dir(left.path().join("assets"))?;
        fs::create_dir(right.path().join("assets"))?;
        fs::write(left.path().join("assets").join("image.png"), b"before")?;
        fs::write(right.path().join("assets").join("image.png"), b"before")?;
        let left_summary = directory_summary(left.path())?;
        let right_summary = directory_summary(right.path())?;
        assert_eq!(left_summary.sha256, right_summary.sha256);
        fs::write(right.path().join("assets").join("image.png"), b"after")?;
        assert_ne!(left_summary.sha256, directory_summary(right.path())?.sha256);
        Ok(())
    }

    #[test]
    fn directory_comparison_retains_additions_removals_and_modifications() -> Result<()> {
        let before = tempfile::tempdir()?;
        let after = tempfile::tempdir()?;
        fs::write(before.path().join("same.bin"), b"before")?;
        fs::write(before.path().join("removed.bin"), b"gone")?;
        fs::write(after.path().join("same.bin"), b"after")?;
        fs::write(after.path().join("added.bin"), b"new")?;
        fs::create_dir(after.path().join("empty"))?;

        let comparison = compare_directories(before.path(), after.path(), 0, 100)?;
        assert!(!comparison.exact_match);
        assert_eq!(comparison.total_differences, 4);
        let empty = comparison
            .differences
            .iter()
            .find(|difference| difference.path == "empty")
            .unwrap();
        assert_eq!(empty.after_is_directory, Some(true));
        assert_eq!(
            comparison
                .differences
                .iter()
                .map(|difference| difference.change.as_str())
                .collect::<std::collections::BTreeSet<_>>(),
            ["added", "modified", "removed"].into_iter().collect()
        );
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
