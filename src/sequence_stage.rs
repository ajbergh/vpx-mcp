//! Apply supported reviewed steps in place to a sequence-owned private stage.
//! No caller-supplied public path or publication operation is exposed here.
use crate::{
    apply_asset, apply_asset_create, apply_item, apply_plan, apply_property, apply_table,
    asset_create, asset_remove, change_plan, collection_edit, geometry_edit, item_create,
    item_remove, material_create, modern_material, reference_edit,
    structured_audit::{self, AuditQuery, ScriptParseStatus},
    table_plan, table_reference,
    transaction::ReviewedPlan,
    typed_property,
};
use anyhow::{Context, Result, bail};
use std::{
    io::Write,
    path::{Path, PathBuf},
};
use vpin::vpx;

enum StreamChange {
    None,
    Add(PathBuf, Vec<u8>),
    Replace(PathBuf, Vec<u8>),
    Remove(PathBuf),
}
fn hash(raw: &[u8]) -> (u64, String) {
    (raw.len() as u64, change_plan::sha(raw))
}
fn check_hash(raw: &[u8], expected: &str) -> Result<()> {
    if change_plan::sha(raw) != expected {
        bail!("Private stage bytes differ from reviewed hash");
    }
    Ok(())
}
fn read_item(
    path: &Path,
    index: usize,
    streams: &apply_plan::Streams,
) -> Result<(PathBuf, Vec<u8>)> {
    let slot = item_create::item_path(index);
    let raw = apply_property::read_item_at(path, index)?;
    if streams.get(&slot) != Some(&hash(&raw)) {
        bail!("Private item snapshot mismatch");
    }
    Ok((slot, raw))
}
/// True only for known operations; unsupported steps use the existing copy
/// engine. Once an in-place step is started, any failure aborts the entire
/// simulation; never retry against the partially changed private stage.
pub(crate) fn apply(path: &Path, p: &ReviewedPlan, assets: Option<&Path>) -> Result<bool> {
    if let ReviewedPlan::Script(p) = p {
        apply_plan::apply_stage(path, p)?;
        return Ok(true);
    }
    if let ReviewedPlan::CatalogRemove(p) = p {
        crate::catalog_remove::apply_stage(path, p)?;
        return Ok(true);
    }
    if let ReviewedPlan::ItemRename(p) = p {
        crate::item_rename::apply_stage(path, p)?;
        return Ok(true);
    }
    if !matches!(
        p,
        ReviewedPlan::Property(_)
            | ReviewedPlan::Table(_)
            | ReviewedPlan::TypedProperty(_)
            | ReviewedPlan::Reference(_)
            | ReviewedPlan::GeometryEdit(_)
            | ReviewedPlan::TableReference(_)
            | ReviewedPlan::ItemAppend(_)
            | ReviewedPlan::ItemRemove(_)
            | ReviewedPlan::AssetAppend(_)
            | ReviewedPlan::AssetRemove(_)
            | ReviewedPlan::MaterialAppend(_)
            | ReviewedPlan::ModernMaterial(_)
            | ReviewedPlan::Collection(_)
            | ReviewedPlan::MeshEdit(_)
            | ReviewedPlan::Asset(_)
    ) {
        return Ok(false);
    }
    p.validate(path, assets)?;
    if &change_plan::fingerprint(path)? != p.source() {
        bail!("Private stage revision changed");
    }
    apply_plan::require_mac(path)?;
    let (original, mut streams) = apply_plan::snapshot(path)?;
    let mut data = original.clone();
    let original_script = vpx::open(path)?.read_gamedata()?.code.string;
    let change = match p {
        ReviewedPlan::Asset(s) => {
            let root = assets.context("Asset root required")?;
            let replacement = apply_asset::reviewed_payload(root, &s.replacement)?;
            let slot = apply_asset::stream_path(s);
            let raw = apply_asset::read_stream(path, &slot)?;
            if streams.get(&slot) != Some(&hash(&raw)) {
                bail!("Original asset stream mismatch");
            }
            let old = apply_asset::payload(path, s, false)?;
            let next = match s.asset_kind {
                crate::asset_plan::Kind::Image => {
                    crate::asset_patch::image(&raw, &old, &replacement)?
                }
                crate::asset_plan::Kind::Sound => crate::asset_patch::sound(
                    &raw,
                    &old,
                    &replacement,
                    vpx::open(path)?.read_version()?.u32() >= 1031,
                )?,
            };
            StreamChange::Replace(slot, next)
        }
        ReviewedPlan::MeshEdit(s) => {
            let root = assets.context("Asset root required")?;
            let mesh = crate::mesh_asset::load(root, &s.mesh.path)?;
            if mesh.summary != s.mesh {
                bail!("Reviewed mesh changed");
            }
            let (slot, raw) = read_item(path, s.index, &streams)?;
            check_hash(&raw, &s.original_stream_sha256)?;
            let next = crate::mesh_edit::patch(
                &raw,
                &crate::mesh_edit::decoded(path, s.index)?,
                &mesh,
                s.version,
            )?;
            check_hash(&next, &s.proposed_stream_sha256)?;
            if next.len() != s.proposed_stream_bytes {
                bail!("Mesh patch size mismatch");
            }
            StreamChange::Replace(slot, next)
        }
        ReviewedPlan::Property(s) => {
            let (slot, raw) = read_item(path, s.index, &streams)?;
            let next = apply_property::patched(&raw, s)?;
            if next.len() != raw.len() {
                bail!("Numeric patch size changed");
            }
            StreamChange::Replace(slot, next)
        }
        ReviewedPlan::TypedProperty(s) => {
            let (slot, raw) = read_item(path, s.index, &streams)?;
            check_hash(&raw, &s.original_stream_sha256)?;
            let next = typed_property::patch(&raw, s)?;
            check_hash(&next, &s.proposed_stream_sha256)?;
            if next.len() != s.proposed_stream_bytes {
                bail!("Typed patch size mismatch");
            }
            StreamChange::Replace(slot, next)
        }
        ReviewedPlan::Reference(s) => {
            let (slot, raw) = read_item(path, s.index, &streams)?;
            check_hash(&raw, &s.original_stream_sha256)?;
            let next = reference_edit::patch(&raw, s)?;
            check_hash(&next, &s.proposed_stream_sha256)?;
            if next.len() != s.proposed_stream_bytes {
                bail!("Reference patch size mismatch");
            }
            StreamChange::Replace(slot, next)
        }
        ReviewedPlan::GeometryEdit(s) => {
            let (slot, raw) = read_item(path, s.index, &streams)?;
            check_hash(&raw, &s.original_stream_sha256)?;
            let next = geometry_edit::patch(&raw, s)?;
            check_hash(&next, &s.proposed_stream_sha256)?;
            if next.len() != s.proposed_stream_bytes {
                bail!("Geometry patch size mismatch");
            }
            StreamChange::Replace(slot, next)
        }
        ReviewedPlan::Table(s) => {
            data = table_plan::patch(&data, s.property, s.old_value, s.new_value)?;
            StreamChange::None
        }
        ReviewedPlan::TableReference(s) => {
            check_hash(&data, &s.original_gamedata_sha256)?;
            data = table_reference::patched(&data, s.field, &s.old_reference, &s.new_reference)?;
            check_hash(&data, &s.proposed_gamedata_sha256)?;
            StreamChange::None
        }
        ReviewedPlan::ItemAppend(s) => {
            let (version, kind, raw) = item_create::generate_for_plan(path, s)?;
            if version != s.version || kind != s.item_type || raw.len() != s.new_stream_bytes {
                bail!("Generated item mismatch");
            }
            check_hash(&raw, &s.new_stream_sha256)?;
            data = table_plan::patch_u32(
                &data,
                b"SEDT",
                s.original_item_count,
                s.original_item_count
                    .checked_add(1)
                    .context("Count overflow")?,
            )?;
            StreamChange::Add(item_create::item_path(s.new_index), raw)
        }
        ReviewedPlan::ItemRemove(s) => {
            let slot = item_create::item_path(s.index);
            if streams.get(&slot)
                != Some(&(
                    s.removed_stream_bytes as u64,
                    s.removed_stream_sha256.clone(),
                ))
            {
                bail!("Removed item mismatch");
            }
            data = table_plan::patch_u32(
                &data,
                b"SEDT",
                s.original_item_count,
                s.original_item_count
                    .checked_sub(1)
                    .context("Count underflow")?,
            )?;
            StreamChange::Remove(slot)
        }
        ReviewedPlan::AssetAppend(s) => {
            let assets = assets.context("Asset root required")?;
            let (version, kind, raw) =
                asset_create::generate(assets, &s.asset_name, &s.media_input, s.version)?;
            if version != s.version || kind != s.asset_kind || raw.len() != s.new_stream_bytes {
                bail!("Generated asset mismatch");
            }
            check_hash(&raw, &s.new_stream_sha256)?;
            data = table_plan::patch_u32(
                &data,
                asset_create::count_tag(kind),
                s.original_asset_count,
                s.original_asset_count
                    .checked_add(1)
                    .context("Count overflow")?,
            )?;
            StreamChange::Add(asset_create::slot(kind, s.new_index), raw)
        }
        ReviewedPlan::AssetRemove(s) => {
            let slot = asset_create::slot(s.asset_kind, s.index);
            if streams.get(&slot)
                != Some(&(
                    s.removed_stream_bytes as u64,
                    s.removed_stream_sha256.clone(),
                ))
            {
                bail!("Removed asset mismatch");
            }
            check_hash(&data, &s.original_gamedata_sha256)?;
            data = table_plan::patch_u32(
                &data,
                asset_create::count_tag(s.asset_kind),
                s.original_asset_count,
                s.original_asset_count
                    .checked_sub(1)
                    .context("Count underflow")?,
            )?;
            check_hash(&data, &s.proposed_gamedata_sha256)?;
            StreamChange::Remove(slot)
        }
        ReviewedPlan::MaterialAppend(s) => {
            check_hash(&data, &s.original_gamedata_sha256)?;
            data = material_create::patched(path, &data, &s.material)?;
            check_hash(&data, &s.proposed_gamedata_sha256)?;
            StreamChange::None
        }
        ReviewedPlan::ModernMaterial(s) => {
            check_hash(&data, &s.original_gamedata_sha256)?;
            data = modern_material::patched(path, &data, &s.edit)?.0;
            check_hash(&data, &s.proposed_gamedata_sha256)?;
            StreamChange::None
        }
        ReviewedPlan::Collection(s) => {
            check_hash(&data, &s.original_gamedata_sha256)?;
            data = table_plan::patch_u32(&data, b"SCOL", s.original_count, s.proposed_count)?;
            check_hash(&data, &s.proposed_gamedata_sha256)?;
            let raw = collection_edit::generate(&s.edit.collection)?;
            check_hash(&raw, &s.proposed_stream_sha256)?;
            let slot = collection_edit::stream_path(s.index);
            if streams.get(&slot).map(|(_, h)| h) != s.original_stream_sha256.as_ref() {
                bail!("Original collection mismatch");
            }
            if s.original_stream_sha256.is_some() {
                StreamChange::Replace(slot, raw)
            } else {
                StreamChange::Add(slot, raw)
            }
        }
        _ => bail!("Unsupported private stage operation"),
    };
    match &change {
        StreamChange::None => {}
        StreamChange::Add(slot, raw) => {
            if streams.insert(slot.clone(), hash(raw)).is_some() {
                bail!("Append slot occupied");
            }
        }
        StreamChange::Replace(slot, raw) => {
            if streams.insert(slot.clone(), hash(raw)).is_none() {
                bail!("Replacement slot absent");
            }
        }
        StreamChange::Remove(slot) => {
            if streams.remove(slot).is_none() {
                bail!("Removal slot absent");
            }
        }
    }
    if &change_plan::fingerprint(path)? != p.source() {
        bail!("Private stage changed before patch");
    }
    {
        let mut c = cfb::open_rw(path)?;
        if data != original {
            c.create_stream("/GameStg/GameData")?.write_all(&data)?;
        }
        match &change {
            StreamChange::None => {}
            StreamChange::Add(slot, raw) => c.create_new_stream(slot)?.write_all(raw)?,
            StreamChange::Replace(slot, raw) => c.create_stream(slot)?.write_all(raw)?,
            StreamChange::Remove(slot) => c.remove_stream(slot)?,
        }
        c.flush()?;
    }
    let mac = vpx::open(path)?.compute_mac()?;
    {
        let mut c = cfb::open_rw(path)?;
        c.create_stream("/GameStg/MAC")?.write_all(&mac)?;
        c.flush()?;
    }
    apply_plan::require_mac(path)?;
    let (after, actual) = apply_plan::snapshot(path)?;
    if after != data || actual != streams {
        bail!("Private stage unexpected stream changes");
    }
    if let StreamChange::Add(slot, raw) | StreamChange::Replace(slot, raw) = &change {
        if apply_asset::read_stream(path, slot)? != *raw {
            bail!("Private stage stream readback mismatch");
        }
    }
    let verified = match p {
        ReviewedPlan::Asset(s) => {
            let root = assets.context("Asset root required")?;
            apply_asset::reviewed_payload(root, &s.replacement)?;
            apply_asset::matches_plan(path, s)?
        }
        ReviewedPlan::MeshEdit(s) => {
            let root = assets.context("Asset root required")?;
            if crate::mesh_asset::load(root, &s.mesh.path)?.summary != s.mesh {
                bail!("Reviewed mesh changed during stage edit");
            }
            crate::mesh_edit::matches_plan(path, s)?
        }
        ReviewedPlan::Property(s) => apply_property::matches_plan(path, s)?,
        ReviewedPlan::Table(s) => apply_table::matches_plan(path, s)?,
        ReviewedPlan::TypedProperty(s) => typed_property::matches_plan(path, s)?,
        ReviewedPlan::Reference(s) => reference_edit::matches_plan(path, s)?,
        ReviewedPlan::GeometryEdit(s) => geometry_edit::matches_plan(path, s)?,
        ReviewedPlan::TableReference(s) => table_reference::matches_plan(path, s)?,
        ReviewedPlan::ItemAppend(s) => apply_item::matches_plan(path, s)?,
        ReviewedPlan::ItemRemove(s) => item_remove::matches_plan(path, s)?,
        ReviewedPlan::AssetAppend(s) => {
            let root = assets.context("Asset root required")?;
            if change_plan::fingerprint(&crate::asset_plan::resolve(root, &s.media_input.path)?)?
                != s.media_input.fingerprint
            {
                bail!("Reviewed media changed during stage edit");
            }
            apply_asset_create::matches_plan(path, s)?
        }
        ReviewedPlan::AssetRemove(s) => asset_remove::matches_plan(path, s)?,
        ReviewedPlan::MaterialAppend(s) => material_create::matches_plan(path, s)?,
        ReviewedPlan::ModernMaterial(s) => modern_material::matches_plan(path, s)?,
        ReviewedPlan::Collection(s) => collection_edit::matches_plan(path, s)?,
        _ => false,
    };
    if !verified || vpx::open(path)?.read_gamedata()?.code.string != original_script {
        bail!("Private stage typed/script readback mismatch");
    }
    let audit = structured_audit::audit(
        path,
        &AuditQuery {
            limit: Some(1),
            ..Default::default()
        },
    )?;
    if audit.script_parse_status == ScriptParseStatus::ParserErrorReported {
        bail!("Private stage parser error");
    }
    std::fs::OpenOptions::new()
        .write(true)
        .open(path)?
        .sync_all()?;
    Ok(true)
}
