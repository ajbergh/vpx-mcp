//! Read and validate one immutable Studio input snapshot.
//!
//! Paths in the manifest are UTF-8, project-root-relative paths with `/`
//! separators. JSON inputs are digested from their parsed, compact JSON form
//! (object keys are ordered by serde_json's default map); assets are digested
//! byte-for-byte. The manifest is normalized by serializing its strict typed
//! form and contributes to the revision without becoming a proposal dependency.
//! No files are created.

use super::model::{Component, Snapshot, StudioManifest};
use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component as PathComponent, Path, PathBuf},
};

const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
const MAX_LAYOUT_BYTES: u64 = 256 * 1024;
const MAX_COMPONENT_BYTES: u64 = 1024 * 1024;
const MAX_ASSET_BYTES: u64 = 64 * 1024 * 1024;
const MAX_SCENARIO_BYTES: u64 = 4 * 1024 * 1024;
const MAX_INPUTS: usize = 10_000;
const MAX_TOTAL_INPUT_BYTES: u64 = 256 * 1024 * 1024;

/// Loads all inputs beneath `root`, checks their identities and returns their
/// canonical content digests. `manifest` is a project-root-relative JSON file.
pub(crate) fn load(root: &Path, manifest: &str) -> Result<Snapshot> {
    let root = std::path::absolute(root).context("cannot resolve Studio root")?;
    validate_root(&root)?;
    let manifest_rel = safe_path(manifest, "manifest path")?;
    let manifest_bytes = read_input(&root, &manifest_rel, MAX_MANIFEST_BYTES)?;
    let mut total_bytes = manifest_bytes.len() as u64;
    let manifest_value: StudioManifest = serde_json::from_slice(&manifest_bytes)
        .context("Studio manifest is not valid strict JSON")?;
    if manifest_value.schema_version != 1 {
        bail!(
            "unsupported Studio manifest schema_version {}",
            manifest_value.schema_version
        );
    }
    if manifest_value.components.len()
        + manifest_value.assets.len()
        + manifest_value.scenarios.len()
        > MAX_INPUTS
    {
        bail!("Studio manifest has too many inputs");
    }

    let mut ids = BTreeSet::new();
    let mut paths = Paths::default();
    reserve_path(&mut paths, &manifest_rel, "manifest")?;
    let layout_rel = safe_path(&manifest_value.layout, "layout path")?;
    reserve_path(&mut paths, &layout_rel, "layout")?;

    for (id, path) in &manifest_value.components {
        validate_id(id)?;
        reserve_id(&mut ids, id)?;
        let rel = safe_path(path, "component path")?;
        reserve_path(&mut paths, &rel, &format!("component:{id}"))?;
    }
    for (id, path) in &manifest_value.assets {
        validate_id(id)?;
        reserve_id(&mut ids, id)?;
        let rel = safe_path(path, "asset path")?;
        reserve_path(&mut paths, &rel, &format!("asset:{id}"))?;
    }
    for (id, path) in &manifest_value.scenarios {
        validate_id(id)?;
        reserve_id(&mut ids, id)?;
        let rel = safe_path(path, "scenario path")?;
        reserve_path(&mut paths, &rel, &format!("scenario:{id}"))?;
    }
    let run_root_rel = safe_path(&manifest_value.run_root, "run root")?;
    for (path, owner) in &paths.files {
        if overlaps(path, &path_key(&run_root_rel)) {
            bail!("run_root overlaps the {owner} input path");
        }
    }
    validate_optional_directory(&root, &run_root_rel, "run_root")?;

    let layout_bytes = read_input(&root, &layout_rel, MAX_LAYOUT_BYTES)?;
    account_bytes(&mut total_bytes, layout_bytes.len(), "layout")?;
    let layout: serde_json::Value =
        serde_json::from_slice(&layout_bytes).context("layout is not valid JSON")?;
    let machine =
        crate::design::parse(&layout_bytes).context("layout is not a valid machine document")?;
    let _ = machine;
    ensure_finite_json(&layout, "layout")?;

    let mut components = BTreeMap::new();
    let mut input_digests = BTreeMap::new();
    input_digests.insert("layout".to_owned(), digest_json(&layout)?);
    let mut owned_ids = BTreeSet::new();
    for (id, spec) in &manifest_value.components {
        let rel = safe_path(spec, "component path")?;
        let bytes = read_input(&root, &rel, MAX_COMPONENT_BYTES)?;
        account_bytes(&mut total_bytes, bytes.len(), &format!("component {id}"))?;
        let value: serde_json::Value = serde_json::from_slice(&bytes)
            .with_context(|| format!("component {id} is not valid JSON"))?;
        ensure_finite_json(&value, &format!("component {id}"))?;
        let component: Component = serde_json::from_slice(&bytes).with_context(|| {
            format!("component {id} does not match the strict component schema")
        })?;
        if component.schema_version != 1 {
            bail!(
                "unsupported component {id} schema_version {}",
                component.schema_version
            );
        }
        validate_component_refs(&component)?;
        let declared = component.owns.iter().cloned().collect::<BTreeSet<_>>();
        if declared.len() != component.owns.len() {
            bail!("component {id} declares duplicate owned IDs");
        }
        let mut device_ids = BTreeSet::new();
        let mut folded_device_ids = BTreeSet::new();
        for device in &component.devices {
            ensure_finite_f32_json(device, &format!("component {id} device"))?;
            let typed: crate::strip::Device = serde_json::from_value(device.clone())
                .with_context(|| format!("component {id} contains an invalid typed device"))?;
            validate_id(typed.id())?;
            if !folded_device_ids.insert(typed.id().to_lowercase()) {
                bail!("component {id} contains duplicate device IDs after case folding");
            }
            device_ids.insert(typed.id().to_owned());
        }
        if device_ids != declared {
            bail!("component {id} owns list must exactly match its typed device IDs");
        }
        for owned in &component.owns {
            if !owned_ids.insert(owned.to_lowercase()) {
                bail!("components claim overlapping owned ID {owned}");
            }
        }
        input_digests.insert(format!("component:{id}"), digest_json(&value)?);
        components.insert(id.clone(), component);
    }
    for (id, path) in &manifest_value.assets {
        let rel = safe_path(path, "asset path")?;
        let bytes = read_input(&root, &rel, MAX_ASSET_BYTES)?;
        account_bytes(&mut total_bytes, bytes.len(), &format!("asset {id}"))?;
        input_digests.insert(format!("asset:{id}"), digest(&bytes));
    }
    for (id, path) in &manifest_value.scenarios {
        let rel = safe_path(path, "scenario path")?;
        let bytes = read_input(&root, &rel, MAX_SCENARIO_BYTES)?;
        account_bytes(&mut total_bytes, bytes.len(), &format!("scenario {id}"))?;
        let value: serde_json::Value = serde_json::from_slice(&bytes)
            .with_context(|| format!("scenario {id} is not valid JSON"))?;
        ensure_finite_json(&value, &format!("scenario {id}"))?;
        input_digests.insert(format!("scenario:{id}"), digest_json(&value)?);
    }

    let revision = revision(&manifest_value, &input_digests)?;
    for (id, component) in &components {
        let mut reads = BTreeSet::new();
        for dependency in &component.reads {
            if !reads.insert(dependency) {
                bail!("component {id} repeats read dependency {dependency}");
            }
            if dependency == &format!("component:{id}") {
                bail!("component {id} cannot read its own digest");
            }
            if !input_digests.contains_key(dependency) {
                bail!("component {id} reads unknown input dependency {dependency}");
            }
        }
    }
    Ok(Snapshot {
        manifest: manifest_value,
        layout,
        components,
        input_digests,
        revision,
    })
}

