//! Conservative, reviewed removal of a final material or collection slot.
//! No cascade, reindexing, script rewriting or unknown-row normalization.
use crate::{
    apply_asset, apply_plan, asset_remove,
    change_plan::{self, Fingerprint, PlanValidation},
    collection_edit, gamedata_records as records, modern_material,
    structured_audit::{self, AuditQuery, ScriptParseStatus},
    table_plan,
    workspace::Workspace,
};
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::File,
    io::{self, Write},
    path::{Path, PathBuf},
};
use vpin::vpx::{
    self,
    gamedata::{GameData, write_all_gamedata_records},
    gameitem::GameItemEnum,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Material,
    Collection,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub expected_source_sha256: String,
    pub kind: Kind,
    pub index: usize,
    pub expected_name: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub schema_version: u32,
    pub operation: String,
    pub plan_id: String,
    pub source_path: String,
    pub source: Fingerprint,
    pub kind: Kind,
    pub index: usize,
    pub entry_name: String,
    pub version: u32,
    pub original_count: u32,
    pub original_gamedata_sha256: String,
    pub proposed_gamedata_sha256: String,
    pub removed_stream_sha256: Option<String>,
    pub removed_stream_bytes: Option<u64>,
    pub dependency_policy: String,
    pub apply_enabled: bool,
}
fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 31
        && s.as_bytes()[0].is_ascii_alphabetic()
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}
fn material_patch(path: &Path, raw: &[u8], name: &str, index: usize) -> Result<Vec<u8>> {
    let mut f = vpx::open(path)?;
    let version = f.read_version()?;
    let d = f.read_gamedata()?;
    let count = d.materials_size as usize;
    let physics = d
        .materials_physics_old
        .as_deref()
        .context("Missing parallel physics rows")?;
    if count == 0
        || count > 10000
        || index != count - 1
        || d.materials_old.len() != count
        || physics.len() != count
    {
        bail!("Only a complete final material row can be removed");
    }
    let mut names = HashSet::new();
    if d.materials_old.iter().zip(physics).any(|(m, p)| {
        m.name != p.name || m.name.is_empty() || !names.insert(m.name.to_ascii_lowercase())
    }) || d.materials_old[index].name != name
    {
        bail!("Ambiguous or mismatched material catalog");
    }
    let list = records::records(raw)?;
    let masi = records::unique(&list, b"MASI")?.context("Missing MASI")?;
    let mate = records::unique(&list, b"MATE")?.context("Missing MATE")?;
    let phma = records::unique(&list, b"PHMA")?.context("Missing PHMA")?;
    let matr: Vec<_> = list.iter().filter(|r| &r.tag == b"MATR").collect();
    if raw[masi.payload.clone()] != d.materials_size.to_le_bytes()
        || mate.payload.len() != count * 76
        || phma.payload.len() != count * 48
        || mate.full.start < masi.full.start
        || phma.full.start < masi.full.start
    {
        bail!("Noncanonical material records");
    }
    let (expected_mate, expected_phma) = match version.u32() {
        1072 => {
            if d.materials.is_some() || !matr.is_empty() {
                bail!("Mixed legacy material representation");
            }
            // Re-read into an owned value: upstream legacy row types are not Clone.
            let mut owned = f.read_gamedata()?;
            let target = owned
                .materials_old
                .pop()
                .context("Missing legacy target row")?;
            let target_physics = owned
                .materials_physics_old
                .as_mut()
                .context("Missing physics rows")?
                .pop()
                .context("Missing target physics row")?;
            let mut t = GameData::default();
            t.materials_size = 1;
            t.materials_old = vec![target];
            t.materials_physics_old = Some(vec![target_physics]);
            t.materials = None;
            let bytes = write_all_gamedata_records(&t, &version);
            let l = records::records(&bytes)?;
            (
                bytes[records::unique(&l, b"MATE")?
                    .context("Generated MATE missing")?
                    .payload
                    .clone()]
                .to_vec(),
                bytes[records::unique(&l, b"PHMA")?
                    .context("Generated PHMA missing")?
                    .payload
                    .clone()]
                .to_vec(),
            )
        }
        1080 => {
            let modern = modern_material::checked_catalog(&d)?;
            if matr.len() != count || matr.iter().any(|r| r.full.start < masi.full.start) {
                bail!("Incomplete modern rows");
            }
            let spec = modern_material::discover(&modern[index])
                .context("Modern material not losslessly representable")?;
            let rows = modern_material::rows(&spec, &version)?;
            if raw[matr[index].full.clone()] != rows.matr {
                bail!("Noncanonical modern target row");
            }
            (rows.mate, rows.phma)
        }
        _ => bail!("Unsupported material format"),
    };
    if raw[mate.payload.start + index * 76..mate.payload.end] != expected_mate
        || raw[phma.payload.start + index * 48..phma.payload.end] != expected_phma
    {
        bail!("Noncanonical target compatibility rows");
    }
    let mut out = Vec::with_capacity(raw.len());
    for r in &list {
        match &r.tag {
            b"MASI" => out.extend(records::sized(
                b"MASI",
                &(d.materials_size - 1).to_le_bytes(),
            )?),
            b"MATE" if count > 1 => out.extend(records::sized(
                b"MATE",
                &raw[r.payload.start..r.payload.end - 76],
            )?),
            b"PHMA" if count > 1 => out.extend(records::sized(
                b"PHMA",
                &raw[r.payload.start..r.payload.end - 48],
            )?),
            b"MATE" | b"PHMA" => {}
            b"MATR" if matr.last().is_some_and(|last| last.full == r.full) => {}
            _ => out.extend_from_slice(&raw[r.full.clone()]),
        }
    }
    Ok(out)
}
struct Delta {
    data: Vec<u8>,
    slot: Option<PathBuf>,
    count: u32,
    version: u32,
    streams: apply_plan::Streams,
}
fn delta(path: &Path, e: &Edit) -> Result<Delta> {
    if !valid_name(&e.expected_name) {
        bail!("Invalid catalog entry name");
    }
    let mut f = vpx::open(path)?;
    let version = f.read_version()?.u32();
    let d = f.read_gamedata()?;
    if !matches!(version, 1072 | 1080)
        || d.locked.unwrap_or(0) & 1 != 0
        || !d.code.string.trim().is_empty()
    {
        bail!("Catalog removal requires supported format, unlocked table and empty script");
    }
    let items = f.read_gameitems()?;
    if items.len() != d.gameitems_size as usize
        || items.len() > 10000
        || items
            .iter()
            .any(|i| matches!(i, GameItemEnum::Generic(_, _)))
    {
        bail!("Catalog removal requires a complete known item catalog");
    }
    let (raw, streams) = apply_plan::snapshot(path)?;
    let (data, slot, count) = match e.kind {
        Kind::Material => (
            material_patch(path, &raw, &e.expected_name, e.index)?,
            None,
            d.materials_size,
        ),
        Kind::Collection => {
            let all = f.read_collections()?;
            let count = d.collections_size;
            if count == 0
                || count > 10000
                || all.len() != count as usize
                || e.index != all.len() - 1
            {
                bail!("Only the final canonical collection can be removed");
            }
            let mut names = HashSet::new();
            if all
                .iter()
                .any(|c| !names.insert(c.name.to_ascii_lowercase()))
                || all[e.index].name != e.expected_name
                || items
                    .iter()
                    .any(|i| i.name().eq_ignore_ascii_case(&e.expected_name))
            {
                bail!("Ambiguous collection identity");
            }
            let c = &all[e.index];
            for n in &c.items {
                let mut m = items.iter().filter(|i| i.name().eq_ignore_ascii_case(n));
                let item = m.next().context("Missing collection member")?;
                if m.next().is_some() || item.name() != n || item.is_locked() != Some(false) {
                    bail!("Ambiguous or locked member");
                }
            }
            let spec = collection_edit::Spec {
                name: c.name.clone(),
                items: c.items.clone(),
                fire_events: c.fire_events,
                stop_single_events: c.stop_single_events,
                group_elements: c.group_elements,
            };
            let slot = collection_edit::stream_path(e.index);
            let prefix = PathBuf::from(std::path::MAIN_SEPARATOR_STR).join("GameStg");
            let slots = streams
                .keys()
                .filter(|p| {
                    p.parent() == Some(prefix.as_path())
                        && p.file_name()
                            .and_then(|v| v.to_str())
                            .is_some_and(|n| n.to_ascii_lowercase().starts_with("collection"))
                })
                .count();
            if slots != all.len()
                || (0..all.len()).any(|i| !streams.contains_key(&collection_edit::stream_path(i)))
            {
                bail!("Noncanonical collection slots");
            }
            let canonical = collection_edit::generate(&spec)?;
            if apply_asset::read_stream(path, &slot)? != canonical {
                bail!("Noncanonical collection record");
            }
            (
                table_plan::patch_u32(&raw, b"SCOL", count, count - 1)?,
                Some(slot),
                count,
            )
        }
    };
    // Remove the target row/stream from the scan first. Any remaining
    // narrow or UTF-16 occurrence blocks removal, even a benign substring.
    if asset_remove::contains_name(&data, &e.expected_name) {
        bail!("Catalog name occurs in retained GameData");
    }
    for (p, (size, _)) in &streams {
        if slot.as_ref() == Some(p) {
            continue;
        }
        if *size > 128 * 1024 * 1024 {
            bail!("Dependency scan stream over limit");
        }
        if asset_remove::contains_name(&apply_asset::read_stream(path, p)?, &e.expected_name) {
            bail!("Catalog name occurs in a retained stream");
        }
    }
    Ok(Delta {
        data,
        slot,
        count,
        version,
        streams,
    })
}
pub fn plan(path: &Path, relative: &str, e: &Edit) -> Result<Plan> {
    let source = change_plan::fingerprint(path)?;
    if source.sha256 != e.expected_source_sha256 {
        bail!("Source fingerprint mismatch");
    }
    let d = delta(path, e)?;
    let (raw, _) = apply_plan::snapshot(path)?;
    let removed = d
        .slot
        .as_ref()
        .map(|slot| d.streams.get(slot).context("Removed stream missing"))
        .transpose()?;
    let mut p = Plan {
        schema_version: 1,
        operation: "preview_catalog_remove_tail".into(),
        plan_id: String::new(),
        source_path: relative.into(),
        source,
        kind: e.kind,
        index: e.index,
        entry_name: e.expected_name.clone(),
        version: d.version,
        original_count: d.count,
        original_gamedata_sha256: change_plan::sha(&raw),
        proposed_gamedata_sha256: change_plan::sha(&d.data),
        removed_stream_sha256: removed.map(|(_, h)| h.clone()),
        removed_stream_bytes: removed.map(|(n, _)| *n),
        dependency_policy: "empty_script_known_items_canonical_tail_no_retained_name_occurrence"
            .into(),
        apply_enabled: false,
    };
    if change_plan::fingerprint(path)? != p.source {
        bail!("Source changed during planning");
    }
    let mut bytes = b"vpx-mcp-catalog-remove-v1\0".to_vec();
    bytes.extend(serde_json::to_vec(&p)?);
    p.plan_id = change_plan::sha(&bytes);
    Ok(p)
}
fn edit(p: &Plan) -> Edit {
    Edit {
        expected_source_sha256: p.source.sha256.clone(),
        kind: p.kind,
        index: p.index,
        expected_name: p.entry_name.clone(),
    }
}
pub fn validate_plan(path: &Path, relative: &str, p: &Plan) -> Result<PlanValidation> {
    let q = plan(path, relative, &edit(p))?;
    if &q != p {
        bail!("Catalog removal plan differs from recomputed preview");
    }
    Ok(PlanValidation {
        schema_version: 1,
        plan_id: q.plan_id,
        source: q.source,
        status: "matches_current_source_preview_only".into(),
        apply_enabled: false,
    })
}
pub(crate) fn matches_plan(path: &Path, p: &Plan) -> Result<bool> {
    let mut f = vpx::open(path)?;
    let d = f.read_gamedata()?;
    let (raw, streams) = apply_plan::snapshot(path)?;
    if f.read_version()?.u32() != p.version || change_plan::sha(&raw) != p.proposed_gamedata_sha256
    {
        return Ok(false);
    }
    let Some(count) = p.original_count.checked_sub(1) else {
        return Ok(false);
    };
    Ok(match p.kind {
        Kind::Material => {
            d.materials_size == count
                && d.materials_old.len() == count as usize
                && d.materials_physics_old.as_ref().map_or(0, Vec::len) == count as usize
                && (p.version == 1072 || d.materials.as_ref().map_or(0, Vec::len) == count as usize)
                && !d
                    .materials_old
                    .iter()
                    .any(|m| m.name.eq_ignore_ascii_case(&p.entry_name))
        }
        Kind::Collection => {
            let all = f.read_collections()?;
            d.collections_size == count
                && all.len() == count as usize
                && !all
                    .iter()
                    .any(|c| c.name.eq_ignore_ascii_case(&p.entry_name))
                && !streams.contains_key(&collection_edit::stream_path(p.index))
        }
    })
}
/// Private-stage only, shared by standalone and ordered publication.
pub(crate) fn apply_stage(path: &Path, p: &Plan) -> Result<()> {
    validate_plan(path, &p.source_path, p)?;
    apply_plan::require_mac(path)?;
    let d = delta(path, &edit(p))?;
    let (raw, _) = apply_plan::snapshot(path)?;
    if change_plan::sha(&raw) != p.original_gamedata_sha256
        || change_plan::sha(&d.data) != p.proposed_gamedata_sha256
        || change_plan::fingerprint(path)? != p.source
    {
        bail!("Catalog removal stage differs from review");
    }
    let mut streams = d.streams;
    if let Some(slot) = &d.slot {
        let (size, hash) = streams.remove(slot).context("Removed stream missing")?;
        if Some(size) != p.removed_stream_bytes || Some(hash) != p.removed_stream_sha256 {
            bail!("Removed stream mismatch");
        }
    }
    {
        let mut c = cfb::open_rw(path)?;
        c.create_stream("/GameStg/GameData")?.write_all(&d.data)?;
        if let Some(slot) = &d.slot {
            c.remove_stream(slot)?;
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
    if after != d.data || actual != streams || !matches_plan(path, p)? {
        bail!("Unexpected catalog removal side effects");
    }
    let audit = structured_audit::audit(
        path,
        &AuditQuery {
            limit: Some(1),
            ..Default::default()
        },
    )?;
    if audit.script_parse_status == ScriptParseStatus::ParserErrorReported {
        bail!("Staged parser error");
    }
    std::fs::OpenOptions::new()
        .write(true)
        .open(path)?
        .sync_all()?;
    Ok(())
}
pub(crate) fn apply(
    source_root: &Path,
    output_root: &Path,
    name: &str,
    p: &Plan,
    before_publish: impl FnOnce(&Fingerprint) -> Result<()>,
) -> Result<serde_json::Value> {
    let source = Workspace::new(source_root)?.resolve(&p.source_path)?;
    let root = apply_plan::output_directory(source_root, output_root)?;
    let target = apply_plan::output_path(&root, name)?;
    validate_plan(&source, &p.source_path, p)?;
    let mut stage = tempfile::Builder::new()
        .prefix(".vpx-mcp-stage-")
        .suffix(".vpx")
        .tempfile_in(&root)?;
    {
        let mut input = File::open(&source)?;
        io::copy(&mut input, stage.as_file_mut())?;
        stage.as_file_mut().flush()?;
    }
    apply_stage(stage.path(), p)?;
    let output = change_plan::fingerprint(stage.path())?;
    if change_plan::fingerprint(&source)? != p.source {
        bail!("Source changed before publication");
    }
    before_publish(&output)?;
    stage
        .persist_noclobber(&target)
        .map_err(|e| e.error)
        .context("Cannot publish without overwrite")?;
    Ok(
        serde_json::json!({"schema_version":1,"operation":"catalog_remove_tail","plan_id":p.plan_id,
        "output_name":name,"source":p.source,"output":output,"kind":p.kind,"entry_name":p.entry_name,
        "removed_index":p.index,"new_count":p.original_count-1,"mac_verified":true,"source_unchanged":true,"runtime_tested":false}),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remove_tail_material_and_collection_without_rewriting_other_streams() -> Result<()> {
        let src = tempfile::tempdir()?;
        let a = tempfile::tempdir()?;
        let b = tempfile::tempdir()?;
        let c = tempfile::tempdir()?;
        let d = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let before = change_plan::fingerprint(&path)?;
        let m = crate::material_create::plan(
            &path,
            "source.vpx",
            &crate::material_create::Edit {
                expected_source_sha256: before.sha256.clone(),
                material: crate::material_create::MaterialSpec {
                    name: "UniqueMatForRemoval".into(),
                    base_rgb: 0x123456,
                    is_metal: false,
                    shininess: 0.5,
                    friction: 0.3,
                    elasticity: 0.5,
                },
            },
        )?;
        crate::material_create::apply(src.path(), a.path(), "mat.vpx", &m, |_| Ok(()))?;
        let mat = a.path().join("mat.vpx");
        let p = plan(
            &mat,
            "mat.vpx",
            &Edit {
                expected_source_sha256: change_plan::fingerprint(&mat)?.sha256,
                kind: Kind::Material,
                index: 0,
                expected_name: "UniqueMatForRemoval".into(),
            },
        )?;
        apply(a.path(), b.path(), "removed.vpx", &p, |_| Ok(()))?;
        let removed = b.path().join("removed.vpx");
        assert!(matches_plan(&removed, &p)?);
        let coll = collection_edit::plan(
            &removed,
            "removed.vpx",
            &collection_edit::Edit {
                expected_source_sha256: change_plan::fingerprint(&removed)?.sha256,
                expected_collection: None,
                collection: collection_edit::Spec {
                    name: "UniqueCollectionForRemoval".into(),
                    items: vec![],
                    fire_events: false,
                    stop_single_events: false,
                    group_elements: false,
                },
            },
        )?;
        collection_edit::apply(b.path(), c.path(), "coll.vpx", &coll, |_| Ok(()))?;
        let path2 = c.path().join("coll.vpx");
        let q = plan(
            &path2,
            "coll.vpx",
            &Edit {
                expected_source_sha256: change_plan::fingerprint(&path2)?.sha256,
                kind: Kind::Collection,
                index: 0,
                expected_name: "UniqueCollectionForRemoval".into(),
            },
        )?;
        apply(c.path(), d.path(), "final.vpx", &q, |_| Ok(()))?;
        assert!(matches_plan(&d.path().join("final.vpx"), &q)?);
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }
}
