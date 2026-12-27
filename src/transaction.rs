//! Persistent, local-only operator approvals. Not authentication, not MCP IPC.
//! Claim markers are intentionally never reused; interrupted work fails closed.
use crate::{
    apply_asset, apply_asset_create, apply_batch, apply_item, apply_plan, apply_property,
    apply_table, asset_create, asset_plan, batch_plan,
    change_plan::{self, Fingerprint, Plan},
    changeset, item_create, item_remove, material_create, modern_material, property_plan,
    reference_edit, table_plan, table_reference, typed_property,
    workspace::Workspace,
};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    env,
    ffi::{OsStr, OsString},
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const STATE_DIR: &str = ".vpx-mcp-transactions";
const MAX_JSON: u64 = 128 * 1024;
const MAX_TTL: u64 = 3600;

/// Preserve the original script manifest JSON shape for existing approvals.
/// Both variants deny unknown fields; a property preview cannot be treated as
/// a script plan, and the selected validator checks the operation discriminator.
#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(untagged)]
pub(crate) enum ReviewedPlan {
    Script(Plan),
    Property(property_plan::Plan),
    Asset(asset_plan::Plan),
    Table(table_plan::Plan),
    Batch(batch_plan::Plan),
    Sequence(crate::sequence_plan::Plan),
    ItemAppend(item_create::Plan),
    ItemRemove(item_remove::Plan),
    AssetAppend(asset_create::Plan),
    Reference(reference_edit::Plan),
    MaterialAppend(material_create::Plan),
    TypedProperty(typed_property::Plan),
    ModernMaterial(modern_material::Plan),
    TableReference(table_reference::Plan),
    Collection(crate::collection_edit::Plan),
    AssetRemove(crate::asset_remove::Plan),
    GeometryEdit(crate::geometry_edit::Plan),
    MeshEdit(crate::mesh_edit::Plan),
    CatalogRemove(crate::catalog_remove::Plan),
    ItemRename(crate::item_rename::Plan),
}