fn validate_component_refs(component: &Component) -> Result<()> {
    for owned in &component.owns {
        validate_id(owned)?;
    }
    for dependency in &component.reads {
        if dependency.trim().is_empty() || dependency.chars().any(char::is_control) {
            bail!("component read dependencies must be non-empty keys");
        }
    }
    Ok(())
}

fn validate_root(root: &Path) -> Result<()> {
    if !root.is_absolute()
        || root
            .components()
            .any(|part| matches!(part, PathComponent::ParentDir))
    {
        bail!("Studio root must be an absolute normalized path");
    }
    for current in root
        .ancestors()
        .take_while(|path| !path.as_os_str().is_empty())
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        let metadata = fs::symlink_metadata(&current).with_context(|| {
            format!("cannot inspect Studio root ancestor {}", current.display())
        })?;
        if crate::project::is_reparse(&metadata) {
            bail!("Studio root contains a linked or reparse ancestor");
        }
        if !metadata.is_dir() {
            bail!("Studio root ancestor is not a directory");
        }
    }
    Ok(())
}

fn account_bytes(total: &mut u64, bytes: usize, label: &str) -> Result<()> {
    *total = total
        .checked_add(bytes as u64)
        .context("Studio input byte count overflow")?;
    if *total > MAX_TOTAL_INPUT_BYTES {
        bail!("Studio inputs exceed the {MAX_TOTAL_INPUT_BYTES}-byte total limit at {label}");
    }
    Ok(())
}

fn safe_path(raw: &str, label: &str) -> Result<PathBuf> {
    crate::project::safe_relative_path(raw, label)
}

pub(crate) fn read_document(root: &Path, file: &str, limit: u64) -> Result<Vec<u8>> {
    let root = std::path::absolute(root)?;
    validate_root(&root)?;
    let relative = safe_path(file, "Studio document path")?;
    read_input(&root, &relative, limit)
}

pub(crate) fn resolve_file(root: &Path, file: &str) -> Result<PathBuf> {
    let root = std::path::absolute(root)?;
    validate_root(&root)?;
    let relative = safe_path(file, "Studio input path")?;
    input_path(&root, &relative)
}

