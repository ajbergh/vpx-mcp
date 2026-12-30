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

pub(crate) fn capabilities(root: &Path) -> Capabilities {
    let active = enabled() && output_root(root).is_ok();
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
        large_script_replacement: large_script_replacement(Some(root)),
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
