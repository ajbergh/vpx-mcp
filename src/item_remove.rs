//! Conservative tail-only item removal. No reindexing or script rewriting.
use crate::{
    apply_plan, apply_property,
    change_plan::{self, Fingerprint, PlanValidation},
    item_create,
    structured_audit::{self, AuditQuery, ScriptParseStatus},
    table_plan,
    workspace::Workspace,
};
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{self, Write},
    path::{Path, PathBuf},
};
use vpin::vpx::{self, gameitem::GameItemEnum};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub expected_source_sha256: String,
    pub index: usize,
    pub expected_name: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub schema_version: u32,
    pub plan_id: String,
    pub operation: String,
    pub source_path: String,
    pub source: Fingerprint,
    pub index: usize,
    pub item_name: String,
    pub item_type: String,
    pub original_item_count: u32,
    pub removed_stream_sha256: String,
    pub removed_stream_bytes: usize,
    pub dependency_policy: String,
    pub apply_enabled: bool,
}
pub fn plan(path: &Path, relative: &str, e: &Edit) -> Result<Plan> {
    let source = change_plan::fingerprint(path)?;
    if source.sha256 != e.expected_source_sha256 {
        bail!("Source fingerprint mismatch");
    }
    if e.expected_name.is_empty() || e.expected_name.len() > 256 || e.expected_name.contains('\0') {
        bail!("Invalid expected name");
    }
    let mut f = vpx::open(path)?;
    let d = f.read_gamedata()?;
    if d.locked.unwrap_or(0) & 1 != 0 {
        bail!("Table editor-locked");
    }
    let items = f.read_gameitems()?;
    if items.len() != d.gameitems_size as usize
        || items.is_empty()
        || items.len() > 10000
        || e.index != items.len() - 1
    {
        bail!("Only the final canonical game-item slot can be removed");
    }
    let item = items.get(e.index).context("Item missing")?;
    if item.name() != e.expected_name
        || items
            .iter()
            .filter(|i| i.name().eq_ignore_ascii_case(item.name()))
            .count()
            != 1
        || item.is_locked() != Some(false)
    {
        bail!("Item identity ambiguous or locked");
    }
    if !matches!(
        item,
        GameItemEnum::Flipper(_)
            | GameItemEnum::Bumper(_)
            | GameItemEnum::Kicker(_)
            | GameItemEnum::Light(_)
            | GameItemEnum::Plunger(_)
            | GameItemEnum::Spinner(_)
            | GameItemEnum::Gate(_)
            | GameItemEnum::Primitive(_)
            | GameItemEnum::Ramp(_)
            | GameItemEnum::Rubber(_)
            | GameItemEnum::Trigger(_)
            | GameItemEnum::Wall(_)
            | GameItemEnum::Flasher(_)
            | GameItemEnum::HitTarget(_)
            | GameItemEnum::Timer(_)
            | GameItemEnum::Decal(_)
            | GameItemEnum::TextBox(_)
    ) {
        bail!("Item type outside initial removal policy");
    }
    if item.part_group_name().is_some_and(|n| !n.is_empty()) {
        bail!("Grouped item removal unsupported");
    }
    // An empty/whitespace script is required, rather than claiming dynamic
    // VBScript references can be proven absent. Also reject collection membership
    // and same-name collections, and any item group-name reference.
    if !d.code.string.trim().is_empty() {
        bail!("Initial removal policy requires an empty table script");
    }
    if f.read_collections()?.iter().any(|c| {
        c.name.eq_ignore_ascii_case(item.name())
            || c.items.iter().any(|n| n.eq_ignore_ascii_case(item.name()))
    }) {
        bail!("Collection dependency blocks removal");
    }
    if items.iter().any(|i| {
        i.part_group_name()
            .is_some_and(|n| n.eq_ignore_ascii_case(item.name()))
    }) {
        bail!("Stored group dependency blocks removal");
    }
    if items.iter().enumerate().any(|(index, i)| {
        index != e.index
            && crate::references::surface(i).is_some_and(|n| n.eq_ignore_ascii_case(item.name()))
    }) {
        bail!("Stored surface reference blocks removal");
    }
    let (raw, streams) = apply_plan::snapshot(path)?;
    // Named surfaces can have dependencies not represented by the typed
    // catalog. For walls, require known item types and a conservative
    // supplementary name scan outside the target stream.
    if let GameItemEnum::Flasher(v) = item {
        if !crate::geometry::supported_flasher(v) {
            bail!("Unsupported flasher removal layout");
        }
    }
    if matches!(item, GameItemEnum::Wall(_) | GameItemEnum::Flasher(_)) {
        if !item.name().is_ascii()
            || items
                .iter()
                .any(|i| matches!(i, GameItemEnum::Generic(_, _)))
        {
            bail!("Wall removal requires ASCII identity and known item types");
        }
        if crate::asset_remove::contains_name(&raw, item.name()) {
            bail!("Wall name occurs in GameData");
        }
        let target = item_create::item_path(e.index);
        for (slot, (size, _)) in &streams {
            if slot == &target {
                continue;
            }
            if *size > 128 * 1024 * 1024 {
                bail!("Wall dependency scan stream exceeds policy");
            }
            if crate::asset_remove::contains_name(
                &crate::apply_asset::read_stream(path, slot)?,
                item.name(),
            ) {
                bail!("Wall name occurs in another stored stream");
            }
        }
    }
    let prefix = PathBuf::from(std::path::MAIN_SEPARATOR_STR).join("GameStg");
    let n = streams
        .keys()
        .filter(|p| {
            p.parent() == Some(prefix.as_path())
                && p.file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.to_ascii_lowercase().starts_with("gameitem"))
        })
        .count();
    if n != items.len()
        || (0..items.len()).any(|i| !streams.contains_key(&item_create::item_path(i)))
    {
        bail!("Noncanonical game-item slots");
    }
    table_plan::patch_u32(&raw, b"SEDT", d.gameitems_size, d.gameitems_size - 1)?;
    let removed = apply_property::read_item_at(path, e.index)?;
    let mut p = Plan {
        schema_version: 1,
        plan_id: String::new(),
        operation: "preview_item_remove_tail".into(),
        source_path: relative.into(),
        source,
        index: e.index,
        item_name: e.expected_name.clone(),
        item_type: item.type_name(),
        original_item_count: d.gameitems_size,
        removed_stream_sha256: change_plan::sha(&removed),
        removed_stream_bytes: removed.len(),
        dependency_policy: if matches!(item, GameItemEnum::Wall(_) | GameItemEnum::Flasher(_)) {
            "empty_script_known_items_no_surface_or_name_occurrence_tail_only"
        } else {
            "empty_script_no_collection_group_or_surface_reference_tail_only"
        }
        .into(),
        apply_enabled: false,
    };
    if change_plan::fingerprint(path)? != p.source {
        bail!("Source changed during planning");
    }
    let mut bytes = b"vpx-mcp-item-remove-v1\0".to_vec();
    bytes.extend(serde_json::to_vec(&p)?);
    p.plan_id = change_plan::sha(&bytes);
    Ok(p)
}
pub fn validate_plan(path: &Path, relative: &str, p: &Plan) -> Result<PlanValidation> {
    let rebuilt = plan(
        path,
        relative,
        &Edit {
            expected_source_sha256: p.source.sha256.clone(),
            index: p.index,
            expected_name: p.item_name.clone(),
        },
    )?;
    if &rebuilt != p {
        bail!("Removal manifest differs from recomputed preview");
    }
    Ok(PlanValidation {
        schema_version: 1,
        plan_id: rebuilt.plan_id,
        source: rebuilt.source,
        status: "matches_current_source_preview_only".into(),
        apply_enabled: false,
    })
}
pub(crate) fn matches_plan(path: &Path, p: &Plan) -> Result<bool> {
    let mut f = vpx::open(path)?;
    let d = f.read_gamedata()?;
    let items = f.read_gameitems()?;
    let (_, streams) = apply_plan::snapshot(path)?;
    Ok(
        d.gameitems_size.checked_add(1) == Some(p.original_item_count)
            && items.len() == p.index
            && !items
                .iter()
                .any(|i| i.name().eq_ignore_ascii_case(&p.item_name))
            && !streams.contains_key(&item_create::item_path(p.index)),
    )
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
    apply_plan::require_mac(&source)?;
    let mut stage = tempfile::Builder::new()
        .prefix(".vpx-mcp-stage-")
        .suffix(".vpx")
        .tempfile_in(&root)?;
    {
        let mut input = File::open(&source)?;
        io::copy(&mut input, stage.as_file_mut())?;
        stage.as_file_mut().flush()?;
    }
    if change_plan::fingerprint(stage.path())? != p.source {
        bail!("Staging source mismatch");
    }
    let (raw, mut streams) = apply_plan::snapshot(stage.path())?;
    let expected = table_plan::patch_u32(
        &raw,
        b"SEDT",
        p.original_item_count,
        p.original_item_count - 1,
    )?;
    let slot = item_create::item_path(p.index);
    if streams.remove(&slot)
        != Some((
            p.removed_stream_bytes as u64,
            p.removed_stream_sha256.clone(),
        ))
    {
        bail!("Removed stream fingerprint mismatch");
    }
    {
        let mut c = cfb::open_rw(stage.path())?;
        c.create_stream("/GameStg/GameData")?.write_all(&expected)?;
        c.remove_stream(&slot)?;
        c.flush()?;
    }
    let mac = vpx::open(stage.path())?.compute_mac()?;
    {
        let mut c = cfb::open_rw(stage.path())?;
        c.create_stream("/GameStg/MAC")?.write_all(&mac)?;
        c.flush()?;
    }
    apply_plan::require_mac(stage.path())?;
    let (after, after_streams) = apply_plan::snapshot(stage.path())?;
    if after != expected || after_streams != streams || !matches_plan(stage.path(), p)? {
        bail!("Unexpected removal side effects");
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
    stage.as_file().sync_all()?;
    let output = change_plan::fingerprint(stage.path())?;
    if change_plan::fingerprint(&source)? != p.source {
        bail!("Source changed before publication");
    }
    before_publish(&output)?;
    stage
        .persist_noclobber(&target)
        .map_err(|e| e.error)
        .context("Cannot publish removal without overwrite")?;
    Ok(
        serde_json::json!({"schema_version":1,"operation":"item_remove_tail","plan_id":p.plan_id,
        "output_name":name,"source":p.source,"output":output,"removed_index":p.index,"item_name":p.item_name,
        "new_item_count":p.original_item_count-1,"removed_stream_sha256":p.removed_stream_sha256,
        "unchanged_other_streams":streams.len(),"script_unchanged":true,"source_unchanged":true,"mac_verified":true,"runtime_tested":false}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use vpin::vpx::gameitem::flipper::Flipper;
    #[test]
    fn geometry_tail_removal_checks_wall_dependencies_and_supports_ramp() -> Result<()> {
        use crate::geometry::{Point, Shape};
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut t = vpx::read(&path)?;
        let pts = vec![
            Point { x: 100.0, y: 100.0 },
            Point { x: 200.0, y: 100.0 },
            Point { x: 200.0, y: 200.0 },
        ];
        let w = Shape::Wall {
            points: pts.clone(),
            height_bottom: 0.0,
            height_top: 50.0,
            collidable: true,
        };
        let mut f = vpin::vpx::gameitem::flipper::Flipper::default();
        f.name = "ExistingFlipper".into();
        f.surface = "WallOne".into();
        t.add_game_item(GameItemEnum::Flipper(f));
        t.add_game_item(w.item("WallOne"));
        vpx::write(&path, &t)?;
        let mut e = Edit {
            expected_source_sha256: change_plan::fingerprint(&path)?.sha256,
            index: 1,
            expected_name: "WallOne".into(),
        };
        let graph = crate::references::graph(
            &path,
            &crate::references::ReferenceQuery {
                target_name: Some("WallOne".into()),
                ..Default::default()
            },
        )?;
        assert!(
            graph
                .edges
                .iter()
                .any(|edge| edge.relation == "surface" && edge.source_name == "ExistingFlipper")
        );
        assert!(plan(&path, "source.vpx", &e).is_err());
        let mut clean = vpin::vpx::gameitem::flipper::Flipper::default();
        clean.name = "ExistingFlipper".into();
        // Rebuild a separate fixture so no old stream or metadata survives.
        let clean_dir = tempfile::tempdir()?;
        let clean_path = clean_dir.path().join("clean.vpx");
        vpx::new_minimal_vpx(&clean_path)?;
        let mut unreferenced = vpx::read(&clean_path)?;
        unreferenced.add_game_item(GameItemEnum::Flipper(clean));
        unreferenced.add_game_item(w.item("WallOne"));
        vpx::write(&clean_path, &unreferenced)?;
        let clean_before = change_plan::fingerprint(&clean_path)?;
        e.expected_source_sha256 = clean_before.sha256.clone();
        let wall_plan = plan(&clean_path, "clean.vpx", &e)?;
        apply(
            clean_dir.path(),
            out.path(),
            "wall_removed.vpx",
            &wall_plan,
            |_| Ok(()),
        )?;
        assert!(matches_plan(
            &out.path().join("wall_removed.vpx"),
            &wall_plan
        )?);
        assert_eq!(change_plan::fingerprint(&clean_path)?, clean_before);
        let ramp = Shape::Ramp {
            points: pts,
            height_bottom: 0.0,
            height_top: 50.0,
            width_bottom: 70.0,
            width_top: 50.0,
            left_wall_height: 20.0,
            right_wall_height: 20.0,
            smooth: false,
            collidable: true,
        };
        t.add_game_item(ramp.item("RampOne"));
        vpx::write(&path, &t)?;
        let before = change_plan::fingerprint(&path)?;
        e.expected_source_sha256 = before.sha256.clone();
        e.index = 2;
        e.expected_name = "RampOne".into();
        let p = plan(&path, "source.vpx", &e)?;
        apply(src.path(), out.path(), "removed.vpx", &p, |_| Ok(()))?;
        assert!(matches_plan(&out.path().join("removed.vpx"), &p)?);
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }
    #[test]
    fn tail_removal_preserves_previous_slot_and_blocks_script() -> Result<()> {
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        for name in ["First", "Last"] {
            let mut f = Flipper::default();
            f.name = name.into();
            table.add_game_item(GameItemEnum::Flipper(f));
        }
        table.set_script("".into());
        vpx::write(&path, &table)?;
        let before = change_plan::fingerprint(&path)?;
        let first = apply_property::read_item_at(&path, 0)?;
        let mut e = Edit {
            expected_source_sha256: before.sha256.clone(),
            index: 0,
            expected_name: "First".into(),
        };
        assert!(plan(&path, "source.vpx", &e).is_err());
        e.index = 1;
        e.expected_name = "Last".into();
        let p = plan(&path, "source.vpx", &e)?;
        assert_eq!(validate_plan(&path, "source.vpx", &p)?.plan_id, p.plan_id);
        apply(src.path(), out.path(), "removed.vpx", &p, |_| Ok(()))?;
        assert!(matches_plan(&out.path().join("removed.vpx"), &p)?);
        assert_eq!(
            apply_property::read_item_at(&out.path().join("removed.vpx"), 0)?,
            first
        );
        assert_eq!(change_plan::fingerprint(&path)?, before);
        table.set_script("Option Explicit".into());
        vpx::write(&path, &table)?;
        e.expected_source_sha256 = change_plan::fingerprint(&path)?.sha256;
        assert!(plan(&path, "source.vpx", &e).is_err());
        Ok(())
    }
}
