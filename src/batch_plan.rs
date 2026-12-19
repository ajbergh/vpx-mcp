//! Composition of individually reviewed previews against one immutable source.
//! No writes in the planning/validation path. Order is part of the manifest.
use crate::{
    asset_plan,
    change_plan::{self, Fingerprint, PlanValidation},
    property_plan, table_plan,
};
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, path::Path};
use vpin::vpx;

const MAX_OPERATIONS: usize = 8;
const MAX_MANIFEST: usize = 48 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(
    tag = "kind",
    content = "plan",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum Operation {
    Script(change_plan::Plan),
    ObjectProperty(property_plan::Plan),
    TableProperty(table_plan::Plan),
    Asset(asset_plan::Plan),
    AssetAppend(crate::asset_create::Plan),
    Collection(crate::collection_edit::Plan),
    MaterialAppend(crate::material_create::Plan),
    ModernMaterial(crate::modern_material::Plan),
    TableReference(crate::table_reference::Plan),
    AssetRemove(crate::asset_remove::Plan),
    TypedProperty(crate::typed_property::Plan),
    ObjectReference(crate::reference_edit::Plan),
    ControlPoints(crate::geometry_edit::Plan),
    ItemAppend(crate::item_create::Plan),
    ItemRemove(crate::item_remove::Plan),
}

impl Operation {
    pub(crate) fn id(&self) -> &str {
        match self {
            Self::Script(p) => &p.plan_id,
            Self::ObjectProperty(p) => &p.plan_id,
            Self::TableProperty(p) => &p.plan_id,
            Self::Asset(p) => &p.plan_id,
            Self::AssetAppend(p) => &p.plan_id,
            Self::Collection(p) => &p.plan_id,
            Self::MaterialAppend(p) => &p.plan_id,
            Self::ModernMaterial(p) => &p.plan_id,
            Self::TableReference(p) => &p.plan_id,
            Self::AssetRemove(p) => &p.plan_id,
            Self::TypedProperty(p) => &p.plan_id,
            Self::ObjectReference(p) => &p.plan_id,
            Self::ControlPoints(p) => &p.plan_id,
            Self::ItemAppend(p) => &p.plan_id,
            Self::ItemRemove(p) => &p.plan_id,
        }
    }
    fn path(&self) -> &str {
        match self {
            Self::Script(p) => &p.source_path,
            Self::ObjectProperty(p) => &p.source_path,
            Self::TableProperty(p) => &p.source_path,
            Self::Asset(p) => &p.source_path,
            Self::AssetAppend(p) => &p.source_path,
            Self::Collection(p) => &p.source_path,
            Self::MaterialAppend(p) => &p.source_path,
            Self::ModernMaterial(p) => &p.source_path,
            Self::TableReference(p) => &p.source_path,
            Self::AssetRemove(p) => &p.source_path,
            Self::TypedProperty(p) => &p.source_path,
            Self::ObjectReference(p) => &p.source_path,
            Self::ControlPoints(p) => &p.source_path,
            Self::ItemAppend(p) => &p.source_path,
            Self::ItemRemove(p) => &p.source_path,
        }
    }
    fn source(&self) -> &Fingerprint {
        match self {
            Self::Script(p) => &p.source,
            Self::ObjectProperty(p) => &p.source,
            Self::TableProperty(p) => &p.source,
            Self::Asset(p) => &p.source,
            Self::AssetAppend(p) => &p.source,
            Self::Collection(p) => &p.source,
            Self::MaterialAppend(p) => &p.source,
            Self::ModernMaterial(p) => &p.source,
            Self::TableReference(p) => &p.source,
            Self::AssetRemove(p) => &p.source,
            Self::TypedProperty(p) => &p.source,
            Self::ObjectReference(p) => &p.source,
            Self::ControlPoints(p) => &p.source,
            Self::ItemAppend(p) => &p.source,
            Self::ItemRemove(p) => &p.source,
        }
    }
    fn conflict_key(&self) -> String {
        match self {
            Self::Script(_) => "script".into(),
            Self::ObjectProperty(p) => format!("object:{}:{:?}", p.index, p.property),
            Self::TableProperty(p) => format!("table:{:?}", p.property),
            Self::Asset(p) => format!("asset:{:?}:{}", p.asset_kind, p.index),
            Self::AssetAppend(p) => format!(
                "asset_append:{:?}:{}",
                p.asset_kind,
                p.asset_name.to_ascii_lowercase()
            ),
            Self::TypedProperty(p) => format!("typed:{}:{:?}", p.index, p.field),
            Self::ObjectReference(p) => format!("reference:{}:{:?}", p.index, p.field),
            Self::ControlPoints(p) => format!("points:{}", p.index),
            Self::ItemAppend(p) => format!("item_append:{}", p.item_name.to_ascii_lowercase()),
            Self::ItemRemove(_) => "item_remove".into(),
            Self::Collection(_)
            | Self::MaterialAppend(_)
            | Self::ModernMaterial(_)
            | Self::TableReference(_)
            | Self::AssetRemove(_) => "gamedata_exclusive".into(),
        }
    }
    // New byte-hash-bound object operations require exclusive ownership of
    // their target stream. Legacy distinct numeric fields remain composable.
    fn object_slot(&self) -> Option<(usize, bool)> {
        match self {
            Self::ObjectProperty(p) => Some((p.index, false)),
            Self::TypedProperty(p) => Some((p.index, true)),
            Self::ObjectReference(p) => Some((p.index, true)),
            Self::ControlPoints(p) => Some((p.index, true)),
            Self::ItemRemove(p) => Some((p.index, true)),
            Self::ItemAppend(p) => p.duplicate_origin.as_ref().map(|o| (o.index, true)),
            _ => None,
        }
    }
    fn validate(&self, path: &Path, assets: Option<&Path>) -> Result<()> {
        match self {
            Self::Script(p) => {
                change_plan::validate_plan(path, self.path(), p)?;
            }
            Self::ObjectProperty(p) => {
                property_plan::validate_plan(path, self.path(), p)?;
            }
            Self::TableProperty(p) => {
                table_plan::validate_plan(path, self.path(), p)?;
            }
            Self::Asset(p) => {
                asset_plan::validate_at(
                    path,
                    self.path(),
                    assets.context("Asset root required")?,
                    p,
                )?;
            }
            Self::AssetAppend(p) => {
                crate::asset_create::validate_at(
                    path,
                    self.path(),
                    assets.context("Asset root required")?,
                    p,
                )?;
            }
            Self::Collection(p) => {
                crate::collection_edit::validate_plan(path, self.path(), p)?;
            }
            Self::MaterialAppend(p) => {
                crate::material_create::validate_plan(path, self.path(), p)?;
            }
            Self::ModernMaterial(p) => {
                crate::modern_material::validate_plan(path, self.path(), p)?;
            }
            Self::TableReference(p) => {
                crate::table_reference::validate_plan(path, self.path(), p)?;
            }
            Self::AssetRemove(p) => {
                crate::asset_remove::validate_plan(path, self.path(), p)?;
            }
            Self::TypedProperty(p) => {
                crate::typed_property::validate_plan(path, self.path(), p)?;
            }
            Self::ObjectReference(p) => {
                crate::reference_edit::validate_plan(path, self.path(), p)?;
            }
            Self::ControlPoints(p) => {
                crate::geometry_edit::validate_plan(path, self.path(), p)?;
            }
            Self::ItemAppend(p) => {
                crate::item_create::validate_plan(path, self.path(), p)?;
            }
            Self::ItemRemove(p) => {
                crate::item_remove::validate_plan(path, self.path(), p)?;
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub schema_version: u32,
    pub plan_id: String,
    pub operation: String,
    pub source_path: String,
    pub source: Fingerprint,
    pub operations: Vec<Operation>,
    pub apply_enabled: bool,
}

impl Plan {
    pub(crate) fn needs_assets(&self) -> bool {
        self.operations
            .iter()
            .any(|o| matches!(o, Operation::Asset(_) | Operation::AssetAppend(_)))
    }
}

pub(crate) fn configured_assets(operations: &[Operation]) -> Result<Option<std::path::PathBuf>> {
    if operations
        .iter()
        .any(|o| matches!(o, Operation::Asset(_) | Operation::AssetAppend(_)))
    {
        Ok(Some(asset_plan::configured_root()?))
    } else {
        Ok(None)
    }
}

pub(crate) fn plan_at(
    path: &Path,
    relative: &str,
    operations: &[Operation],
    assets: Option<&Path>,
) -> Result<Plan> {
    if !(2..=MAX_OPERATIONS).contains(&operations.len()) {
        bail!("Batch must contain 2–8 operations");
    }
    if serde_json::to_vec(operations)?.len() > MAX_MANIFEST {
        bail!("Batch exceeds 48 KiB manifest policy");
    }
    let source = change_plan::fingerprint(path)?;
    let mut keys = BTreeSet::new();
    let data = vpx::open(path)?.read_gamedata()?;
    let (mut min, mut max) = (data.angle_tilt_min, data.angle_tilt_max);
    let mut slope_edited = false;
    let mut slots = std::collections::BTreeMap::<usize, bool>::new();
    let append_count = operations
        .iter()
        .filter(|o| matches!(o, Operation::ItemAppend(_)))
        .count();
    let remove_count = operations
        .iter()
        .filter(|o| matches!(o, Operation::ItemRemove(_)))
        .count();
    let asset_appends = operations
        .iter()
        .filter(|o| matches!(o, Operation::AssetAppend(_)))
        .count();
    for (kind, count) in [
        (asset_plan::Kind::Image, data.images_size),
        (asset_plan::Kind::Sound, data.sounds_size),
    ] {
        let added = operations
            .iter()
            .filter(|o| matches!(o,Operation::AssetAppend(p) if p.asset_kind==kind))
            .count();
        if added > 0 && count as usize + added > 10000 {
            bail!("Combined asset count exceeds policy");
        }
    }
    let structural = append_count + remove_count + asset_appends;
    // These plans bind the entire original/proposed GameData stream. Until
    // we can prove cumulative record-level deltas, do not relax their hashes.
    let exclusive = operations
        .iter()
        .filter(|o| {
            matches!(
                o,
                Operation::Collection(_)
                    | Operation::MaterialAppend(_)
                    | Operation::ModernMaterial(_)
                    | Operation::TableReference(_)
                    | Operation::AssetRemove(_)
            )
        })
        .count();
    if exclusive > 1
        || (exclusive > 0
            && (structural > 0
                || operations
                    .iter()
                    .any(|o| matches!(o, Operation::Script(_) | Operation::TableProperty(_)))))
    {
        bail!("A full GameData hash-bound operation must be the sole GameData writer");
    }
    if operations
        .iter()
        .any(|o| matches!(o, Operation::AssetRemove(_)))
        && operations
            .iter()
            .any(|o| matches!(o, Operation::ObjectReference(_) | Operation::Asset(_)))
    {
        bail!("Asset removal cannot share a batch with reference assignment or asset replacement");
    }
    if remove_count > 1 || (remove_count > 0 && append_count > 0) {
        bail!("Tail removal cannot be combined with other item structural operations");
    }
    if append_count > 0 && data.gameitems_size as usize + append_count > 10000 {
        bail!("Combined item count exceeds policy");
    }
    if structural > 0 && operations.iter().any(|o| matches!(o, Operation::Script(_))) {
        bail!("Structural batches do not combine item or asset appends with script edits");
    }
    for o in operations {
        if let Some((index, exclusive)) = o.object_slot() {
            if let Some(previous) = slots.insert(index, exclusive) {
                if previous || exclusive {
                    bail!("Conflicting operations on an exclusive object stream");
                }
            }
        }
        if o.path() != relative || o.source() != &source {
            bail!("All operations must target the same exact source and path");
        }
        if !keys.insert(o.conflict_key()) {
            bail!("Conflicting duplicate operation target");
        }
        o.validate(path, assets)?;
        if let Operation::TableProperty(p) = o {
            match p.property {
                table_plan::Property::SlopeMinDeg => {
                    min = p.new_value;
                    slope_edited = true;
                }
                table_plan::Property::SlopeMaxDeg => {
                    max = p.new_value;
                    slope_edited = true;
                }
                _ => {}
            }
        }
    }
    if slope_edited && (!min.is_finite() || !max.is_finite() || min > max) {
        bail!("Combined table slope proposals conflict");
    }
    if change_plan::fingerprint(path)? != source {
        bail!("Source changed during planning");
    }
    let mut p = Plan {
        schema_version: 1,
        plan_id: String::new(),
        operation: "preview_batch_replace".into(),
        source_path: relative.into(),
        source,
        operations: operations.to_vec(),
        apply_enabled: false,
    };
    let mut bytes = b"vpx-mcp-batch-v1\0".to_vec();
    bytes.extend(serde_json::to_vec(&p)?);
    p.plan_id = change_plan::sha(&bytes);
    if serde_json::to_vec(&p)?.len() > MAX_MANIFEST {
        bail!("Batch exceeds 48 KiB manifest policy");
    }
    Ok(p)
}

pub fn plan(path: &Path, relative: &str, operations: &[Operation]) -> Result<Plan> {
    plan_at(
        path,
        relative,
        operations,
        configured_assets(operations)?.as_deref(),
    )
}

pub(crate) fn validate_at(
    path: &Path,
    relative: &str,
    p: &Plan,
    assets: Option<&Path>,
) -> Result<PlanValidation> {
    if p.schema_version != 1
        || p.operation != "preview_batch_replace"
        || p.source_path != relative
        || p.apply_enabled
    {
        bail!("Unsupported batch manifest");
    }
    let rebuilt = plan_at(path, relative, &p.operations, assets)?;
    if serde_json::to_vec(&rebuilt)? != serde_json::to_vec(p)? {
        bail!("Batch differs from recomputed preview");
    }
    Ok(PlanValidation {
        schema_version: 1,
        plan_id: rebuilt.plan_id,
        source: rebuilt.source,
        status: "matches_current_source_and_inputs_preview_only".into(),
        apply_enabled: false,
    })
}

pub fn validate_plan(path: &Path, relative: &str, p: &Plan) -> Result<PlanValidation> {
    validate_at(
        path,
        relative,
        p,
        configured_assets(&p.operations)?.as_deref(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn batch_rejects_duplicate_targets_and_tampering() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        table.gamedata.friction = 0.3;
        table.set_script("Option Explicit\r\nConst Value = 1\r\n".into());
        vpx::write(&path, &table)?;
        let source = change_plan::fingerprint(&path)?;
        let script = Operation::Script(change_plan::plan(
            &path,
            "source.vpx",
            &change_plan::Edit {
                expected_source_sha256: source.sha256.clone(),
                old_text: "Value = 1".into(),
                new_text: "Value = 2".into(),
            },
        )?);
        let physics = Operation::TableProperty(table_plan::plan(
            &path,
            "source.vpx",
            &table_plan::Edit {
                expected_source_sha256: source.sha256.clone(),
                property: table_plan::Property::Friction,
                expected_value: 0.3,
                new_value: 0.5,
            },
        )?);
        assert!(plan_at(&path, "source.vpx", &[script.clone(), script.clone()], None).is_err());
        let p = plan_at(&path, "source.vpx", &[script, physics], None)?;
        assert_eq!(
            validate_at(&path, "source.vpx", &p, None)?.plan_id,
            p.plan_id
        );
        let mut altered = p.clone();
        altered.operations.reverse();
        assert!(validate_at(&path, "source.vpx", &altered, None).is_err());
        assert_eq!(change_plan::fingerprint(&path)?, source);
        Ok(())
    }
}
