//! Conservative batch publication: private alternating intermediate copies
//! reuse the existing per-operation verification gates. Only final output is
//! published to the requested destination. No partial public outputs.
use crate::{
    apply_asset, apply_plan, apply_property, apply_table, asset_plan,
    batch_plan::{self, Operation, Plan},
    change_plan::{self, Fingerprint},
    property_plan, table_plan,
    workspace::Workspace,
};
use anyhow::{Context, Result, bail};
use serde::Serialize;
use serde_json::Value;
use std::{
    fs::{self, File},
    io::{self, Write},
    path::Path,
};
use vpin::vpx;

#[derive(Debug, Serialize)]
pub struct Step {
    pub reviewed_plan_id: String,
    pub operation: String,
    pub receipt: Value,
}

#[derive(Debug, Serialize)]
pub struct Receipt {
    pub schema_version: u32,
    pub operation: String,
    pub plan_id: String,
    pub output_name: String,
    pub source: Fingerprint,
    pub output: Fingerprint,
    pub steps: Vec<Step>,
    pub execution_strategy: String,
    pub all_operations_readback: bool,
    pub mac_verified: bool,
    pub source_unchanged: bool,
    pub runtime_tested: bool,
}

// Rebasing changes only source identity/path and the derived ID. Compare
// every other manifest field, not merely the intended new value.
fn semantic(value: &impl Serialize) -> Result<Value> {
    let mut v = serde_json::to_value(value)?;
    let object = v.as_object_mut().context("Expected plan object")?;
    for k in ["source", "source_path", "plan_id"] {
        object.remove(k);
    }
    Ok(v)
}
fn equal_intent(original: &impl Serialize, rebased: &impl Serialize) -> Result<()> {
    if semantic(original)? != semantic(rebased)? {
        bail!("Operation meaning changed after an earlier edit");
    }
    Ok(())
}