fn input_path(root: &Path, rel: &Path) -> Result<PathBuf> {
    let mut current = root.to_path_buf();
    let parts = rel.components().collect::<Vec<_>>();
    for (index, part) in parts.iter().enumerate() {
        current.push(part.as_os_str());
        let metadata = fs::symlink_metadata(&current)
            .with_context(|| format!("cannot inspect Studio input {}", rel.display()))?;
        if crate::project::is_reparse(&metadata) {
            bail!(
                "Studio input {} contains a linked or reparse entry",
                rel.display()
            );
        }
        if index + 1 < parts.len() && !metadata.is_dir() {
            bail!(
                "Studio input parent {} is not a directory",
                current.display()
            );
        }
        if index + 1 == parts.len() && !metadata.is_file() {
            bail!("Studio input {} must be a regular file", rel.display());
        }
    }
    Ok(current)
}

fn read_input(root: &Path, rel: &Path, limit: u64) -> Result<Vec<u8>> {
    let path = input_path(root, rel)?;
    let bytes = crate::project::read_regular(&path, limit)
        .with_context(|| format!("cannot read bounded Studio input {}", rel.display()))?;
    if crate::project::read_regular(&path, limit)? != bytes {
        bail!(
            "Studio input {} changed while it was being snapshotted",
            rel.display()
        );
    }
    Ok(bytes)
}

fn validate_optional_directory(root: &Path, rel: &Path, label: &str) -> Result<()> {
    let mut current = root.to_path_buf();
    for part in rel.components() {
        current.push(part.as_os_str());
        let metadata = match fs::symlink_metadata(&current) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error).with_context(|| format!("cannot inspect {label}")),
        };
        if crate::project::is_reparse(&metadata) || !metadata.is_dir() {
            bail!("{label} must be a directory without linked or reparse entries");
        }
    }
    Ok(())
}

fn validate_id(id: &str) -> Result<()> {
    if id.is_empty()
        || id.len() > 64
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        bail!("Studio IDs must use 1 to 64 ASCII letters, digits, dots, hyphens or underscores");
    }
    Ok(())
}

fn reserve_id(ids: &mut BTreeSet<String>, id: &str) -> Result<()> {
    let folded = id.to_lowercase();
    if !ids.insert(folded) {
        bail!("Studio IDs collide after case folding: {id}");
    }
    Ok(())
}

#[derive(Default)]
struct Paths {
    files: BTreeMap<String, String>,
    directories: BTreeMap<String, String>,
}

fn reserve_path(paths: &mut Paths, rel: &Path, owner: &str) -> Result<()> {
    let key = path_key(rel);
    if paths.files.contains_key(&key) || paths.directories.contains_key(&key) {
        bail!("Studio input path for {owner} collides after case folding");
    }
    for parent in rel
        .ancestors()
        .skip(1)
        .take_while(|path| !path.as_os_str().is_empty())
    {
        let folded = path_key(parent);
        let spelling = crate::project::relative_text(parent)?;
        if paths.files.contains_key(&folded) {
            bail!("Studio input path for {owner} overlaps an input file");
        }
        if paths
            .directories
            .get(&folded)
            .is_some_and(|existing| existing != &spelling)
        {
            bail!("Studio input directory for {owner} collides after case folding");
        }
        paths.directories.insert(folded, spelling);
    }
    paths.files.insert(key, owner.to_owned());
    Ok(())
}

fn path_key(path: &Path) -> String {
    path.components()
        .filter_map(|part| match part {
            PathComponent::Normal(value) => Some(value.to_string_lossy().to_lowercase()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn overlaps(left: &str, right: &str) -> bool {
    left == right
        || left
            .strip_prefix(right)
            .is_some_and(|rest| rest.starts_with('/'))
        || right
            .strip_prefix(left)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn ensure_finite_json(value: &serde_json::Value, where_: &str) -> Result<()> {
    match value {
        serde_json::Value::Number(number) if number.as_f64().is_some_and(|v| !v.is_finite()) => {
            bail!("{where_} contains a non-finite number")
        }
        serde_json::Value::Array(items) => {
            for item in items {
                ensure_finite_json(item, where_)?;
            }
        }
        serde_json::Value::Object(fields) => {
            for item in fields.values() {
                ensure_finite_json(item, where_)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn ensure_finite_f32_json(value: &serde_json::Value, where_: &str) -> Result<()> {
    match value {
        serde_json::Value::Number(number)
            if number
                .as_f64()
                .is_some_and(|value| !(value as f32).is_finite()) =>
        {
            bail!("{where_} contains a number outside the finite f32 range")
        }
        serde_json::Value::Array(items) => {
            for item in items {
                ensure_finite_f32_json(item, where_)?;
            }
        }
        serde_json::Value::Object(fields) => {
            for item in fields.values() {
                ensure_finite_f32_json(item, where_)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn digest_json(value: &serde_json::Value) -> Result<String> {
    Ok(digest(&serde_json::to_vec(value)?))
}

fn revision(manifest: &StudioManifest, digests: &BTreeMap<String, String>) -> Result<String> {
    let mut hasher = Sha256::new();
    hasher.update(serde_json::to_vec(manifest)?);
    hasher.update([0]);
    hasher.update(serde_json::to_vec(digests)?);
    Ok(format!("{:x}", hasher.finalize()))
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