impl ReviewedPlan {
    pub(crate) fn id(&self) -> &str {
        match self {
            Self::Script(p) => &p.plan_id,
            Self::Property(p) => &p.plan_id,
            Self::Asset(p) => &p.plan_id,
            Self::Table(p) => &p.plan_id,
            Self::Batch(p) => &p.plan_id,
            Self::Sequence(p) => &p.plan_id,
            Self::ItemAppend(p) => &p.plan_id,
            Self::ItemRemove(p) => &p.plan_id,
            Self::AssetAppend(p) => &p.plan_id,
            Self::Reference(p) => &p.plan_id,
            Self::MaterialAppend(p) => &p.plan_id,
            Self::TypedProperty(p) => &p.plan_id,
            Self::ModernMaterial(p) => &p.plan_id,
            Self::TableReference(p) => &p.plan_id,
            Self::Collection(p) => &p.plan_id,
            Self::AssetRemove(p) => &p.plan_id,
            Self::GeometryEdit(p) => &p.plan_id,
            Self::MeshEdit(p) => &p.plan_id,
            Self::CatalogRemove(p) => &p.plan_id,
            Self::ItemRename(p) => &p.plan_id,
        }
    }
    pub(crate) fn path(&self) -> &str {
        match self {
            Self::Script(p) => &p.source_path,
            Self::Property(p) => &p.source_path,
            Self::Asset(p) => &p.source_path,
            Self::Table(p) => &p.source_path,
            Self::Batch(p) => &p.source_path,
            Self::Sequence(p) => &p.source_path,
            Self::ItemAppend(p) => &p.source_path,
            Self::ItemRemove(p) => &p.source_path,
            Self::AssetAppend(p) => &p.source_path,
            Self::Reference(p) => &p.source_path,
            Self::MaterialAppend(p) => &p.source_path,
            Self::TypedProperty(p) => &p.source_path,
            Self::ModernMaterial(p) => &p.source_path,
            Self::TableReference(p) => &p.source_path,
            Self::Collection(p) => &p.source_path,
            Self::AssetRemove(p) => &p.source_path,
            Self::GeometryEdit(p) => &p.source_path,
            Self::MeshEdit(p) => &p.source_path,
            Self::CatalogRemove(p) => &p.source_path,
            Self::ItemRename(p) => &p.source_path,
        }
    }
    pub(crate) fn source(&self) -> &Fingerprint {
        match self {
            Self::Script(p) => &p.source,
            Self::Property(p) => &p.source,
            Self::Asset(p) => &p.source,
            Self::Table(p) => &p.source,
            Self::Batch(p) => &p.source,
            Self::Sequence(p) => &p.source,
            Self::ItemAppend(p) => &p.source,
            Self::ItemRemove(p) => &p.source,
            Self::AssetAppend(p) => &p.source,
            Self::Reference(p) => &p.source,
            Self::MaterialAppend(p) => &p.source,
            Self::TypedProperty(p) => &p.source,
            Self::ModernMaterial(p) => &p.source,
            Self::TableReference(p) => &p.source,
            Self::Collection(p) => &p.source,
            Self::AssetRemove(p) => &p.source,
            Self::GeometryEdit(p) => &p.source,
            Self::MeshEdit(p) => &p.source,
            Self::CatalogRemove(p) => &p.source,
            Self::ItemRename(p) => &p.source,
        }
    }
    pub(crate) fn needs_assets(&self) -> bool {
        match self {
            Self::Asset(_) | Self::AssetAppend(_) | Self::MeshEdit(_) => true,
            // A file-based whole-script replacement reads the new script from
            // the assets root when it is applied or replayed.
            Self::Script(p) => p.script_file.is_some(),
            Self::Batch(p) => p.needs_assets(),
            Self::Sequence(p) => p.needs_assets(),
            _ => false,
        }
    }
    pub(crate) fn validate(&self, source: &Path, assets: Option<&Path>) -> Result<()> {
        match self {
            Self::Script(p) => {
                change_plan::validate_plan(source, self.path(), p)?;
            }
            Self::Property(p) => {
                property_plan::validate_plan(source, self.path(), p)?;
            }
            Self::Asset(p) => {
                asset_plan::validate_at(
                    source,
                    self.path(),
                    assets.context("Asset root required")?,
                    p,
                )?;
            }
            Self::Table(p) => {
                table_plan::validate_plan(source, self.path(), p)?;
            }
            Self::Batch(p) => {
                batch_plan::validate_at(source, self.path(), p, assets)?;
            }
            Self::Sequence(p) => {
                crate::sequence_plan::validate_at(source, self.path(), p, assets)?;
            }
            Self::ItemAppend(p) => {
                item_create::validate_plan(source, self.path(), p)?;
            }
            Self::ItemRemove(p) => {
                item_remove::validate_plan(source, self.path(), p)?;
            }
            Self::AssetAppend(p) => {
                asset_create::validate_at(
                    source,
                    self.path(),
                    assets.context("Asset root required")?,
                    p,
                )?;
            }
            Self::Reference(p) => {
                reference_edit::validate_plan(source, self.path(), p)?;
            }
            Self::MaterialAppend(p) => {
                material_create::validate_plan(source, self.path(), p)?;
            }
            Self::TypedProperty(p) => {
                typed_property::validate_plan(source, self.path(), p)?;
            }
            Self::ModernMaterial(p) => {
                modern_material::validate_plan(source, self.path(), p)?;
            }
            Self::TableReference(p) => {
                table_reference::validate_plan(source, self.path(), p)?;
            }
            Self::Collection(p) => {
                crate::collection_edit::validate_plan(source, self.path(), p)?;
            }
            Self::AssetRemove(p) => {
                crate::asset_remove::validate_plan(source, self.path(), p)?;
            }
            Self::GeometryEdit(p) => {
                crate::geometry_edit::validate_plan(source, self.path(), p)?;
            }
            Self::MeshEdit(p) => {
                crate::mesh_edit::validate_at(
                    source,
                    self.path(),
                    assets.context("Asset root required")?,
                    p,
                )?;
            }
            Self::CatalogRemove(p) => {
                crate::catalog_remove::validate_plan(source, self.path(), p)?;
            }
            Self::ItemRename(p) => {
                crate::item_rename::validate_plan(source, self.path(), p)?;
            }
        }
        Ok(())
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Approval {
    schema_version: u32,
    transaction_id: String,
    source_root: PathBuf,
    output_root: PathBuf,
    output_name: String,
    approved_at: u64,
    expires_at: u64,
    plan: ReviewedPlan,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    assets_root: Option<PathBuf>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Claim {
    action: String,
    claimed_at: u64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Outcome {
    status: String,
    finished_at: u64,
    // No raw script or parser diagnostics in persistent outcome.
    receipt: Option<serde_json::Value>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Candidate {
    schema_version: u32,
    transaction_id: String,
    plan_id: String,
    output: Fingerprint,
}

#[derive(Debug, Serialize)]
struct Inspection {
    schema_version: u32,
    transaction_id: String,
    recorded_status: String,
    source_matches_approved: Option<bool>,
    output_status: String,
    output: Option<Fingerprint>,
    matches_prepublication_candidate: Option<bool>,
    matches_recorded_receipt: Option<bool>,
    mac_verified: Option<bool>,
    script_matches_plan: Option<bool>,
    property_matches_plan: Option<bool>,
    asset_matches_plan: Option<bool>,
    table_property_matches_plan: Option<bool>,
    batch_matches_plan: Option<bool>,
    sequence_matches_plan: Option<bool>,
    item_append_matches_plan: Option<bool>,
    item_remove_matches_plan: Option<bool>,
    asset_append_matches_plan: Option<bool>,
    reference_matches_plan: Option<bool>,
    material_append_matches_plan: Option<bool>,
    typed_property_matches_plan: Option<bool>,
    modern_material_matches_plan: Option<bool>,
    table_reference_matches_plan: Option<bool>,
    collection_matches_plan: Option<bool>,
    asset_remove_matches_plan: Option<bool>,
    geometry_edit_matches_plan: Option<bool>,
    mesh_edit_matches_plan: Option<bool>,
    catalog_remove_matches_plan: Option<bool>,
    item_rename_matches_plan: Option<bool>,
    advisory: String,
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub(crate) struct Status {
    schema_version: u32,
    transaction_id: String,
    plan_id: String,
    output_name: String,
    approved_at: u64,
    expires_at: u64,
    status: String,
    receipt: Option<serde_json::Value>,
}

fn now() -> Result<u64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    // Reject links for state files; trusted private directory remains required.
    if !fs::symlink_metadata(path)?.file_type().is_file() {
        bail!("Expected regular JSON file");
    }
    let mut data = Vec::new();
    File::open(path)?
        .take(MAX_JSON + 1)
        .read_to_end(&mut data)?;
    if data.len() as u64 > MAX_JSON {
        bail!("JSON record exceeds limit");
    }
    Ok(serde_json::from_slice(&data)?)
}

fn optional_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(Some(read_json(path)?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn persist_json<T: Serialize>(dir: &Path, name: &str, value: &T) -> Result<()> {
    let data = serde_json::to_vec(value)?;
    if data.len() as u64 > MAX_JSON {
        bail!("JSON record exceeds limit");
    }
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    temp.write_all(&data)?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(dir.join(name))
        .map_err(|e| e.error)?;
    Ok(())
}

fn state_directory(root: &Path, create: bool) -> Result<PathBuf> {
    let dir = root.join(STATE_DIR);
    if create {
        match fs::create_dir(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }
    if !fs::symlink_metadata(&dir)?.file_type().is_dir() || dunce::canonicalize(&dir)? != dir {
        bail!("Transaction directory must be a real directory in output root");
    }
    Ok(dir)
}

fn valid_id(id: &str) -> bool {
    id.starts_with("txn-")
        && (10..=80).contains(&id.len())
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn check_time(a: &Approval, time: u64) -> Result<()> {
    if a.approved_at > time
        || time >= a.expires_at
        || a.expires_at
            .checked_sub(a.approved_at)
            .is_none_or(|ttl| ttl == 0 || ttl > MAX_TTL)
    {
        bail!("Approval expired or clock/approval timestamps invalid");
    }
    Ok(())
}

fn approve(
    source_root: &Path,
    output_root: &Path,
    name: &str,
    plan: ReviewedPlan,
    ttl: u64,
) -> Result<Status> {
    let configured = if plan.needs_assets() {
        Some(asset_plan::configured_root()?)
    } else {
        None
    };
    approve_with_assets(
        source_root,
        output_root,
        name,
        plan,
        ttl,
        configured.as_deref(),
    )
}

fn approve_with_assets(
    source_root: &Path,
    output_root: &Path,
    name: &str,
    plan: ReviewedPlan,
    ttl: u64,
    configured: Option<&Path>,
) -> Result<Status> {
    if !(1..=MAX_TTL).contains(&ttl) {
        bail!("Approval lifetime must be 1–3600 seconds");
    }
    let source_root = dunce::canonicalize(source_root)?;
    let output_root = apply_plan::output_directory(&source_root, output_root)?;
    apply_plan::output_path(&output_root, name)?;
    let source = Workspace::new(&source_root)?.resolve(plan.path())?;
    let assets_root = if plan.needs_assets() {
        Some(apply_asset::asset_root(
            &source_root,
            &output_root,
            configured.context("Asset root required")?,
        )?)
    } else {
        None
    };
    plan.validate(&source, assets_root.as_deref())?;
    let state = state_directory(&output_root, true)?;
    let temp = tempfile::Builder::new()
        .prefix("txn-")
        .rand_bytes(16)
        .tempdir_in(&state)?;
    let id = temp
        .path()
        .file_name()
        .and_then(OsStr::to_str)
        .context("Invalid transaction ID")?
        .to_owned();
    let approved_at = now()?;
    let approval = Approval {
        schema_version: 1,
        transaction_id: id,
        source_root,
        output_root,
        output_name: name.into(),
        approved_at,
        expires_at: approved_at + ttl,
        plan,
        assets_root,
    };
    persist_json(temp.path(), "approval.json", &approval)?;
    let _ = temp.keep();
    Ok(status_value(&approval, "approved", None))
}

pub(crate) fn apply_changeset(
    source_root: &Path,
    output_root: &Path,
    relative: &str,
    name: &str,
    changeset: &changeset::ChangeSet,
    expected_id: &str,
    confirm_apply: bool,
    ttl: u64,
) -> Result<Status> {
    if !confirm_apply {
        bail!("Change-set application requires confirm_apply=true");
    }
    if expected_id != changeset.changeset_id {
        bail!("Expected change-set ID does not match the supplied envelope");
    }
    changeset::inspect(changeset)?;
    if changeset.plan.source_path != relative {
        bail!("Change set targets a different table path");
    }

    let source_root = dunce::canonicalize(source_root)?;
    let source = Workspace::new(&source_root)?.resolve(relative)?;
    changeset::validate(&source, relative, changeset)?;
    let configured = batch_plan::configured_assets(&changeset.plan.operations)?;
    let approved = approve_with_assets(
        &source_root,
        output_root,
        name,
        ReviewedPlan::Batch(changeset.plan.clone()),
        ttl,
        configured.as_deref(),
    )?;
    let (directory, approval) = load(&source_root, output_root, &approved.transaction_id)?;
    apply_with_assets(&directory, &approval, configured.as_deref())
}

fn load(source_root: &Path, output_root: &Path, id: &str) -> Result<(PathBuf, Approval)> {
    if !valid_id(id) {
        bail!("Invalid transaction ID");
    }
    let source_root = dunce::canonicalize(source_root)?;
    let output_root = apply_plan::output_directory(&source_root, output_root)?;
    let dir = state_directory(&output_root, false)?.join(id);
    if !fs::symlink_metadata(&dir)?.file_type().is_dir() || dunce::canonicalize(&dir)? != dir {
        bail!("Invalid transaction directory");
    }
    let a: Approval = read_json(&dir.join("approval.json"))?;
    if a.schema_version != 1
        || a.transaction_id != id
        || a.source_root != source_root
        || a.output_root != output_root
    {
        bail!("Transaction does not match configured roots or schema");
    }
    if a.plan.needs_assets() != a.assets_root.is_some() {
        bail!("Approval asset root does not match plan kind");
    }
    Ok((dir, a))
}

fn status_value(a: &Approval, status: &str, receipt: Option<serde_json::Value>) -> Status {
    Status {
        schema_version: 1,
        transaction_id: a.transaction_id.clone(),
        plan_id: a.plan.id().to_owned(),
        output_name: a.output_name.clone(),
        approved_at: a.approved_at,
        expires_at: a.expires_at,
        status: status.into(),
        receipt,
    }
}

fn status(dir: &Path, a: &Approval) -> Result<Status> {
    let claim: Option<Claim> = optional_json(&dir.join("claim.json"))?;
    let outcome: Option<Outcome> = optional_json(&dir.join("outcome.json"))?;
    if let Some(o) = outcome {
        if claim.is_none() {
            bail!("Outcome without claim");
        }
        return Ok(status_value(a, &o.status, o.receipt));
    }
    if let Some(c) = claim {
        return Ok(status_value(
            a,
            if c.action == "discard" {
                "discarded"
            } else {
                "claimed_outcome_unknown"
            },
            None,
        ));
    }
    Ok(status_value(
        a,
        if check_time(a, now()?).is_ok() {
            "approved"
        } else {
            "expired"
        },
        None,
    ))
}

fn claim(dir: &Path, action: &str) -> Result<()> {
    // create_new is the concurrency gate across processes. A partial claim is
    // also consumed, never auto-retried. A separate approval is required.
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dir.join("claim.json"))
        .context("Transaction already consumed or cannot claim")?;
    serde_json::to_writer(
        &mut file,
        &Claim {
            action: action.into(),
            claimed_at: now()?,
        },
    )?;
    file.sync_all()?;
    Ok(())
}

fn apply_transaction(dir: &Path, a: &Approval) -> Result<Status> {
    let configured = if a.plan.needs_assets() {
        Some(asset_plan::configured_root()?)
    } else {
        None
    };
    apply_with_assets(dir, a, configured.as_deref())
}

fn apply_with_assets(dir: &Path, a: &Approval, configured: Option<&Path>) -> Result<Status> {
    if let Some(approved) = &a.assets_root {
        let actual = apply_asset::asset_root(
            &a.source_root,
            &a.output_root,
            configured.context("Asset root required")?,
        )?;
        if &actual != approved {
            bail!("Configured asset root differs from approval");
        }
    }
    check_time(a, now()?)?;
    claim(dir, "apply")?;
    let before_publish = |output: &Fingerprint| {
        check_time(a, now()?)?;
        persist_json(
            dir,
            "candidate.json",
            &Candidate {
                schema_version: 1,
                transaction_id: a.transaction_id.clone(),
                plan_id: a.plan.id().to_owned(),
                output: output.clone(),
            },
        )?;
        check_time(a, now()?)
    };
    let result = apply_reviewed(
        &a.plan,
        &a.source_root,
        &a.output_root,
        a.assets_root.as_deref(),
        &a.output_name,
        before_publish,
    );
    match result {
        Ok(receipt) => {
            persist_json(dir, "outcome.json", &Outcome { status: "published".into(),
                finished_at: now()?, receipt: Some(receipt.clone()) })
                .context("Output published but transaction receipt could not be persisted; inspect destination, do not retry")?;
            Ok(status_value(a, "published", Some(receipt)))
        }
        Err(error) => {
            persist_json(
                dir,
                "outcome.json",
                &Outcome {
                    status: "failed".into(),
                    finished_at: now()?,
                    receipt: None,
                },
            )
            .context("Apply failed and outcome could not be persisted; inspect transaction")?;
            Err(error)
        }
    }
}

/// Shared copy-only publication engine. Source overwrite, if explicitly enabled,
/// is a separate final publication operation and never performed here.
pub(crate) fn apply_reviewed(
    plan: &ReviewedPlan,
    source_root: &Path,
    output_root: &Path,
    assets: Option<&Path>,
    name: &str,
    before_publish: impl FnOnce(&Fingerprint) -> Result<()>,
) -> Result<serde_json::Value> {
    match plan {
        ReviewedPlan::Script(p) => {
            apply_plan::apply(source_root, output_root, name, p, before_publish)
                .and_then(|r| Ok(serde_json::to_value(r)?))
        }
        ReviewedPlan::Property(p) => {
            apply_property::apply(source_root, output_root, name, p, before_publish)
                .and_then(|r| Ok(serde_json::to_value(r)?))
        }
        ReviewedPlan::Asset(p) => apply_asset::apply(
            source_root,
            output_root,
            assets.context("Approved asset root missing")?,
            name,
            p,
            before_publish,
        )
        .and_then(|r| Ok(serde_json::to_value(r)?)),
        ReviewedPlan::Table(p) => {
            apply_table::apply(source_root, output_root, name, p, before_publish)
                .and_then(|r| Ok(serde_json::to_value(r)?))
        }
        ReviewedPlan::Batch(p) => {
            apply_batch::apply(source_root, output_root, assets, name, p, before_publish)
                .and_then(|r| Ok(serde_json::to_value(r)?))
        }
        ReviewedPlan::Sequence(p) => {
            crate::sequence_plan::apply(source_root, output_root, assets, name, p, before_publish)
        }
        ReviewedPlan::ItemAppend(p) => {
            apply_item::apply(source_root, output_root, name, p, before_publish)
                .and_then(|r| Ok(serde_json::to_value(r)?))
        }
        ReviewedPlan::ItemRemove(p) => {
            item_remove::apply(source_root, output_root, name, p, before_publish)
        }
        ReviewedPlan::AssetAppend(p) => apply_asset_create::apply(
            source_root,
            output_root,
            assets.context("Approved asset root missing")?,
            name,
            p,
            before_publish,
        ),
        ReviewedPlan::Reference(p) => {
            reference_edit::apply(source_root, output_root, name, p, before_publish)
        }
        ReviewedPlan::MaterialAppend(p) => {
            material_create::apply(source_root, output_root, name, p, before_publish)
        }
        ReviewedPlan::TypedProperty(p) => {
            typed_property::apply(source_root, output_root, name, p, before_publish)
        }
        ReviewedPlan::ModernMaterial(p) => {
            modern_material::apply(source_root, output_root, name, p, before_publish)
        }
        ReviewedPlan::TableReference(p) => {
            table_reference::apply(source_root, output_root, name, p, before_publish)
        }
        ReviewedPlan::Collection(p) => {
            crate::collection_edit::apply(source_root, output_root, name, p, before_publish)
        }
        ReviewedPlan::AssetRemove(p) => {
            crate::asset_remove::apply(source_root, output_root, name, p, before_publish)
        }
        ReviewedPlan::GeometryEdit(p) => {
            crate::geometry_edit::apply(source_root, output_root, name, p, before_publish)
        }
        ReviewedPlan::MeshEdit(p) => crate::mesh_edit::apply(
            source_root,
            output_root,
            assets.context("Asset root required")?,
            name,
            p,
            before_publish,
        ),
        ReviewedPlan::CatalogRemove(p) => {
            crate::catalog_remove::apply(source_root, output_root, name, p, before_publish)
        }
        ReviewedPlan::ItemRename(p) => {
            crate::item_rename::apply(source_root, output_root, name, p, before_publish)
        }
    }
}

fn discard(dir: &Path, a: &Approval) -> Result<Status> {
    claim(dir, "discard")?;
    persist_json(
        dir,
        "outcome.json",
        &Outcome {
            status: "discarded".into(),
            finished_at: now()?,
            receipt: None,
        },
    )?;
    Ok(status_value(a, "discarded", None))
}

/// Read-only evidence for interrupted or completed transactions. Never resumes,
/// publishes, repairs, removes, or marks a transaction as successful.
fn inspect(dir: &Path, a: &Approval) -> Result<Inspection> {
    let recorded = status(dir, a)?;
    apply_plan::validate_output_name(&a.output_name)?;
    let candidate: Option<Candidate> = optional_json(&dir.join("candidate.json"))?;
    if candidate.as_ref().is_some_and(|c| {
        c.schema_version != 1 || c.transaction_id != a.transaction_id || c.plan_id != a.plan.id()
    }) {
        bail!("Candidate record does not match approval");
    }
    let receipt_fp: Option<Fingerprint> = recorded
        .receipt
        .as_ref()
        .and_then(|r| r.get("output"))
        .map(|v| serde_json::from_value(v.clone()))
        .transpose()?;
    let source_matches = Workspace::new(&a.source_root)
        .and_then(|w| w.resolve(a.plan.path()))
        .and_then(|p| change_plan::fingerprint(&p))
        .ok()
        .map(|f| &f == a.plan.source());
    let target = a.output_root.join(&a.output_name);
    let mut report = Inspection {
        schema_version: 1,
        transaction_id: a.transaction_id.clone(),
        recorded_status: recorded.status,
        source_matches_approved: source_matches,
        output_status: "missing".into(),
        output: None,
        matches_prepublication_candidate: None,
        matches_recorded_receipt: None,
        mac_verified: None,
        script_matches_plan: None,
        property_matches_plan: None,
        asset_matches_plan: None,
        table_property_matches_plan: None,
        batch_matches_plan: None,
        sequence_matches_plan: None,
        item_append_matches_plan: None,
        item_remove_matches_plan: None,
        asset_append_matches_plan: None,
        reference_matches_plan: None,
        material_append_matches_plan: None,
        typed_property_matches_plan: None,
        modern_material_matches_plan: None,
        table_reference_matches_plan: None,
        collection_matches_plan: None,
        asset_remove_matches_plan: None,
        geometry_edit_matches_plan: None,
        mesh_edit_matches_plan: None,
        catalog_remove_matches_plan: None,
        item_rename_matches_plan: None,
        advisory: "Inspection only; never replay a consumed transaction. Retain state records."
            .into(),
    };
    match fs::symlink_metadata(&target) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(report),
        Err(_) => {
            report.output_status = "unreadable".into();
            return Ok(report);
        }
        Ok(m) if !m.file_type().is_file() => {
            report.output_status = "not_regular_file".into();
            return Ok(report);
        }
        Ok(_) => {}
    }
    let Ok(resolved) = dunce::canonicalize(&target) else {
        report.output_status = "unreadable".into();
        return Ok(report);
    };
    if resolved != target {
        report.output_status = "unexpected_resolved_path".into();
        return Ok(report);
    }
    let Ok(fp) = change_plan::fingerprint(&resolved) else {
        report.output_status = "unreadable".into();
        return Ok(report);
    };
    report.matches_prepublication_candidate = candidate.as_ref().map(|c| c.output == fp);
    report.matches_recorded_receipt = receipt_fp.as_ref().map(|r| *r == fp);
    report.mac_verified = Some(matches!(
        vpin::vpx::verify(&resolved),
        vpin::vpx::VerifyResult::Ok(_)
    ));
    match &a.plan {
        ReviewedPlan::Script(p) => {
            report.script_matches_plan = vpin::vpx::open(&resolved)
                .and_then(|mut f| f.read_gamedata())
                .ok()
                .map(|d| {
                    change_plan::sha(d.code.string.as_bytes()) == p.proposed_script_sha256
                        && d.code.string.len() == p.proposed_script_bytes
                });
        }
        ReviewedPlan::Property(p) => {
            report.property_matches_plan = apply_property::matches_plan(&resolved, p).ok();
        }
        ReviewedPlan::Asset(p) => {
            report.asset_matches_plan = apply_asset::matches_plan(&resolved, p).ok();
        }
        ReviewedPlan::Table(p) => {
            report.table_property_matches_plan = apply_table::matches_plan(&resolved, p).ok();
        }
        ReviewedPlan::Batch(p) => {
            report.batch_matches_plan = apply_batch::matches_plan(&resolved, p).ok();
        }
        ReviewedPlan::Sequence(p) => {
            report.sequence_matches_plan = crate::sequence_plan::matches_plan(&resolved, p).ok();
        }
        ReviewedPlan::ItemAppend(p) => {
            report.item_append_matches_plan = apply_item::matches_plan(&resolved, p).ok();
        }
        ReviewedPlan::ItemRemove(p) => {
            report.item_remove_matches_plan = item_remove::matches_plan(&resolved, p).ok();
        }
        ReviewedPlan::AssetAppend(p) => {
            report.asset_append_matches_plan = apply_asset_create::matches_plan(&resolved, p).ok();
        }
        ReviewedPlan::Reference(p) => {
            report.reference_matches_plan = reference_edit::matches_plan(&resolved, p).ok();
        }
        ReviewedPlan::MaterialAppend(p) => {
            report.material_append_matches_plan = material_create::matches_plan(&resolved, p).ok();
        }
        ReviewedPlan::TypedProperty(p) => {
            report.typed_property_matches_plan = typed_property::matches_plan(&resolved, p).ok();
        }
        ReviewedPlan::ModernMaterial(p) => {
            report.modern_material_matches_plan = modern_material::matches_plan(&resolved, p).ok();
        }
        ReviewedPlan::TableReference(p) => {
            report.table_reference_matches_plan = table_reference::matches_plan(&resolved, p).ok();
        }
        ReviewedPlan::Collection(p) => {
            report.collection_matches_plan =
                crate::collection_edit::matches_plan(&resolved, p).ok();
        }
        ReviewedPlan::AssetRemove(p) => {
            report.asset_remove_matches_plan = crate::asset_remove::matches_plan(&resolved, p).ok();
        }
        ReviewedPlan::GeometryEdit(p) => {
            report.geometry_edit_matches_plan =
                crate::geometry_edit::matches_plan(&resolved, p).ok();
        }
        ReviewedPlan::MeshEdit(p) => {
            report.mesh_edit_matches_plan = crate::mesh_edit::matches_plan(&resolved, p).ok();
        }
        ReviewedPlan::CatalogRemove(p) => {
            report.catalog_remove_matches_plan =
                crate::catalog_remove::matches_plan(&resolved, p).ok();
        }
        ReviewedPlan::ItemRename(p) => {
            report.item_rename_matches_plan = crate::item_rename::matches_plan(&resolved, p).ok();
        }
    }
    if change_plan::fingerprint(&resolved).ok().as_ref() != Some(&fp) {
        report.output_status = "changed_during_inspection".into();
        report.matches_prepublication_candidate = None;
        report.matches_recorded_receipt = None;
        report.mac_verified = None;
        report.script_matches_plan = None;
        report.property_matches_plan = None;
        report.asset_matches_plan = None;
        report.table_property_matches_plan = None;
        report.batch_matches_plan = None;
        report.sequence_matches_plan = None;
        report.item_append_matches_plan = None;
        report.item_remove_matches_plan = None;
        report.asset_append_matches_plan = None;
        report.reference_matches_plan = None;
        report.material_append_matches_plan = None;
        report.typed_property_matches_plan = None;
        report.modern_material_matches_plan = None;
        report.table_reference_matches_plan = None;
        report.collection_matches_plan = None;
        report.asset_remove_matches_plan = None;
        report.geometry_edit_matches_plan = None;
        report.mesh_edit_matches_plan = None;
        report.catalog_remove_matches_plan = None;
        report.item_rename_matches_plan = None;
        return Ok(report);
    }
    report.output_status = "present".into();
    report.output = Some(fp);
    if report.matches_prepublication_candidate == Some(true)
        && report.mac_verified == Some(true)
        && (report.script_matches_plan == Some(true)
            || report.property_matches_plan == Some(true)
            || report.asset_matches_plan == Some(true)
            || report.table_property_matches_plan == Some(true)
            || report.batch_matches_plan == Some(true)
            || report.sequence_matches_plan == Some(true)
            || report.item_append_matches_plan == Some(true)
            || report.item_remove_matches_plan == Some(true)
            || report.asset_append_matches_plan == Some(true)
            || report.reference_matches_plan == Some(true)
            || report.material_append_matches_plan == Some(true)
            || report.typed_property_matches_plan == Some(true)
            || report.modern_material_matches_plan == Some(true)
            || report.table_reference_matches_plan == Some(true)
            || report.collection_matches_plan == Some(true)
            || report.asset_remove_matches_plan == Some(true)
            || report.geometry_edit_matches_plan == Some(true)
            || report.mesh_edit_matches_plan == Some(true)
            || report.catalog_remove_matches_plan == Some(true)
            || report.item_rename_matches_plan == Some(true))
    {
        report.advisory = "Destination matches prepublication candidate; this is evidence, not a recovered receipt or proof of publication by this transaction.".into();
    }
    Ok(report)
}

fn arg(args: &mut impl Iterator<Item = OsString>, label: &str) -> Result<String> {
    args.next()
        .with_context(|| format!("Expected {label}"))?
        .into_string()
        .map_err(|_| anyhow::anyhow!("{label} must be Unicode"))
}

pub fn cli(command: &OsStr, mut args: impl Iterator<Item = OsString>) -> Result<()> {
    if command != "--transaction-status"
        && command != "--inspect-transaction"
        && env::var("VPX_ENABLE_WRITES").ok().as_deref() != Some("1")
    {
        bail!("Local transaction changes require explicit VPX_ENABLE_WRITES=1");
    }
    let source = PathBuf::from(env::var_os("VPX_TABLES_ROOT").context("Set VPX_TABLES_ROOT")?);
    let output = PathBuf::from(env::var_os("VPX_OUTPUT_ROOT").context("Set VPX_OUTPUT_ROOT")?);
    let result = if command == "--approve-reviewed-plan" {
        let manifest = PathBuf::from(args.next().context("Expected manifest JSON file")?);
        let name = arg(&mut args, "output filename")?;
        let id = arg(&mut args, "reviewed plan ID")?;
        let ttl: u64 = arg(&mut args, "lifetime seconds")?.parse()?;
        if args.next().is_some() {
            bail!("Unexpected argument");
        }
        let plan: ReviewedPlan = read_json(&manifest)?;
        if plan.id() != id {
            bail!("Reviewed plan ID does not match manifest");
        }
        approve(&source, &output, &name, plan, ttl)?
    } else {
        let id = arg(&mut args, "transaction ID")?;
        if args.next().is_some() {
            bail!("Unexpected argument");
        }
        let (dir, a) = load(&source, &output, &id)?;
        if command == "--inspect-transaction" {
            println!("{}", serde_json::to_string_pretty(&inspect(&dir, &a)?)?);
            return Ok(());
        }
        if command == "--transaction-status" {
            status(&dir, &a)?
        } else if command == "--apply-transaction" {
            apply_transaction(&dir, &a)?
        } else if command == "--discard-transaction" {
            discard(&dir, &a)?
        } else {
            bail!("Unknown transaction command");
        }
    };
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::change_plan::Edit;
    use vpin::vpx;

    fn fixture(root: &Path) -> Result<Plan> {
        let path = root.join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        table.set_script("Option Explicit\r\nConst Value = 1\r\n".into());
        vpx::write(&path, &table)?;
        change_plan::plan(
            &path,
            "source.vpx",
            &Edit {
                expected_source_sha256: change_plan::fingerprint(&path)?.sha256,
                old_text: "Value = 1".into(),
                new_text: "Value = 2".into(),
            },
        )
    }

    #[test]
    fn approval_bound_to_destination_single_use_and_discard() -> Result<()> {
        let source = tempfile::tempdir()?;
        let output = tempfile::tempdir()?;
        let other = tempfile::tempdir()?;
        let plan = fixture(source.path())?;
        let approved = approve(
            source.path(),
            output.path(),
            "copy.vpx",
            ReviewedPlan::Script(plan.clone()),
            60,
        )?;
        let (dir, a) = load(source.path(), output.path(), &approved.transaction_id)?;
        assert_eq!(status(&dir, &a)?.status, "approved");
        assert!(load(source.path(), other.path(), &approved.transaction_id).is_err());
        let published = apply_transaction(&dir, &a)?;
        assert_eq!(published.status, "published");
        assert_eq!(status(&dir, &a)?.status, "published");
        let evidence = inspect(&dir, &a)?;
        assert_eq!(evidence.matches_prepublication_candidate, Some(true));
        assert_eq!(evidence.matches_recorded_receipt, Some(true));
        assert_eq!(evidence.script_matches_plan, Some(true));
        assert_eq!(evidence.source_matches_approved, Some(true));
        assert!(output.path().join("copy.vpx").is_file());
        assert!(apply_transaction(&dir, &a).is_err());
        assert!(discard(&dir, &a).is_err());
        let second = approve(
            source.path(),
            output.path(),
            "discard.vpx",
            ReviewedPlan::Script(plan),
            60,
        )?;
        let (dir, a) = load(source.path(), output.path(), &second.transaction_id)?;
        assert_eq!(discard(&dir, &a)?.status, "discarded");
        assert!(apply_transaction(&dir, &a).is_err());
        assert!(!output.path().join("discard.vpx").exists());
        Ok(())
    }

    #[test]
    fn changeset_application_revalidates_publishes_once_and_preserves_source() -> Result<()> {
        let source = tempfile::tempdir()?;
        let output = tempfile::tempdir()?;
        let path = source.path().join("source.vpx");
        fixture(source.path())?;
        let mut table = vpx::read(&path)?;
        table.gamedata.friction = 0.3;
        vpx::write(&path, &table)?;
        let before = change_plan::fingerprint(&path)?;
        let script = change_plan::plan(
            &path,
            "source.vpx",
            &Edit {
                expected_source_sha256: before.sha256.clone(),
                old_text: "Value = 1".into(),
                new_text: "Value = 2".into(),
            },
        )?;
        let table_property = table_plan::plan(
            &path,
            "source.vpx",
            &table_plan::Edit {
                expected_source_sha256: before.sha256.clone(),
                property: table_plan::Property::Friction,
                expected_value: 0.3,
                new_value: 0.4,
            },
        )?;
        let plan = batch_plan::plan(
            &path,
            "source.vpx",
            &[
                batch_plan::Operation::Script(script),
                batch_plan::Operation::TableProperty(table_property),
            ],
        )?;
        let changeset = changeset::create(&path, "source.vpx", "Reviewed update".into(), plan)?;

        assert!(
            apply_changeset(
                source.path(),
                output.path(),
                "source.vpx",
                "copy.vpx",
                &changeset,
                &changeset.changeset_id,
                false,
                60,
            )
            .is_err()
        );
        assert!(
            apply_changeset(
                source.path(),
                output.path(),
                "source.vpx",
                "copy.vpx",
                &changeset,
                "0".repeat(64).as_str(),
                true,
                60,
            )
            .is_err()
        );

        let published = apply_changeset(
            source.path(),
            output.path(),
            "source.vpx",
            "copy.vpx",
            &changeset,
            &changeset.changeset_id,
            true,
            60,
        )?;
        assert_eq!(published.status, "published");
        assert_eq!(change_plan::fingerprint(&path)?, before);
        assert!(output.path().join("copy.vpx").is_file());
        let (directory, approval) = load(source.path(), output.path(), &published.transaction_id)?;
        let evidence = inspect(&directory, &approval)?;
        assert_eq!(evidence.batch_matches_plan, Some(true));
        assert_eq!(evidence.matches_recorded_receipt, Some(true));
        assert!(
            apply_changeset(
                source.path(),
                output.path(),
                "source.vpx",
                "copy.vpx",
                &changeset,
                &changeset.changeset_id,
                true,
                60,
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn expiry_and_interrupted_claim_fail_closed() -> Result<()> {
        let source = tempfile::tempdir()?;
        let output = tempfile::tempdir()?;
        let plan = fixture(source.path())?;
        let approved = approve(
            source.path(),
            output.path(),
            "copy.vpx",
            ReviewedPlan::Script(plan),
            60,
        )?;
        let (dir, mut a) = load(source.path(), output.path(), &approved.transaction_id)?;
        a.expires_at = a.approved_at;
        assert!(apply_transaction(&dir, &a).is_err());
        assert_eq!(status(&dir, &a)?.status, "expired");
        a.expires_at = a.approved_at + 60;
        claim(&dir, "apply")?;
        assert_eq!(status(&dir, &a)?.status, "claimed_outcome_unknown");
        assert!(apply_transaction(&dir, &a).is_err());
        assert!(!output.path().join("copy.vpx").exists());
        Ok(())
    }

    #[test]
    fn inspection_detects_missing_and_replaced_outputs_without_changing_state() -> Result<()> {
        let source = tempfile::tempdir()?;
        let output = tempfile::tempdir()?;
        let plan = fixture(source.path())?;
        let approved = approve(
            source.path(),
            output.path(),
            "copy.vpx",
            ReviewedPlan::Script(plan),
            60,
        )?;
        let (dir, a) = load(source.path(), output.path(), &approved.transaction_id)?;
        claim(&dir, "apply")?;
        let evidence = inspect(&dir, &a)?;
        assert_eq!(evidence.recorded_status, "claimed_outcome_unknown");
        assert_eq!(evidence.output_status, "missing");
        let ReviewedPlan::Script(script) = &a.plan else {
            unreachable!()
        };
        let receipt = apply_plan::apply(
            &a.source_root,
            &a.output_root,
            &a.output_name,
            script,
            |fp| {
                persist_json(
                    &dir,
                    "candidate.json",
                    &Candidate {
                        schema_version: 1,
                        transaction_id: a.transaction_id.clone(),
                        plan_id: a.plan.id().to_owned(),
                        output: fp.clone(),
                    },
                )
            },
        )?;
        let evidence = inspect(&dir, &a)?;
        assert_eq!(evidence.matches_prepublication_candidate, Some(true));
        assert_eq!(evidence.matches_recorded_receipt, None);
        assert_eq!(evidence.output.as_ref(), Some(&receipt.output));
        assert_eq!(evidence.recorded_status, "claimed_outcome_unknown");
        assert!(!dir.join("outcome.json").exists());
        fs::copy(
            source.path().join("source.vpx"),
            output.path().join("copy.vpx"),
        )?;
        let evidence = inspect(&dir, &a)?;
        assert_eq!(evidence.matches_prepublication_candidate, Some(false));
        assert_eq!(evidence.script_matches_plan, Some(false));
        assert_eq!(status(&dir, &a)?.status, "claimed_outcome_unknown");
        assert!(apply_transaction(&dir, &a).is_err());
        Ok(())
    }

    #[test]
    fn property_manifest_roundtrips_and_uses_transaction_gate() -> Result<()> {
        use crate::property_plan::{Edit as PropertyEdit, Property};
        use vpin::vpx::gameitem::{GameItemEnum, flipper::Flipper};
        let source = tempfile::tempdir()?;
        let output = tempfile::tempdir()?;
        let path = source.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        let mut item = Flipper::default();
        item.name = "Left".into();
        item.strength = 2200.0;
        item.is_locked = false;
        table.add_game_item(GameItemEnum::Flipper(item));
        vpx::write(&path, &table)?;
        let fp = change_plan::fingerprint(&path)?;
        let plan = property_plan::plan(
            &path,
            "source.vpx",
            &PropertyEdit {
                expected_source_sha256: fp.sha256.clone(),
                index: 0,
                expected_name: "Left".into(),
                property: Property::FlipperStrength,
                expected_value: 2200.0,
                new_value: 2400.0,
            },
        )?;
        let decoded: ReviewedPlan = serde_json::from_slice(&serde_json::to_vec(&plan)?)?;
        assert!(matches!(&decoded, ReviewedPlan::Property(_)));
        let approved = approve(source.path(), output.path(), "copy.vpx", decoded, 60)?;
        let (dir, a) = load(source.path(), output.path(), &approved.transaction_id)?;
        assert_eq!(apply_transaction(&dir, &a)?.status, "published");
        let evidence = inspect(&dir, &a)?;
        assert_eq!(evidence.property_matches_plan, Some(true));
        assert_eq!(evidence.script_matches_plan, None);
        assert_eq!(evidence.matches_prepublication_candidate, Some(true));
        assert_eq!(evidence.matches_recorded_receipt, Some(true));
        assert!(apply_transaction(&dir, &a).is_err());
        assert_eq!(change_plan::fingerprint(&path)?, fp);
        Ok(())
    }

    fn asset_fixture(source: &Path, assets: &Path) -> Result<(asset_plan::Plan, asset_plan::Plan)> {
        use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
        use std::io::Cursor;
        use vpin::vpx::{
            image::ImageData,
            pinbinary::PinBinary,
            sound::{OutputTarget, SoundData, WaveForm},
        };
        fn png(v: u8) -> Result<Vec<u8>> {
            let mut out = Cursor::new(Vec::new());
            DynamicImage::ImageRgb8(RgbImage::from_pixel(2, 2, Rgb([v, 0, 0])))
                .write_to(&mut out, ImageFormat::Png)?;
            Ok(out.into_inner())
        }
        let path = source.join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        table.add_or_replace_image(ImageData {
            name: "Texture".into(),
            path: "texture.png".into(),
            width: 2,
            height: 2,
            jpeg: Some(PinBinary {
                name: "Texture".into(),
                internal_name: None,
                path: "texture.png".into(),
                data: png(1)?,
            }),
            ..Default::default()
        });
        table.sounds.push(SoundData {
            name: "Bell".into(),
            path: "bell.wav".into(),
            wave_form: WaveForm::default(),
            data: vec![0, 0, 1, 0],
            internal_name: String::new(),
            fade: -10,
            volume: 20,
            balance: 5,
            output_target: OutputTarget::Backglass,
        });
        table.gamedata.sounds_size = 1;
        vpx::write(&path, &table)?;
        fs::write(assets.join("new.png"), png(200)?)?;
        let mut wav = b"RIFF".to_vec();
        wav.extend(42u32.to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(44100u32.to_le_bytes());
        wav.extend(88200u32.to_le_bytes());
        wav.extend(2u16.to_le_bytes());
        wav.extend(16u16.to_le_bytes());
        wav.extend(b"data");
        wav.extend(6u32.to_le_bytes());
        wav.extend([2, 0, 3, 0, 4, 0]);
        fs::write(assets.join("new.wav"), wav)?;
        let source = change_plan::fingerprint(&path)?;
        let plan = |name: &str, replacement: &str, kind| -> Result<asset_plan::Plan> {
            asset_plan::plan_at(
                &path,
                "source.vpx",
                assets,
                kind,
                &asset_plan::Edit {
                    expected_source_sha256: source.sha256.clone(),
                    index: 0,
                    expected_name: name.into(),
                    replacement_path: replacement.into(),
                    expected_replacement_sha256: change_plan::fingerprint(
                        &assets.join(replacement),
                    )?
                    .sha256,
                },
            )
        };
        Ok((
            plan("Texture", "new.png", asset_plan::Kind::Image)?,
            plan("Bell", "new.wav", asset_plan::Kind::Sound)?,
        ))
    }

    #[test]
    fn asset_append_approval_binds_root_and_recovers_exact_payload() -> Result<()> {
        let source = tempfile::tempdir()?;
        let output = tempfile::tempdir()?;
        let assets = tempfile::tempdir()?;
        let other = tempfile::tempdir()?;
        let (image, _) = asset_fixture(source.path(), assets.path())?;
        let path = source.path().join("source.vpx");
        let before = change_plan::fingerprint(&path)?;
        let p = asset_create::plan_at(
            &path,
            "source.vpx",
            assets.path(),
            &asset_create::Edit {
                expected_source_sha256: before.sha256.clone(),
                asset_name: "AdditionalTexture".into(),
                asset_path: image.replacement.path.clone(),
                expected_asset_sha256: image.replacement.fingerprint.sha256.clone(),
            },
        )?;
        assert_eq!(p.new_index, 1);
        let decoded: ReviewedPlan = serde_json::from_slice(&serde_json::to_vec(&p)?)?;
        assert!(matches!(&decoded, ReviewedPlan::AssetAppend(_)));
        let approved = approve_with_assets(
            source.path(),
            output.path(),
            "append.vpx",
            decoded,
            60,
            Some(assets.path()),
        )?;
        let (dir, a) = load(source.path(), output.path(), &approved.transaction_id)?;
        assert!(apply_with_assets(&dir, &a, Some(other.path())).is_err());
        assert_eq!(status(&dir, &a)?.status, "approved");
        let applied = apply_with_assets(&dir, &a, Some(assets.path()))?;
        assert_eq!(applied.status, "published");
        let evidence = inspect(&dir, &a)?;
        assert_eq!(evidence.asset_append_matches_plan, Some(true));
        assert_eq!(evidence.matches_recorded_receipt, Some(true));
        assert!(apply_with_assets(&dir, &a, Some(assets.path())).is_err());
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }

    #[test]
    fn asset_transactions_preserve_source_and_bind_replacement_and_root() -> Result<()> {
        let source = tempfile::tempdir()?;
        let output = tempfile::tempdir()?;
        let assets = tempfile::tempdir()?;
        let other = tempfile::tempdir()?;
        let (image, sound) = asset_fixture(source.path(), assets.path())?;
        let before = image.source.clone();
        for (p, name) in [(image, "image.vpx"), (sound.clone(), "sound.vpx")] {
            let decoded: ReviewedPlan = serde_json::from_slice(&serde_json::to_vec(&p)?)?;
            assert!(matches!(&decoded, ReviewedPlan::Asset(_)));
            let approval = approve_with_assets(
                source.path(),
                output.path(),
                name,
                decoded,
                60,
                Some(assets.path()),
            )?;
            let (dir, a) = load(source.path(), output.path(), &approval.transaction_id)?;
            assert!(apply_with_assets(&dir, &a, Some(other.path())).is_err());
            assert_eq!(status(&dir, &a)?.status, "approved");
            let result = apply_with_assets(&dir, &a, Some(assets.path()))?;
            assert_eq!(result.status, "published");
            let receipt = result.receipt.context("Missing asset receipt")?;
            assert_eq!(receipt["new_payload_sha256"], p.replacement.payload_sha256);
            assert_eq!(receipt["gamedata_unchanged"], true);
            let evidence = inspect(&dir, &a)?;
            assert_eq!(evidence.asset_matches_plan, Some(true));
            assert_eq!(evidence.matches_recorded_receipt, Some(true));
            assert_eq!(evidence.matches_prepublication_candidate, Some(true));
            assert!(apply_with_assets(&dir, &a, Some(assets.path())).is_err());
            assert_eq!(
                change_plan::fingerprint(&source.path().join("source.vpx"))?,
                before
            );
        }
        let approved = approve_with_assets(
            source.path(),
            output.path(),
            "stale.vpx",
            ReviewedPlan::Asset(sound),
            60,
            Some(assets.path()),
        )?;
        let (dir, a) = load(source.path(), output.path(), &approved.transaction_id)?;
        fs::write(assets.path().join("new.wav"), b"changed")?;
        assert!(apply_with_assets(&dir, &a, Some(assets.path())).is_err());
        assert_eq!(status(&dir, &a)?.status, "failed");
        assert!(!output.path().join("stale.vpx").exists());
        assert_eq!(
            change_plan::fingerprint(&source.path().join("source.vpx"))?,
            before
        );
        Ok(())
    }

    #[test]
    fn global_property_uses_single_use_approval_and_recovery() -> Result<()> {
        let source = tempfile::tempdir()?;
        let output = tempfile::tempdir()?;
        let script = fixture(source.path())?;
        let path = source.path().join("source.vpx");
        let old = vpx::open(&path)?.read_gamedata()?.friction;
        let new = if old == 0.25 { 0.5 } else { 0.25 };
        let p = table_plan::plan(
            &path,
            "source.vpx",
            &table_plan::Edit {
                expected_source_sha256: script.source.sha256.clone(),
                property: table_plan::Property::Friction,
                expected_value: old,
                new_value: new,
            },
        )?;
        let decoded: ReviewedPlan = serde_json::from_slice(&serde_json::to_vec(&p)?)?;
        assert!(matches!(&decoded, ReviewedPlan::Table(_)));
        let approved = approve(source.path(), output.path(), "global.vpx", decoded, 60)?;
        let (dir, a) = load(source.path(), output.path(), &approved.transaction_id)?;
        let published = apply_transaction(&dir, &a)?;
        assert_eq!(published.status, "published");
        let report = inspect(&dir, &a)?;
        assert_eq!(report.table_property_matches_plan, Some(true));
        assert_eq!(report.matches_prepublication_candidate, Some(true));
        assert_eq!(report.matches_recorded_receipt, Some(true));
        assert_eq!(report.script_matches_plan, None);
        assert!(apply_transaction(&dir, &a).is_err());
        assert_eq!(change_plan::fingerprint(&path)?, script.source);
        Ok(())
    }

    #[test]
    fn mixed_batch_with_assets_uses_bound_root_and_single_claim() -> Result<()> {
        let source = tempfile::tempdir()?;
        let output = tempfile::tempdir()?;
        let assets = tempfile::tempdir()?;
        let other = tempfile::tempdir()?;
        let (image, sound) = asset_fixture(source.path(), assets.path())?;
        let path = source.path().join("source.vpx");
        let before = change_plan::fingerprint(&path)?;
        let old = vpx::open(&path)?.read_gamedata()?.friction;
        let new = if old == 0.25 { 0.5 } else { 0.25 };
        let physics = table_plan::plan(
            &path,
            "source.vpx",
            &table_plan::Edit {
                expected_source_sha256: before.sha256.clone(),
                property: table_plan::Property::Friction,
                expected_value: old,
                new_value: new,
            },
        )?;
        let p = batch_plan::plan_at(
            &path,
            "source.vpx",
            &[
                batch_plan::Operation::Asset(image),
                batch_plan::Operation::TableProperty(physics),
                batch_plan::Operation::Asset(sound),
            ],
            Some(assets.path()),
        )?;
        let decoded: ReviewedPlan = serde_json::from_slice(&serde_json::to_vec(&p)?)?;
        assert!(matches!(&decoded, ReviewedPlan::Batch(_)));
        let approved = approve_with_assets(
            source.path(),
            output.path(),
            "batch.vpx",
            decoded,
            60,
            Some(assets.path()),
        )?;
        let (dir, a) = load(source.path(), output.path(), &approved.transaction_id)?;
        assert!(apply_with_assets(&dir, &a, Some(other.path())).is_err());
        assert_eq!(status(&dir, &a)?.status, "approved");
        let published = apply_with_assets(&dir, &a, Some(assets.path()))?;
        assert_eq!(published.status, "published");
        let receipt = published.receipt.context("Missing batch receipt")?;
        assert_eq!(
            receipt["steps"].as_array().context("Missing steps")?.len(),
            3
        );
        assert_eq!(receipt["all_operations_readback"], true);
        let report = inspect(&dir, &a)?;
        assert_eq!(report.batch_matches_plan, Some(true));
        assert_eq!(report.matches_recorded_receipt, Some(true));
        assert!(apply_with_assets(&dir, &a, Some(assets.path())).is_err());
        assert_eq!(change_plan::fingerprint(&path)?, before);
        assert_eq!(fs::read_dir(output.path())?.count(), 2);
        Ok(())
    }

    #[test]
    fn sequential_authoring_approval_replays_and_reports_recovery_evidence() -> Result<()> {
        use crate::sequence_plan::{self, Step};
        let source = tempfile::tempdir()?;
        let output = tempfile::tempdir()?;
        let path = source.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let before = change_plan::fingerprint(&path)?;
        let hash = before.sha256.clone();
        let p = sequence_plan::plan_at(
            &path,
            "source.vpx",
            &sequence_plan::Edit {
                expected_source_sha256: hash.clone(),
                steps: vec![
                    Step::ItemAppend(item_create::Edit {
                        expected_source_sha256: hash.clone(),
                        kind: item_create::Kind::Kicker,
                        name: "NewKicker".into(),
                        x: 100.0,
                        y: 200.0,
                    }),
                    Step::Collection(crate::collection_edit::Edit {
                        expected_source_sha256: hash.clone(),
                        expected_collection: None,
                        collection: crate::collection_edit::Spec {
                            name: "Switches".into(),
                            items: vec!["NewKicker".into()],
                            fire_events: false,
                            stop_single_events: false,
                            group_elements: false,
                        },
                    }),
                ],
            },
            None,
        )?;
        let decoded: ReviewedPlan = serde_json::from_slice(&serde_json::to_vec(&p)?)?;
        assert!(matches!(&decoded, ReviewedPlan::Sequence(_)));
        let approved = approve(source.path(), output.path(), "sequence.vpx", decoded, 60)?;
        let (dir, a) = load(source.path(), output.path(), &approved.transaction_id)?;
        assert_eq!(status(&dir, &a)?.status, "approved");
        assert!(!output.path().join("sequence.vpx").exists());
        let published = apply_transaction(&dir, &a)?;
        assert_eq!(published.status, "published");
        let receipt = published.receipt.context("Missing sequence receipt")?;
        assert_eq!(receipt["final_state_sha256"], p.final_state_sha256);
        assert_eq!(receipt["all_steps_verified"], true);
        let report = inspect(&dir, &a)?;
        assert_eq!(report.sequence_matches_plan, Some(true));
        assert_eq!(report.matches_recorded_receipt, Some(true));
        assert!(apply_transaction(&dir, &a).is_err());
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }

    #[test]
    fn append_item_uses_existing_transaction_engine() -> Result<()> {
        let source = tempfile::tempdir()?;
        let output = tempfile::tempdir()?;
        let path = source.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let before = change_plan::fingerprint(&path)?;
        let p = item_create::plan(
            &path,
            "source.vpx",
            &item_create::Edit {
                expected_source_sha256: before.sha256.clone(),
                kind: item_create::Kind::Kicker,
                name: "NewKicker".into(),
                x: 100.0,
                y: 200.0,
            },
        )?;
        let decoded: ReviewedPlan = serde_json::from_slice(&serde_json::to_vec(&p)?)?;
        assert!(matches!(&decoded, ReviewedPlan::ItemAppend(_)));
        let approved = approve(source.path(), output.path(), "append.vpx", decoded, 60)?;
        let (dir, a) = load(source.path(), output.path(), &approved.transaction_id)?;
        assert_eq!(apply_transaction(&dir, &a)?.status, "published");
        let evidence = inspect(&dir, &a)?;
        assert_eq!(evidence.item_append_matches_plan, Some(true));
        assert_eq!(evidence.matches_recorded_receipt, Some(true));
        assert!(apply_transaction(&dir, &a).is_err());
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }

    #[test]
    fn concurrent_claim_has_one_winner() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let winners = std::thread::scope(|s| {
            let a = s.spawn(|| claim(dir.path(), "apply").is_ok());
            let b = s.spawn(|| claim(dir.path(), "discard").is_ok());
            usize::from(a.join().unwrap()) + usize::from(b.join().unwrap())
        });
        assert_eq!(winners, 1);
        Ok(())
    }
}