fn asset_kind_slot(kind: asset_plan::Kind) -> usize {
    match kind {
        asset_plan::Kind::Image => 0,
        asset_plan::Kind::Sound => 1,
    }
}
pub(crate) fn matches_plan(path: &Path, p: &Plan) -> Result<bool> {
    let append_count = p
        .operations
        .iter()
        .filter(|o| matches!(o, Operation::ItemAppend(_)))
        .count();
    let mut append_offset = 0usize;
    let mut asset_offsets = [0usize; 2];
    for o in &p.operations {
        let matches = match o {
            Operation::Script(s) => {
                let data = vpx::open(path)?.read_gamedata()?;
                change_plan::sha(data.code.string.as_bytes()) == s.proposed_script_sha256
                    && data.code.string.len() == s.proposed_script_bytes
            }
            Operation::ObjectProperty(s) => apply_property::matches_plan(path, s)?,
            Operation::TableProperty(s) => apply_table::matches_plan(path, s)?,
            Operation::Asset(s) => apply_asset::matches_plan(path, s)?,
            Operation::AssetAppend(s) => {
                let k = asset_kind_slot(s.asset_kind);
                let index = s
                    .new_index
                    .checked_add(asset_offsets[k])
                    .context("Asset index overflow")?;
                asset_offsets[k] += 1;
                let added = p
                    .operations
                    .iter()
                    .filter(|o| matches!(o,Operation::AssetAppend(a) if a.asset_kind==s.asset_kind))
                    .count();
                let count = s
                    .original_asset_count
                    .checked_add(u32::try_from(added)?)
                    .context("Asset count overflow")?;
                crate::apply_asset_create::matches_at(path, s, index, count)?
            }
            Operation::TypedProperty(s) => crate::typed_property::matches_plan(path, s)?,
            Operation::ObjectReference(s) => crate::reference_edit::matches_plan(path, s)?,
            Operation::ControlPoints(s) => crate::geometry_edit::matches_plan(path, s)?,
            Operation::ItemAppend(s) => {
                let index = s
                    .new_index
                    .checked_add(append_offset)
                    .context("Append index overflow")?;
                append_offset += 1;
                let count = s
                    .original_item_count
                    .checked_add(u32::try_from(append_count)?)
                    .context("Append count overflow")?;
                crate::apply_item::matches_at(path, s, index, count)?
            }
            Operation::ItemRemove(s) => crate::item_remove::matches_plan(path, s)?,
            Operation::Collection(s) => crate::collection_edit::matches_plan(path, s)?,
            Operation::MaterialAppend(s) => crate::material_create::matches_plan(path, s)?,
            Operation::ModernMaterial(s) => crate::modern_material::matches_plan(path, s)?,
            Operation::TableReference(s) => crate::table_reference::matches_plan(path, s)?,
            Operation::AssetRemove(s) => crate::asset_remove::matches_plan(path, s)?,
        };
        if !matches {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Fast path for independent reviewed numeric edits and append-only structure.
/// The original-source plans have already passed conflict checks. Generate
/// new streams against that original revision, not a partially mutated file.
fn apply_single_copy(
    source: &Path,
    root: &Path,
    target: &Path,
    name: &str,
    p: &Plan,
    assets: Option<&Path>,
    before_publish: impl FnOnce(&Fingerprint) -> Result<()>,
) -> Result<Receipt> {
    use crate::structured_audit::{self, AuditQuery, ScriptParseStatus};
    use std::collections::BTreeMap;
    let mut stage = tempfile::Builder::new()
        .prefix(".vpx-mcp-stage-")
        .suffix(".vpx")
        .tempfile_in(root)?;
    {
        let mut input = File::open(source)?;
        io::copy(&mut input, stage.as_file_mut())?;
        stage.as_file_mut().flush()?;
    }
    if change_plan::fingerprint(stage.path())? != p.source {
        bail!("Single-copy staging source mismatch");
    }
    let (original_data, mut expected_streams) = apply_plan::snapshot(stage.path())?;
    let mut expected_data = original_data.clone();
    let mut changed_items = BTreeMap::<usize, Vec<u8>>::new();
    let mut new_streams = BTreeMap::<std::path::PathBuf, Vec<u8>>::new();
    let mut item_offset = 0u32;
    let mut asset_offsets = [0u32; 2];
    let original_script = vpx::open(stage.path())?.read_gamedata()?.code.string;
    let mut steps = Vec::new();
    for op in &p.operations {
        let (kind, receipt) = match op {
            Operation::ObjectProperty(s) => {
                let raw = match changed_items.remove(&s.index) {
                    Some(raw) => raw,
                    None => {
                        let raw = apply_property::read_item_at(stage.path(), s.index)?;
                        let slot = crate::item_create::item_path(s.index);
                        if expected_streams.get(&slot)
                            != Some(&(raw.len() as u64, change_plan::sha(&raw)))
                        {
                            bail!("Original numeric object snapshot mismatch");
                        }
                        raw
                    }
                };
                let patched = apply_property::patched(&raw, s)?;
                if patched.len() != raw.len() {
                    bail!("Numeric patch changed stream size");
                }
                let slot = crate::item_create::item_path(s.index);
                expected_streams.insert(slot, (patched.len() as u64, change_plan::sha(&patched)));
                changed_items.insert(s.index, patched);
                (
                    "object_property",
                    serde_json::json!({"schema_version":1,"operation":"object_property_replace",
                    "plan_id":s.plan_id,"index":s.index,"item_name":s.item_name,"property":s.property,
                    "old_value":s.old_value,"new_value":s.new_value,"staged_only":true,"runtime_tested":false}),
                )
            }
            Operation::TableProperty(s) => {
                expected_data =
                    table_plan::patch(&expected_data, s.property, s.old_value, s.new_value)?;
                (
                    "table_property",
                    serde_json::json!({"schema_version":1,"operation":"table_property_replace",
                    "plan_id":s.plan_id,"property":s.property,"old_value":s.old_value,
                    "new_value":s.new_value,"staged_only":true,"runtime_tested":false}),
                )
            }
            Operation::ItemAppend(s) => {
                let (version, kind, raw) = crate::item_create::generate_for_plan(source, s)?;
                if version != s.version
                    || kind != s.item_type
                    || raw.len() != s.new_stream_bytes
                    || change_plan::sha(&raw) != s.new_stream_sha256
                {
                    bail!("Generated item differs from reviewed manifest");
                }
                let count = s
                    .original_item_count
                    .checked_add(item_offset)
                    .context("Item count overflow")?;
                let index = s
                    .new_index
                    .checked_add(item_offset as usize)
                    .context("Item index overflow")?;
                let next = count.checked_add(1).context("Item count overflow")?;
                let slot = crate::item_create::item_path(index);
                if expected_streams.contains_key(&slot) {
                    bail!("Appended item slot already exists");
                }
                expected_data = table_plan::patch_u32(&expected_data, b"SEDT", count, next)?;
                expected_streams.insert(
                    slot.clone(),
                    (raw.len() as u64, s.new_stream_sha256.clone()),
                );
                new_streams.insert(slot, raw);
                item_offset += 1;
                (
                    "item_append",
                    serde_json::json!({"schema_version":1,"operation":"item_append",
                    "plan_id":s.plan_id,"item_name":s.item_name,"new_index":index,"new_item_count":next,
                    "new_stream_sha256":s.new_stream_sha256,"staged_only":true,"runtime_tested":false}),
                )
            }
            Operation::AssetAppend(s) => {
                let assets = assets.context("Asset root required")?;
                let (version, kind, raw) = crate::asset_create::generate(
                    assets,
                    &s.asset_name,
                    &s.media_input,
                    s.version,
                )?;
                if version != s.version
                    || kind != s.asset_kind
                    || raw.len() != s.new_stream_bytes
                    || change_plan::sha(&raw) != s.new_stream_sha256
                {
                    bail!("Generated asset differs from reviewed manifest");
                }
                let k = asset_kind_slot(kind);
                let count = s
                    .original_asset_count
                    .checked_add(asset_offsets[k])
                    .context("Asset count overflow")?;
                let index = s
                    .new_index
                    .checked_add(asset_offsets[k] as usize)
                    .context("Asset index overflow")?;
                let next = count.checked_add(1).context("Asset count overflow")?;
                let slot = crate::asset_create::slot(kind, index);
                if expected_streams.contains_key(&slot) {
                    bail!("Appended asset slot already exists");
                }
                expected_data = table_plan::patch_u32(
                    &expected_data,
                    crate::asset_create::count_tag(kind),
                    count,
                    next,
                )?;
                expected_streams.insert(
                    slot.clone(),
                    (raw.len() as u64, s.new_stream_sha256.clone()),
                );
                new_streams.insert(slot, raw);
                asset_offsets[k] += 1;
                (
                    "asset_append",
                    serde_json::json!({"schema_version":1,"operation":"asset_append",
                    "plan_id":s.plan_id,"asset_name":s.asset_name,"asset_kind":kind,"new_index":index,
                    "new_asset_count":next,"new_stream_sha256":s.new_stream_sha256,
                    "staged_only":true,"runtime_tested":false}),
                )
            }
            _ => bail!("Unsupported single-copy operation"),
        };
        steps.push(Step {
            reviewed_plan_id: op.id().into(),
            operation: kind.into(),
            receipt,
        });
    }
    {
        let mut c = cfb::open_rw(stage.path())?;
        if expected_data != original_data {
            c.create_stream("/GameStg/GameData")?
                .write_all(&expected_data)?;
        }
        for (index, raw) in &changed_items {
            c.create_stream(crate::item_create::item_path(*index))?
                .write_all(raw)?;
        }
        for (slot, raw) in &new_streams {
            c.create_new_stream(slot)?.write_all(raw)?;
        }
        c.flush()?;
    }
    let mac = vpx::open(stage.path())?.compute_mac()?;
    {
        let mut c = cfb::open_rw(stage.path())?;
        c.create_stream("/GameStg/MAC")?.write_all(&mac)?;
        c.flush()?;
    }
    apply_plan::require_mac(stage.path())?;
    let (actual_data, actual_streams) = apply_plan::snapshot(stage.path())?;
    if actual_data != expected_data
        || actual_streams != expected_streams
        || !matches_plan(stage.path(), p)?
    {
        bail!("Single-copy cumulative byte or typed readback mismatch");
    }
    let data = vpx::open(stage.path())?.read_gamedata()?;
    if data.code.string != original_script {
        bail!("Script changed in numeric batch");
    }
    if p.operations.iter().any(|o| {
        matches!(o,Operation::TableProperty(s) if matches!(s.property,
        table_plan::Property::SlopeMinDeg|table_plan::Property::SlopeMaxDeg))
    }) && (!data.angle_tilt_min.is_finite()
        || !data.angle_tilt_max.is_finite()
        || data.angle_tilt_min > data.angle_tilt_max)
    {
        bail!("Final slope ordering invalid");
    }
    let audit = structured_audit::audit(
        stage.path(),
        &AuditQuery {
            limit: Some(1),
            ..Default::default()
        },
    )?;
    if audit.script_parse_status == ScriptParseStatus::ParserErrorReported {
        bail!("Staged parser error");
    }
    batch_plan::validate_at(source, &p.source_path, p, assets)?;
    stage.as_file().sync_all()?;
    let output = change_plan::fingerprint(stage.path())?;
    if change_plan::fingerprint(source)? != p.source {
        bail!("Source changed before publication");
    }
    for op in &p.operations {
        if let Operation::AssetAppend(s) = op {
            let path =
                asset_plan::resolve(assets.context("Asset root required")?, &s.media_input.path)?;
            if change_plan::fingerprint(&path)? != s.media_input.fingerprint {
                bail!("Reviewed media changed before publication");
            }
        }
    }
    before_publish(&output)?;
    stage
        .persist_noclobber(target)
        .map_err(|e| e.error)
        .context("Cannot publish numeric batch without overwrite")?;
    Ok(Receipt {
        schema_version: 1,
        operation: "batch_replace".into(),
        plan_id: p.plan_id.clone(),
        output_name: name.into(),
        source: p.source.clone(),
        output,
        steps,
        execution_strategy: if new_streams.is_empty() {
            "single_copy_numeric"
        } else {
            "single_copy_append"
        }
        .into(),
        all_operations_readback: true,
        mac_verified: true,
        source_unchanged: true,
        runtime_tested: false,
    })
}
pub(crate) fn apply(
    source_root: &Path,
    output_root: &Path,
    assets: Option<&Path>,
    name: &str,
    p: &Plan,
    before_publish: impl FnOnce(&Fingerprint) -> Result<()>,
) -> Result<Receipt> {
    let source = Workspace::new(source_root)?.resolve(&p.source_path)?;
    let root = apply_plan::output_directory(source_root, output_root)?;
    let target = apply_plan::output_path(&root, name)?;
    let assets = if p.needs_assets() {
        Some(apply_asset::asset_root(
            source_root,
            output_root,
            assets.context("Asset root required")?,
        )?)
    } else {
        None
    };
    batch_plan::validate_at(&source, &p.source_path, p, assets.as_deref())?;
    apply_plan::require_mac(&source)?;
    if p.operations.iter().all(|o| {
        matches!(
            o,
            Operation::ObjectProperty(_)
                | Operation::TableProperty(_)
                | Operation::ItemAppend(_)
                | Operation::AssetAppend(_)
        )
    }) {
        return apply_single_copy(
            &source,
            &root,
            &target,
            name,
            p,
            assets.as_deref(),
            before_publish,
        );
    }
    let scratch = tempfile::Builder::new()
        .prefix(".vpx-mcp-batch-")
        .tempdir_in(&root)?;
    let mut current = scratch.path().join("a");
    let mut next = scratch.path().join("b");
    fs::create_dir(&current)?;
    fs::create_dir(&next)?;
    let relative = "stage.vpx";
    {
        let mut input = File::open(&source)?;
        let mut copy = File::create(current.join(relative))?;
        io::copy(&mut input, &mut copy)?;
        copy.sync_all()?;
    }
    if change_plan::fingerprint(&current.join(relative))? != p.source {
        bail!("Private copy differs from reviewed source");
    }
    let mut steps = Vec::new();
    let mut appended = 0u32;
    let mut assets_appended = [0u32; 2];
    for o in &p.operations {
        let path = current.join(relative);
        let fingerprint = change_plan::fingerprint(&path)?;
        let hash = fingerprint.sha256;
        let (operation, receipt) = match o {
            Operation::Script(s) => {
                let b = change_plan::rebase(&path, relative, hash, s)?;
                equal_intent(s, &b)?;
                (
                    "script",
                    serde_json::to_value(apply_plan::apply(
                        &current,
                        &next,
                        relative,
                        &b,
                        |_| Ok(()),
                    )?)?,
                )
            }
            Operation::ObjectProperty(s) => {
                let b = property_plan::plan(
                    &path,
                    relative,
                    &property_plan::Edit {
                        expected_source_sha256: hash,
                        index: s.index,
                        expected_name: s.item_name.clone(),
                        property: s.property,
                        expected_value: s.old_value,
                        new_value: s.new_value,
                    },
                )?;
                equal_intent(s, &b)?;
                (
                    "object_property",
                    serde_json::to_value(apply_property::apply(
                        &current,
                        &next,
                        relative,
                        &b,
                        |_| Ok(()),
                    )?)?,
                )
            }
            Operation::TableProperty(s) => {
                let b = table_plan::plan(
                    &path,
                    relative,
                    &table_plan::Edit {
                        expected_source_sha256: hash,
                        property: s.property,
                        expected_value: s.old_value,
                        new_value: s.new_value,
                    },
                )?;
                equal_intent(s, &b)?;
                (
                    "table_property",
                    serde_json::to_value(apply_table::apply(
                        &current,
                        &next,
                        relative,
                        &b,
                        |_| Ok(()),
                    )?)?,
                )
            }
            Operation::TypedProperty(s) => {
                let b = crate::typed_property::plan(
                    &path,
                    relative,
                    &crate::typed_property::Edit {
                        expected_source_sha256: hash,
                        index: s.index,
                        expected_name: s.item_name.clone(),
                        field: s.field,
                        expected_value: s.old_value.clone(),
                        new_value: s.new_value.clone(),
                    },
                )?;
                equal_intent(s, &b)?;
                (
                    "typed_property",
                    crate::typed_property::apply(&current, &next, relative, &b, |_| Ok(()))?,
                )
            }
            Operation::ObjectReference(s) => {
                let b = crate::reference_edit::plan(
                    &path,
                    relative,
                    &crate::reference_edit::Edit {
                        expected_source_sha256: hash,
                        index: s.index,
                        expected_name: s.item_name.clone(),
                        field: s.field,
                        expected_value: s.old_reference.clone(),
                        new_value: s.new_reference.clone(),
                    },
                )?;
                equal_intent(s, &b)?;
                (
                    "object_reference",
                    crate::reference_edit::apply(&current, &next, relative, &b, |_| Ok(()))?,
                )
            }
            Operation::ControlPoints(s) => {
                let b = crate::geometry_edit::rebase(&path, relative, hash, s)?;
                equal_intent(s, &b)?;
                (
                    "control_points",
                    crate::geometry_edit::apply(&current, &next, relative, &b, |_| Ok(()))?,
                )
            }
            Operation::ItemAppend(s) => {
                let b = if let Some(shape) = &s.geometry {
                    crate::item_create::plan_geometry(
                        &path,
                        relative,
                        &crate::geometry::Edit {
                            expected_source_sha256: hash,
                            name: s.item_name.clone(),
                            geometry: shape.clone(),
                        },
                    )?
                } else if let Some(origin) = &s.duplicate_origin {
                    crate::item_create::plan_duplicate(
                        &path,
                        relative,
                        &crate::item_create::DuplicateEdit {
                            expected_source_sha256: hash,
                            index: origin.index,
                            expected_name: origin.name.clone(),
                            name: s.item_name.clone(),
                            x: s.x,
                            y: s.y,
                        },
                    )?
                } else {
                    crate::item_create::plan(
                        &path,
                        relative,
                        &crate::item_create::Edit {
                            expected_source_sha256: hash,
                            kind: s.kind,
                            name: s.item_name.clone(),
                            x: s.x,
                            y: s.y,
                        },
                    )?
                };
                // Every append was reviewed against the original slot count.
                // Only the deterministic count/index offset may change; all
                // generated bytes, identity, version and origin remain bound.
                let mut adjusted = s.clone();
                adjusted.original_item_count = adjusted
                    .original_item_count
                    .checked_add(appended)
                    .context("Item count overflow")?;
                adjusted.new_index = adjusted
                    .new_index
                    .checked_add(appended as usize)
                    .context("Item index overflow")?;
                equal_intent(&adjusted, &b)?;
                appended += 1;
                (
                    "item_append",
                    serde_json::to_value(crate::apply_item::apply(
                        &current,
                        &next,
                        relative,
                        &b,
                        |_| Ok(()),
                    )?)?,
                )
            }
            Operation::ItemRemove(s) => {
                let b = crate::item_remove::plan(
                    &path,
                    relative,
                    &crate::item_remove::Edit {
                        expected_source_sha256: hash,
                        index: s.index,
                        expected_name: s.item_name.clone(),
                    },
                )?;
                equal_intent(s, &b)?;
                (
                    "item_remove",
                    crate::item_remove::apply(&current, &next, relative, &b, |_| Ok(()))?,
                )
            }
            Operation::Collection(s) => {
                let mut edit = s.edit.clone();
                edit.expected_source_sha256 = hash;
                let b = crate::collection_edit::plan(&path, relative, &edit)?;
                let mut adjusted = s.clone();
                adjusted.edit.expected_source_sha256 = edit.expected_source_sha256;
                equal_intent(&adjusted, &b)?;
                (
                    "collection",
                    crate::collection_edit::apply(&current, &next, relative, &b, |_| Ok(()))?,
                )
            }
            Operation::MaterialAppend(s) => {
                let b = crate::material_create::plan(
                    &path,
                    relative,
                    &crate::material_create::Edit {
                        expected_source_sha256: hash,
                        material: s.material.clone(),
                    },
                )?;
                equal_intent(s, &b)?;
                (
                    "material_append",
                    crate::material_create::apply(&current, &next, relative, &b, |_| Ok(()))?,
                )
            }
            Operation::ModernMaterial(s) => {
                let mut edit = s.edit.clone();
                edit.expected_source_sha256 = hash;
                let b = crate::modern_material::plan(&path, relative, &edit)?;
                let mut adjusted = s.clone();
                adjusted.edit.expected_source_sha256 = edit.expected_source_sha256;
                equal_intent(&adjusted, &b)?;
                (
                    "modern_material",
                    crate::modern_material::apply(&current, &next, relative, &b, |_| Ok(()))?,
                )
            }
            Operation::TableReference(s) => {
                let b = crate::table_reference::plan(
                    &path,
                    relative,
                    &crate::table_reference::Edit {
                        expected_source_sha256: hash,
                        field: s.field,
                        expected_value: s.old_reference.clone(),
                        new_value: s.new_reference.clone(),
                    },
                )?;
                equal_intent(s, &b)?;
                (
                    "table_reference",
                    crate::table_reference::apply(&current, &next, relative, &b, |_| Ok(()))?,
                )
            }
            Operation::AssetRemove(s) => {
                let b = crate::asset_remove::plan(
                    &path,
                    relative,
                    &crate::asset_remove::Edit {
                        expected_source_sha256: hash,
                        asset_kind: s.asset_kind,
                        index: s.index,
                        expected_name: s.asset_name.clone(),
                    },
                )?;
                equal_intent(s, &b)?;
                (
                    "asset_remove",
                    crate::asset_remove::apply(&current, &next, relative, &b, |_| Ok(()))?,
                )
            }
            Operation::AssetAppend(s) => {
                let assets = assets.as_deref().context("Asset root required")?;
                let b = crate::asset_create::plan_at(
                    &path,
                    relative,
                    assets,
                    &crate::asset_create::Edit {
                        expected_source_sha256: hash,
                        asset_name: s.asset_name.clone(),
                        asset_path: s.media_input.path.clone(),
                        expected_asset_sha256: s.media_input.fingerprint.sha256.clone(),
                    },
                )?;
                let k = asset_kind_slot(s.asset_kind);
                let mut adjusted = s.clone();
                adjusted.original_asset_count = adjusted
                    .original_asset_count
                    .checked_add(assets_appended[k])
                    .context("Asset count overflow")?;
                adjusted.new_index = adjusted
                    .new_index
                    .checked_add(assets_appended[k] as usize)
                    .context("Asset index overflow")?;
                equal_intent(&adjusted, &b)?;
                assets_appended[k] += 1;
                (
                    "asset_append",
                    crate::apply_asset_create::apply(
                        &current,
                        &next,
                        assets,
                        relative,
                        &b,
                        |_| Ok(()),
                    )?,
                )
            }
            Operation::Asset(s) => {
                let assets = assets.as_deref().context("Asset root required")?;
                let b = asset_plan::plan_at(
                    &path,
                    relative,
                    assets,
                    s.asset_kind,
                    &asset_plan::Edit {
                        expected_source_sha256: hash,
                        index: s.index,
                        expected_name: s.asset_name.clone(),
                        replacement_path: s.replacement.path.clone(),
                        expected_replacement_sha256: s.replacement.fingerprint.sha256.clone(),
                    },
                )?;
                equal_intent(s, &b)?;
                (
                    "asset",
                    serde_json::to_value(apply_asset::apply(
                        &current,
                        &next,
                        assets,
                        relative,
                        &b,
                        |_| Ok(()),
                    )?)?,
                )
            }
        };
        steps.push(Step {
            reviewed_plan_id: o.id().into(),
            operation: operation.into(),
            receipt,
        });
        fs::remove_file(path)?;
        std::mem::swap(&mut current, &mut next);
    }
    let final_path = current.join(relative);
    if !matches_plan(&final_path, p)? {
        bail!("Final cumulative readback failed");
    }
    apply_plan::require_mac(&final_path)?;
    // Verify all original input files again before public publication.
    batch_plan::validate_at(&source, &p.source_path, p, assets.as_deref())?;
    let mut stage = tempfile::Builder::new()
        .prefix(".vpx-mcp-stage-")
        .suffix(".vpx")
        .tempfile_in(&root)?;
    let mut input = File::open(&final_path)?;
    io::copy(&mut input, stage.as_file_mut())?;
    stage.as_file_mut().flush()?;
    stage.as_file().sync_all()?;
    let output = change_plan::fingerprint(stage.path())?;
    if output != change_plan::fingerprint(&final_path)? {
        bail!("Final publication copy mismatch");
    }
    if change_plan::fingerprint(&source)? != p.source {
        bail!("Source changed before publication");
    }
    for o in &p.operations {
        let input = match o {
            Operation::Asset(s) => Some(&s.replacement),
            Operation::AssetAppend(s) => Some(&s.media_input),
            _ => None,
        };
        if let Some(input) = input {
            let path = asset_plan::resolve(
                assets.as_deref().context("Asset root required")?,
                &input.path,
            )?;
            if change_plan::fingerprint(&path)? != input.fingerprint {
                bail!("Reviewed media changed before publication");
            }
        }
    }
    before_publish(&output)?;
    stage
        .persist_noclobber(&target)
        .map_err(|e| e.error)
        .context("Cannot publish batch without overwrite")?;
    Ok(Receipt {
        schema_version: 1,
        operation: "batch_replace".into(),
        plan_id: p.plan_id.clone(),
        output_name: name.into(),
        source: p.source.clone(),
        output,
        steps,
        execution_strategy: "private_intermediate_copies".into(),
        all_operations_readback: true,
        mac_verified: true,
        source_unchanged: true,
        runtime_tested: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "opt-in generated authoring performance measurement"]
    fn benchmark_independent_append_vs_sequence() -> Result<()> {
        use crate::sequence_plan::{self, Step as SequenceStep};
        use std::time::Instant;
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let assets = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        // Deterministic nonuniform media. No external tables or licensed
        // content; output sizes and actual elapsed times are reported.
        let png = assets.path().join("texture.png");
        image::RgbImage::from_fn(1024, 1024, |x, y| {
            let mut v = x
                .wrapping_mul(374761393)
                .wrapping_add(y.wrapping_mul(668265263));
            v = (v ^ (v >> 13)).wrapping_mul(1274126177);
            image::Rgb([v as u8, (v >> 8) as u8, (v >> 16) as u8])
        })
        .save(&png)?;
        let before = change_plan::fingerprint(&path)?;
        let media = change_plan::fingerprint(&png)?;
        let mut steps = Vec::new();
        let mut ops = Vec::new();
        let started = Instant::now();
        for name in ["TextureA", "TextureB", "TextureC"] {
            let edit = crate::asset_create::Edit {
                expected_source_sha256: before.sha256.clone(),
                asset_name: name.into(),
                asset_path: "texture.png".into(),
                expected_asset_sha256: media.sha256.clone(),
            };
            ops.push(Operation::AssetAppend(crate::asset_create::plan_at(
                &path,
                "source.vpx",
                assets.path(),
                &edit,
            )?));
            steps.push(SequenceStep::AssetAppend(edit));
        }
        for i in 0..5 {
            let edit = crate::item_create::Edit {
                expected_source_sha256: before.sha256.clone(),
                kind: crate::item_create::Kind::Kicker,
                name: format!("Kicker{i}"),
                x: 100.0 + 50.0 * i as f32,
                y: 200.0,
            };
            ops.push(Operation::ItemAppend(crate::item_create::plan(
                &path,
                "source.vpx",
                &edit,
            )?));
            steps.push(SequenceStep::ItemAppend(edit));
        }
        let batch = batch_plan::plan_at(&path, "source.vpx", &ops, Some(assets.path()))?;
        let batch_plan_ms = started.elapsed().as_millis();
        let started = Instant::now();
        let batch_receipt = apply(
            src.path(),
            out.path(),
            Some(assets.path()),
            "batch.vpx",
            &batch,
            |_| Ok(()),
        )?;
        let batch_apply_ms = started.elapsed().as_millis();
        let started = Instant::now();
        let sequence = sequence_plan::plan_at(
            &path,
            "source.vpx",
            &sequence_plan::Edit {
                expected_source_sha256: before.sha256.clone(),
                steps,
            },
            Some(assets.path()),
        )?;
        let sequence_plan_ms = started.elapsed().as_millis();
        let started = Instant::now();
        sequence_plan::apply(
            src.path(),
            out.path(),
            Some(assets.path()),
            "sequence.vpx",
            &sequence,
            |_| Ok(()),
        )?;
        let sequence_apply_ms = started.elapsed().as_millis();
        let batch_state = sequence_plan::state(&out.path().join("batch.vpx"))?;
        let sequence_state = sequence_plan::state(&out.path().join("sequence.vpx"))?;
        assert_eq!(batch_state, sequence_state);
        assert_eq!(batch_receipt.execution_strategy, "single_copy_append");
        assert_eq!(change_plan::fingerprint(&path)?, before);
        println!(
            "{}",
            serde_json::json!({
                "fixture":"generated_3_images_5_kickers","operations":8,"source_bytes":before.bytes,
                "media_bytes":media.bytes,"batch_output_bytes":batch_receipt.output.bytes,
                "sequence_output_bytes":change_plan::fingerprint(&out.path().join("sequence.vpx"))?.bytes,
                "batch_plan_ms":batch_plan_ms,"batch_apply_ms":batch_apply_ms,
                "sequence_plan_ms":sequence_plan_ms,"sequence_apply_ms":sequence_apply_ms,
                "logical_state_sha256":batch_state,"logical_states_equal":true,
                "runtime_tested":false
            })
        );
        Ok(())
    }
    #[test]
    fn append_single_copy_preserves_catalogs_and_rejects_stale_media() -> Result<()> {
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let assets = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let png = assets.path().join("image.png");
        image::RgbImage::from_pixel(2, 2, image::Rgb([1, 2, 3])).save(&png)?;
        let before = change_plan::fingerprint(&path)?;
        let mut ops = Vec::new();
        for name in ["ImageA", "ImageB"] {
            ops.push(Operation::AssetAppend(crate::asset_create::plan_at(
                &path,
                "source.vpx",
                assets.path(),
                &crate::asset_create::Edit {
                    expected_source_sha256: before.sha256.clone(),
                    asset_name: name.into(),
                    asset_path: "image.png".into(),
                    expected_asset_sha256: change_plan::fingerprint(&png)?.sha256,
                },
            )?));
        }
        for name in ["KickerA", "KickerB"] {
            ops.push(Operation::ItemAppend(crate::item_create::plan(
                &path,
                "source.vpx",
                &crate::item_create::Edit {
                    expected_source_sha256: before.sha256.clone(),
                    kind: crate::item_create::Kind::Kicker,
                    name: name.into(),
                    x: 100.0,
                    y: 200.0,
                },
            )?));
        }
        let p = batch_plan::plan_at(&path, "source.vpx", &ops, Some(assets.path()))?;
        assert!(
            apply(
                src.path(),
                out.path(),
                Some(assets.path()),
                "cancelled.vpx",
                &p,
                |_| bail!("Cancelled")
            )
            .is_err()
        );
        assert_eq!(fs::read_dir(out.path())?.count(), 0);
        let receipt = apply(
            src.path(),
            out.path(),
            Some(assets.path()),
            "result.vpx",
            &p,
            |_| Ok(()),
        )?;
        assert_eq!(receipt.execution_strategy, "single_copy_append");
        let result = out.path().join("result.vpx");
        assert!(matches_plan(&result, &p)?);
        let (old, old_streams) = apply_plan::snapshot(&path)?;
        let (new, mut new_streams) = apply_plan::snapshot(&result)?;
        let expected = table_plan::patch_u32(&old, b"SEDT", 0, 2)?;
        let expected = table_plan::patch_u32(&expected, b"SIMG", 0, 2)?;
        assert_eq!(new, expected);
        for i in 0..2 {
            new_streams
                .remove(&crate::item_create::item_path(i))
                .context("Missing appended item")?;
            new_streams
                .remove(&crate::asset_create::slot(asset_plan::Kind::Image, i))
                .context("Missing appended image")?;
        }
        assert_eq!(old_streams, new_streams);
        fs::write(&png, b"changed")?;
        assert!(
            apply(
                src.path(),
                out.path(),
                Some(assets.path()),
                "stale.vpx",
                &p,
                |_| Ok(())
            )
            .is_err()
        );
        assert!(!out.path().join("stale.vpx").exists());
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }
    #[test]
    fn numeric_single_copy_cumulative_bytes_and_cancellation() -> Result<()> {
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut t = vpx::read(&path)?;
        let mut f = vpx::gameitem::flipper::Flipper::default();
        f.name = "Existing".into();
        f.strength = 2200.0;
        f.mass = 1.0;
        t.add_game_item(vpx::gameitem::GameItemEnum::Flipper(f));
        t.gamedata.friction = 0.3;
        vpx::write(&path, &t)?;
        let before = change_plan::fingerprint(&path)?;
        let make = |property, old, new| -> Result<Operation> {
            Ok(Operation::ObjectProperty(property_plan::plan(
                &path,
                "source.vpx",
                &property_plan::Edit {
                    expected_source_sha256: before.sha256.clone(),
                    index: 0,
                    expected_name: "Existing".into(),
                    property,
                    expected_value: old,
                    new_value: new,
                },
            )?))
        };
        let a = make(property_plan::Property::FlipperStrength, 2200.0, 2500.0)?;
        let b = make(property_plan::Property::FlipperMass, 1.0, 2.0)?;
        let c = Operation::TableProperty(table_plan::plan(
            &path,
            "source.vpx",
            &table_plan::Edit {
                expected_source_sha256: before.sha256.clone(),
                property: table_plan::Property::Friction,
                expected_value: 0.3,
                new_value: 0.5,
            },
        )?);
        let p = batch_plan::plan_at(&path, "source.vpx", &[a, b, c], None)?;
        assert!(
            apply(src.path(), out.path(), None, "blocked.vpx", &p, |_| bail!(
                "Cancelled"
            ))
            .is_err()
        );
        assert_eq!(fs::read_dir(out.path())?.count(), 0);
        let receipt = apply(src.path(), out.path(), None, "numeric.vpx", &p, |_| Ok(()))?;
        assert_eq!(receipt.execution_strategy, "single_copy_numeric");
        let target = out.path().join("numeric.vpx");
        assert!(matches_plan(&target, &p)?);
        assert_eq!(change_plan::fingerprint(&path)?, before);
        let (old_data, mut old_streams) = apply_plan::snapshot(&path)?;
        let (new_data, mut new_streams) = apply_plan::snapshot(&target)?;
        old_streams.remove(&crate::item_create::item_path(0));
        new_streams.remove(&crate::item_create::item_path(0));
        assert_eq!(old_streams, new_streams);
        assert_eq!(
            new_data,
            table_plan::patch(&old_data, table_plan::Property::Friction, 0.3, 0.5)?
        );
        let mut expected = apply_property::read_item_at(&path, 0)?;
        for op in &p.operations {
            if let Operation::ObjectProperty(s) = op {
                expected = apply_property::patched(&expected, s)?;
            }
        }
        assert_eq!(apply_property::read_item_at(&target, 0)?, expected);
        assert!(apply(src.path(), out.path(), None, "numeric.vpx", &p, |_| Ok(())).is_err());
        Ok(())
    }
    #[test]
    fn collection_and_object_property_batch_preserves_full_gamedata_hash() -> Result<()> {
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut t = vpx::read(&path)?;
        let mut f = vpx::gameitem::flipper::Flipper::default();
        f.name = "Existing".into();
        f.strength = 2200.0;
        t.add_game_item(vpx::gameitem::GameItemEnum::Flipper(f));
        vpx::write(&path, &t)?;
        let before = change_plan::fingerprint(&path)?;
        let property = Operation::ObjectProperty(property_plan::plan(
            &path,
            "source.vpx",
            &property_plan::Edit {
                expected_source_sha256: before.sha256.clone(),
                index: 0,
                expected_name: "Existing".into(),
                property: property_plan::Property::FlipperStrength,
                expected_value: 2200.0,
                new_value: 2500.0,
            },
        )?);
        let collection = Operation::Collection(crate::collection_edit::plan(
            &path,
            "source.vpx",
            &crate::collection_edit::Edit {
                expected_source_sha256: before.sha256.clone(),
                expected_collection: None,
                collection: crate::collection_edit::Spec {
                    name: "Flippers".into(),
                    items: vec!["Existing".into()],
                    fire_events: false,
                    stop_single_events: false,
                    group_elements: false,
                },
            },
        )?);
        let append = Operation::ItemAppend(crate::item_create::plan(
            &path,
            "source.vpx",
            &crate::item_create::Edit {
                expected_source_sha256: before.sha256.clone(),
                kind: crate::item_create::Kind::Kicker,
                name: "NewKicker".into(),
                x: 100.0,
                y: 200.0,
            },
        )?);
        assert!(
            batch_plan::plan_at(&path, "source.vpx", &[append, collection.clone()], None).is_err()
        );
        let p = batch_plan::plan_at(&path, "source.vpx", &[property, collection], None)?;
        apply(src.path(), out.path(), None, "result.vpx", &p, |_| Ok(()))?;
        assert!(matches_plan(&out.path().join("result.vpx"), &p)?);
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }
    #[test]
    fn grouped_gi_intensity_edit_preserves_color_and_unselected_objects() -> Result<()> {
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        let mut first = vpx::gameitem::light::Light::default();
        first.name = "GI_Left".into();
        first.intensity = 10.0;
        first.color.r = 12;
        first.color.g = 34;
        first.color.b = 56;
        let mut second = vpx::gameitem::light::Light::default();
        second.name = "GI_Right".into();
        second.intensity = 20.0;
        second.color.r = 78;
        second.color.g = 90;
        second.color.b = 123;
        let mut unrelated = vpx::gameitem::flipper::Flipper::default();
        unrelated.name = "Unrelated".into();
        table.add_game_item(vpx::gameitem::GameItemEnum::Light(first));
        table.add_game_item(vpx::gameitem::GameItemEnum::Light(second));
        table.add_game_item(vpx::gameitem::GameItemEnum::Flipper(unrelated));
        vpx::write(&path, &table)?;
        let before = change_plan::fingerprint(&path)?;
        let source_items = vpx::open(&path)?.read_gameitems()?;
        let operations = [(0, "GI_Left", 10.0, 15.0), (1, "GI_Right", 20.0, 25.0)]
            .into_iter()
            .map(|(index, name, expected_value, new_value)| {
                Ok(Operation::ObjectProperty(property_plan::plan(
                    &path,
                    "source.vpx",
                    &property_plan::Edit {
                        expected_source_sha256: before.sha256.clone(),
                        index,
                        expected_name: name.into(),
                        property: property_plan::Property::LightIntensity,
                        expected_value,
                        new_value,
                    },
                )?))
            })
            .collect::<Result<Vec<_>>>()?;
        let plan = batch_plan::plan_at(&path, "source.vpx", &operations, None)?;
        apply(src.path(), out.path(), None, "grouped.vpx", &plan, |_| {
            Ok(())
        })?;
        let target = out.path().join("grouped.vpx");
        let result_items = vpx::open(&target)?.read_gameitems()?;
        for (index, expected_intensity) in [(0, 15.0), (1, 25.0)] {
            let (
                vpx::gameitem::GameItemEnum::Light(before),
                vpx::gameitem::GameItemEnum::Light(after),
            ) = (&source_items[index], &result_items[index])
            else {
                bail!("Expected light record")
            };
            assert_eq!(after.intensity, expected_intensity);
            assert_eq!(after.color, before.color);
        }
        assert_eq!(
            crate::apply_property::read_item_at(&path, 2)?,
            crate::apply_property::read_item_at(&target, 2)?
        );
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }
    #[test]
    fn multiple_appends_bind_order_and_final_slots() -> Result<()> {
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let before = change_plan::fingerprint(&path)?;
        let make = |name: &str, kind: crate::item_create::Kind| -> Result<Operation> {
            Ok(Operation::ItemAppend(crate::item_create::plan(
                &path,
                "source.vpx",
                &crate::item_create::Edit {
                    expected_source_sha256: before.sha256.clone(),
                    kind,
                    name: name.into(),
                    x: 100.0,
                    y: 200.0,
                },
            )?))
        };
        let a = make("First", crate::item_create::Kind::Kicker)?;
        let b = make("Second", crate::item_create::Kind::Bumper)?;
        let collision = make("first", crate::item_create::Kind::Flipper)?;
        assert!(batch_plan::plan_at(&path, "source.vpx", &[a.clone(), collision], None).is_err());
        let p = batch_plan::plan_at(&path, "source.vpx", &[a, b], None)?;
        let mut altered = p.clone();
        altered.operations.reverse();
        assert!(batch_plan::validate_at(&path, "source.vpx", &altered, None).is_err());
        assert!(
            apply(src.path(), out.path(), None, "blocked.vpx", &p, |_| bail!(
                "Cancelled"
            ))
            .is_err()
        );
        assert_eq!(fs::read_dir(out.path())?.count(), 0);
        let receipt = apply(src.path(), out.path(), None, "result.vpx", &p, |_| Ok(()))?;
        assert_eq!(receipt.steps.len(), 2);
        let target = out.path().join("result.vpx");
        assert!(matches_plan(&target, &p)?);
        let items = vpx::open(&target)?.read_gameitems()?;
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].name(), "First");
        assert_eq!(items[1].name(), "Second");
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }
    #[test]
    fn mixed_item_append_and_existing_property_are_atomic() -> Result<()> {
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut t = vpx::read(&path)?;
        let mut f = vpx::gameitem::flipper::Flipper::default();
        f.name = "Existing".into();
        f.strength = 2200.0;
        t.add_game_item(vpx::gameitem::GameItemEnum::Flipper(f));
        vpx::write(&path, &t)?;
        let before = change_plan::fingerprint(&path)?;
        let property = Operation::ObjectProperty(property_plan::plan(
            &path,
            "source.vpx",
            &property_plan::Edit {
                expected_source_sha256: before.sha256.clone(),
                index: 0,
                expected_name: "Existing".into(),
                property: property_plan::Property::FlipperStrength,
                expected_value: 2200.0,
                new_value: 2500.0,
            },
        )?);
        let append = Operation::ItemAppend(crate::item_create::plan(
            &path,
            "source.vpx",
            &crate::item_create::Edit {
                expected_source_sha256: before.sha256.clone(),
                kind: crate::item_create::Kind::Kicker,
                name: "NewKicker".into(),
                x: 100.0,
                y: 200.0,
            },
        )?);
        assert!(
            batch_plan::plan_at(&path, "source.vpx", &[append.clone(), append.clone()], None)
                .is_err()
        );
        let p = batch_plan::plan_at(&path, "source.vpx", &[append, property], None)?;
        assert!(
            apply(src.path(), out.path(), None, "blocked.vpx", &p, |_| bail!(
                "Cancelled"
            ))
            .is_err()
        );
        assert!(!out.path().join("blocked.vpx").exists());
        apply(src.path(), out.path(), None, "mixed.vpx", &p, |_| Ok(()))?;
        assert!(matches_plan(&out.path().join("mixed.vpx"), &p)?);
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }
    #[test]
    fn cumulative_script_and_physics_with_no_partial_output() -> Result<()> {
        let source = tempfile::tempdir()?;
        let output = tempfile::tempdir()?;
        let path = source.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        table.gamedata.friction = 0.3;
        table.set_script("Option Explicit\r\nConst Value = 1\r\n".into());
        vpx::write(&path, &table)?;
        let before = change_plan::fingerprint(&path)?;
        let script = Operation::Script(change_plan::plan(
            &path,
            "source.vpx",
            &change_plan::Edit {
                expected_source_sha256: before.sha256.clone(),
                old_text: "Value = 1".into(),
                new_text: "Value = 2".into(),
            },
        )?);
        let physics = Operation::TableProperty(table_plan::plan(
            &path,
            "source.vpx",
            &table_plan::Edit {
                expected_source_sha256: before.sha256.clone(),
                property: table_plan::Property::Friction,
                expected_value: 0.3,
                new_value: 0.5,
            },
        )?);
        let p = batch_plan::plan_at(&path, "source.vpx", &[script, physics], None)?;
        assert!(
            apply(
                source.path(),
                output.path(),
                None,
                "blocked.vpx",
                &p,
                |_| bail!("Cancelled")
            )
            .is_err()
        );
        assert_eq!(fs::read_dir(output.path())?.count(), 0);
        let r = apply(
            source.path(),
            output.path(),
            None,
            "new.vpx",
            &p,
            |_| Ok(()),
        )?;
        assert_eq!(r.steps.len(), 2);
        assert!(matches_plan(&output.path().join("new.vpx"), &p)?);
        assert_eq!(change_plan::fingerprint(&path)?, before);
        assert!(
            apply(
                source.path(),
                output.path(),
                None,
                "new.vpx",
                &p,
                |_| Ok(())
            )
            .is_err()
        );
        assert_eq!(fs::read_dir(output.path())?.count(), 1);
        Ok(())
    }
}
