//! Conservative dependency-aware rename for an unreferenced canonical item.
//! A detected dependency blocks the operation; no cascade or script rewrite.
use crate::{
    apply_asset, apply_plan, apply_property, asset_remove,
    change_plan::{self, Fingerprint, PlanValidation},
    item_create, item_patch,
    structured_audit::{self, AuditQuery, ScriptParseStatus},
    workspace::Workspace,
};
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{self, Write},
    path::Path,
};
use vpin::vpx::{self, gameitem::GameItemEnum};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub expected_source_sha256: String,
    pub index: usize,
    pub expected_name: String,
    pub new_name: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub schema_version: u32,
    pub operation: String,
    pub plan_id: String,
    pub source_path: String,
    pub source: Fingerprint,
    pub index: usize,
    pub item_type: String,
    pub old_name: String,
    pub new_name: String,
    pub version: u32,
    pub original_stream_sha256: String,
    pub proposed_stream_sha256: String,
    pub proposed_stream_bytes: usize,
    pub dependency_policy: String,
    pub apply_enabled: bool,
}
fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 31
        && s.as_bytes()[0].is_ascii_alphabetic()
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}
fn occurs(raw: &[u8], e: &Edit) -> bool {
    asset_remove::contains_name(raw, &e.expected_name)
        || asset_remove::contains_name(raw, &e.new_name)
}
fn checked_patch(path: &Path, e: &Edit) -> Result<(Vec<u8>, Vec<u8>, String, u32)> {
    if !valid_name(&e.expected_name)
        || !valid_name(&e.new_name)
        || e.expected_name.eq_ignore_ascii_case(&e.new_name)
    {
        bail!("Rename requires two distinct script-friendly identifiers");
    }
    let mut f = vpx::open(path)?;
    let version = f.read_version()?.u32();
    let d = f.read_gamedata()?;
    if !matches!(version, 1072 | 1080)
        || d.locked.unwrap_or(0) & 1 != 0
        || !d.code.string.trim().is_empty()
    {
        bail!("Rename requires supported format, unlocked table and empty script");
    }
    let items = f.read_gameitems()?;
    if items.len() != d.gameitems_size as usize
        || items.len() > 10000
        || items
            .iter()
            .any(|i| matches!(i, GameItemEnum::Generic(_, _)))
    {
        bail!("Rename requires a complete known item catalog");
    }
    let item = items.get(e.index).context("Item index out of range")?;
    if item.name() != e.expected_name
        || item.is_locked() != Some(false)
        || items
            .iter()
            .filter(|i| i.name().eq_ignore_ascii_case(&e.expected_name))
            .count()
            != 1
        || items
            .iter()
            .any(|i| i.name().eq_ignore_ascii_case(&e.new_name))
    {
        bail!("Ambiguous, locked or colliding object identity");
    }
    if item.part_group_name().is_some_and(|n| !n.is_empty())
        || items.iter().any(|i| {
            i.part_group_name().is_some_and(|n| {
                n.eq_ignore_ascii_case(&e.expected_name) || n.eq_ignore_ascii_case(&e.new_name)
            })
        })
        || items.iter().any(|i| {
            crate::references::surface(i).is_some_and(|n| {
                n.eq_ignore_ascii_case(&e.expected_name) || n.eq_ignore_ascii_case(&e.new_name)
            })
        })
    {
        bail!("Group or named surface dependency blocks rename");
    }
    let collections = f.read_collections()?;
    if collections.len() != d.collections_size as usize
        || collections.iter().any(|c| {
            c.name.eq_ignore_ascii_case(&e.expected_name)
                || c.name.eq_ignore_ascii_case(&e.new_name)
                || c.items.iter().any(|n| {
                    n.eq_ignore_ascii_case(&e.expected_name) || n.eq_ignore_ascii_case(&e.new_name)
                })
        })
    {
        bail!("Collection dependency or namespace collision blocks rename");
    }
    let (data, streams) = apply_plan::snapshot(path)?;
    let slot = item_create::item_path(e.index);
    let prefix = std::path::PathBuf::from(std::path::MAIN_SEPARATOR_STR).join("GameStg");
    let slots = streams
        .keys()
        .filter(|p| {
            p.parent() == Some(prefix.as_path())
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.to_ascii_lowercase().starts_with("gameitem"))
        })
        .count();
    if slots != items.len()
        || (0..items.len()).any(|i| !streams.contains_key(&item_create::item_path(i)))
    {
        bail!("Noncanonical game-item slots");
    }
    if occurs(&data, e) {
        bail!("Old or new name occurs in GameData");
    }
    for (p, (size, _)) in &streams {
        if p == &slot {
            continue;
        }
        if *size > 128 * 1024 * 1024 {
            bail!("Dependency scan stream over limit");
        }
        if occurs(&apply_asset::read_stream(path, p)?, e) {
            bail!("Old or new name occurs in another stored stream");
        }
    }
    let raw = apply_property::read_item_at(path, e.index)?;
    item_patch::walk(&raw, |tag, r| {
        if &tag != b"NAME" && occurs(&raw[r], e) {
            bail!("Old or new name occurs in another target record");
        }
        Ok(())
    })?;
    let proposed = item_patch::wide_string(&raw, b"NAME", &e.expected_name, &e.new_name)?;
    let after = vpx::gameitem::read(&proposed)?;
    if after.name() != e.new_name
        || after.type_name() != item.type_name()
        || after.is_locked() != Some(false)
        || item_patch::wide_string(&proposed, b"NAME", &e.new_name, &e.expected_name)? != raw
    {
        bail!("Rename typed or reverse-byte verification failed");
    }
    Ok((raw, proposed, item.type_name(), version))
}
pub fn plan(path: &Path, relative: &str, e: &Edit) -> Result<Plan> {
    let source = change_plan::fingerprint(path)?;
    if source.sha256 != e.expected_source_sha256 {
        bail!("Source fingerprint mismatch");
    }
    let (raw, proposed, item_type, version) = checked_patch(path, e)?;
    let mut p = Plan {
        schema_version: 1,
        operation: "preview_unreferenced_item_rename".into(),
        plan_id: String::new(),
        source_path: relative.into(),
        source,
        index: e.index,
        item_type,
        old_name: e.expected_name.clone(),
        new_name: e.new_name.clone(),
        version,
        original_stream_sha256: change_plan::sha(&raw),
        proposed_stream_sha256: change_plan::sha(&proposed),
        proposed_stream_bytes: proposed.len(),
        dependency_policy:
            "empty_script_no_group_collection_surface_or_retained_old_new_name_occurrence".into(),
        apply_enabled: false,
    };
    if change_plan::fingerprint(path)? != p.source {
        bail!("Source changed during rename preview");
    }
    let mut bytes = b"vpx-mcp-unreferenced-rename-v1\0".to_vec();
    bytes.extend(serde_json::to_vec(&p)?);
    p.plan_id = change_plan::sha(&bytes);
    Ok(p)
}
fn edit(p: &Plan) -> Edit {
    Edit {
        expected_source_sha256: p.source.sha256.clone(),
        index: p.index,
        expected_name: p.old_name.clone(),
        new_name: p.new_name.clone(),
    }
}
pub fn validate_plan(path: &Path, relative: &str, p: &Plan) -> Result<PlanValidation> {
    let q = plan(path, relative, &edit(p))?;
    if &q != p {
        bail!("Rename manifest differs from recomputed preview");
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
    if f.read_version()?.u32() != p.version {
        return Ok(false);
    }
    let items = f.read_gameitems()?;
    let item = items.get(p.index).context("Missing renamed item")?;
    let raw = apply_property::read_item_at(path, p.index)?;
    Ok(item.name() == p.new_name
        && item.type_name() == p.item_type
        && item.is_locked() == Some(false)
        && items
            .iter()
            .filter(|i| i.name().eq_ignore_ascii_case(&p.new_name))
            .count()
            == 1
        && !items
            .iter()
            .any(|i| i.name().eq_ignore_ascii_case(&p.old_name))
        && raw.len() == p.proposed_stream_bytes
        && change_plan::sha(&raw) == p.proposed_stream_sha256)
}
pub(crate) fn apply_stage(path: &Path, p: &Plan) -> Result<()> {
    validate_plan(path, &p.source_path, p)?;
    apply_plan::require_mac(path)?;
    let (raw, proposed, _, _) = checked_patch(path, &edit(p))?;
    if change_plan::sha(&raw) != p.original_stream_sha256
        || change_plan::sha(&proposed) != p.proposed_stream_sha256
        || proposed.len() != p.proposed_stream_bytes
        || change_plan::fingerprint(path)? != p.source
    {
        bail!("Rename bytes differ from review");
    }
    let (data, mut streams) = apply_plan::snapshot(path)?;
    let slot = item_create::item_path(p.index);
    if streams.insert(
        slot.clone(),
        (proposed.len() as u64, p.proposed_stream_sha256.clone()),
    ) != Some((raw.len() as u64, p.original_stream_sha256.clone()))
    {
        bail!("Original stream mismatch");
    }
    {
        let mut c = cfb::open_rw(path)?;
        c.create_stream(&slot)?.write_all(&proposed)?;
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
    if after != data || actual != streams || !matches_plan(path, p)? {
        bail!("Unexpected rename side effects");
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
        serde_json::json!({"schema_version":1,"operation":"unreferenced_item_rename","plan_id":p.plan_id,
        "output_name":name,"source":p.source,"output":output,"index":p.index,"old_name":p.old_name,"new_name":p.new_name,
        "gamedata_unchanged":true,"mac_verified":true,"source_unchanged":true,"runtime_tested":false}),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rename_preserves_all_nonname_bytes_and_refuses_surface_dependency() -> Result<()> {
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut t = vpx::read(&path)?;
        let shape = crate::geometry::Shape::Wall {
            points: vec![
                crate::geometry::Point { x: 100., y: 100. },
                crate::geometry::Point { x: 200., y: 100. },
                crate::geometry::Point { x: 200., y: 200. },
            ],
            height_bottom: 0.,
            height_top: 50.,
            collidable: true,
        };
        t.add_game_item(shape.item("DeckOriginalUnique"));
        let mut flipper = vpx::gameitem::flipper::Flipper::default();
        flipper.name = "LeftFlipper".into();
        flipper.surface = "DeckOriginalUnique".into();
        t.add_game_item(GameItemEnum::Flipper(flipper.clone()));
        vpx::write(&path, &t)?;
        let mut e = Edit {
            expected_source_sha256: change_plan::fingerprint(&path)?.sha256,
            index: 0,
            expected_name: "DeckOriginalUnique".into(),
            new_name: "DeckRenamedUnique".into(),
        };
        assert!(plan(&path, "source.vpx", &e).is_err());
        vpx::new_minimal_vpx(&src.path().join("clear.vpx"))?;
        let clear = src.path().join("clear.vpx");
        let mut t = vpx::read(&clear)?;
        t.add_game_item(shape.item("DeckOriginalUnique"));
        flipper.surface.clear();
        t.add_game_item(GameItemEnum::Flipper(flipper));
        vpx::write(&path, &t)?;
        let before = change_plan::fingerprint(&path)?;
        e.expected_source_sha256 = before.sha256.clone();
        let p = plan(&path, "source.vpx", &e)?;
        apply(src.path(), out.path(), "result.vpx", &p, |_| Ok(()))?;
        let result = out.path().join("result.vpx");
        assert!(matches_plan(&result, &p)?);
        let raw = apply_property::read_item_at(&result, 0)?;
        assert_eq!(
            item_patch::wide_string(&raw, b"NAME", &e.new_name, &e.expected_name)?,
            apply_property::read_item_at(&path, 0)?
        );
        assert_eq!(
            apply_property::read_item_at(&result, 1)?,
            apply_property::read_item_at(&path, 1)?
        );
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }
}
