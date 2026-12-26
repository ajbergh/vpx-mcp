//! Append one generated item stream and increment the exact stored item count.
use crate::{
    apply_plan, apply_property,
    change_plan::{self, Fingerprint},
    item_create::{self, Kind, Plan},
    structured_audit::{self, AuditQuery, Counts, ScriptParseStatus},
    table_plan,
    workspace::Workspace,
};
use anyhow::{Context, Result, bail};
use serde::Serialize;
use std::{
    fs::File,
    io::{self, Write},
    path::Path,
};
use vpin::vpx;

#[derive(Debug, Serialize)]
pub struct Receipt {
    pub schema_version: u32,
    pub operation: String,
    pub plan_id: String,
    pub output_name: String,
    pub source: Fingerprint,
    pub output: Fingerprint,
    pub kind: Kind,
    pub item_name: String,
    pub new_index: usize,
    pub new_item_count: u32,
    pub new_stream_sha256: String,
    pub unchanged_other_streams: usize,
    pub script_unchanged: bool,
    pub source_unchanged: bool,
    pub mac_verified: bool,
    pub script_parse_status: ScriptParseStatus,
    pub audit_counts: Counts,
    pub runtime_tested: bool,
}
pub(crate) fn matches_plan(path: &Path, p: &Plan) -> Result<bool> {
    matches_at(path, p, p.new_index, p.original_item_count + 1)
}
pub(crate) fn matches_at(path: &Path, p: &Plan, index: usize, final_count: u32) -> Result<bool> {
    let mut f = vpx::open(path)?;
    if f.read_version()?.u32() != p.version || f.read_gamedata()?.gameitems_size != final_count {
        return Ok(false);
    }
    let items = f.read_gameitems()?;
    if items.len() != final_count as usize
        || items
            .iter()
            .filter(|i| i.name().eq_ignore_ascii_case(&p.item_name))
            .count()
            != 1
    {
        return Ok(false);
    }
    let item = items.get(index).context("Appended slot missing")?;
    let raw = apply_property::read_item_at(path, index)?;
    let typed = if let Some(shape) = &p.geometry {
        shape.kind() == p.kind && shape.matches(item, &p.item_name)
    } else {
        item_create::matches_item(item, p.kind, &p.item_name, p.x, p.y)
    };
    Ok(typed
        && item.type_name() == p.item_type
        && raw.len() == p.new_stream_bytes
        && change_plan::sha(&raw) == p.new_stream_sha256)
}
pub(crate) fn apply(
    source_root: &Path,
    output_root: &Path,
    name: &str,
    p: &Plan,
    before_publish: impl FnOnce(&Fingerprint) -> Result<()>,
) -> Result<Receipt> {
    let source = Workspace::new(source_root)?.resolve(&p.source_path)?;
    let root = apply_plan::output_directory(source_root, output_root)?;
    let target = apply_plan::output_path(&root, name)?;
    item_create::validate_plan(&source, &p.source_path, p)?;
    apply_plan::require_mac(&source)?;
    let (version, kind, raw_item) = item_create::generate_for_plan(&source, p)?;
    if version != p.version
        || kind != p.item_type
        || raw_item.len() != p.new_stream_bytes
        || change_plan::sha(&raw_item) != p.new_stream_sha256
    {
        bail!("Generated item differs from reviewed plan");
    }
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
        bail!("Staging copy differs from reviewed source");
    }
    let (raw, streams) = apply_plan::snapshot(stage.path())?;
    let expected = table_plan::patch_u32(
        &raw,
        b"SEDT",
        p.original_item_count,
        p.original_item_count + 1,
    )?;
    let path = item_create::item_path(p.new_index);
    if streams.contains_key(&path) {
        bail!("New item stream already exists");
    }
    let original_script = vpx::open(stage.path())?.read_gamedata()?.code.string;
    {
        let mut compound = cfb::open_rw(stage.path())?;
        compound
            .create_stream("/GameStg/GameData")?
            .write_all(&expected)?;
        compound.create_new_stream(&path)?.write_all(&raw_item)?;
        compound.flush()?;
    }
    let mac = vpx::open(stage.path())?.compute_mac()?;
    {
        let mut compound = cfb::open_rw(stage.path())?;
        compound.create_stream("/GameStg/MAC")?.write_all(&mac)?;
        compound.flush()?;
    }
    apply_plan::require_mac(stage.path())?;
    let (after, mut after_streams) = apply_plan::snapshot(stage.path())?;
    if after_streams.remove(&path) != Some((raw_item.len() as u64, change_plan::sha(&raw_item)))
        || after != expected
        || after_streams != streams
        || apply_property::read_item_at(stage.path(), p.new_index)? != raw_item
    {
        bail!("Unexpected source stream change during append");
    }
    if !matches_plan(stage.path(), p)?
        || vpx::open(stage.path())?.read_gamedata()?.code.string != original_script
    {
        bail!("Appended item or script readback mismatch");
    }
    let audit = structured_audit::audit(
        stage.path(),
        &AuditQuery {
            limit: Some(1),
            ..Default::default()
        },
    )?;
    if audit.script_parse_status == ScriptParseStatus::ParserErrorReported {
        bail!("Staged script parser error");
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
        .context("Cannot publish item append without overwrite")?;
    Ok(Receipt {
        schema_version: 1,
        operation: if p.duplicate_origin.is_some() {
            "item_duplicate".into()
        } else if p.geometry.is_some() {
            "geometry_append".into()
        } else {
            "item_append".into()
        },
        plan_id: p.plan_id.clone(),
        output_name: name.into(),
        source: p.source.clone(),
        output,
        kind: p.kind,
        item_name: p.item_name.clone(),
        new_index: p.new_index,
        new_item_count: p.original_item_count + 1,
        new_stream_sha256: p.new_stream_sha256.clone(),
        unchanged_other_streams: streams.len(),
        script_unchanged: true,
        source_unchanged: true,
        mac_verified: true,
        script_parse_status: audit.script_parse_status,
        audit_counts: audit.total_counts,
        runtime_tested: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn geometry_publication_preserves_source_and_rejects_tampering() -> Result<()> {
        use crate::geometry::{Edit, Point, Shape};
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let before = change_plan::fingerprint(&path)?;
        let e = Edit {
            expected_source_sha256: before.sha256.clone(),
            name: "Boundary".into(),
            geometry: Shape::Wall {
                points: vec![
                    Point { x: 100.0, y: 100.0 },
                    Point { x: 200.0, y: 100.0 },
                    Point { x: 200.0, y: 200.0 },
                ],
                height_bottom: 0.0,
                height_top: 50.0,
                collidable: true,
            },
        };
        let p = item_create::plan_geometry(&path, "source.vpx", &e)?;
        let mut bad = p.clone();
        bad.x += 1.0;
        assert!(item_create::validate_plan(&path, "source.vpx", &bad).is_err());
        let r = apply(src.path(), out.path(), "wall.vpx", &p, |_| Ok(()))?;
        assert_eq!(r.operation, "geometry_append");
        assert!(matches_plan(&out.path().join("wall.vpx"), &p)?);
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }
    #[test]
    fn duplicate_publication_preserves_original_and_copies_strength() -> Result<()> {
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut t = vpx::read(&path)?;
        let mut f = vpx::gameitem::flipper::Flipper::default();
        f.name = "Original".into();
        f.strength = 2700.0;
        t.add_game_item(vpx::gameitem::GameItemEnum::Flipper(f));
        vpx::write(&path, &t)?;
        let before = change_plan::fingerprint(&path)?;
        let original = apply_property::read_item_at(&path, 0)?;
        let p = item_create::plan_duplicate(
            &path,
            "source.vpx",
            &item_create::DuplicateEdit {
                expected_source_sha256: before.sha256.clone(),
                index: 0,
                expected_name: "Original".into(),
                name: "Copy".into(),
                x: 100.0,
                y: 200.0,
            },
        )?;
        let r = apply(src.path(), out.path(), "copy.vpx", &p, |_| Ok(()))?;
        let target = out.path().join("copy.vpx");
        assert_eq!(r.operation, "item_duplicate");
        assert!(matches_plan(&target, &p)?);
        assert_eq!(apply_property::read_item_at(&target, 0)?, original);
        let items = vpx::open(&target)?.read_gameitems()?;
        let vpx::gameitem::GameItemEnum::Flipper(copy) = &items[1] else {
            bail!("Wrong type")
        };
        assert_eq!(copy.strength, 2700.0);
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }

    #[test]
    fn append_preserves_existing_items_and_rejects_name_collision() -> Result<()> {
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        let mut existing = vpx::gameitem::flipper::Flipper::default();
        existing.name = "Existing".into();
        table.add_game_item(vpx::gameitem::GameItemEnum::Flipper(existing));
        table.set_script("Option Explicit\r\nConst Value = 1\r\n".into());
        vpx::write(&path, &table)?;
        let before = change_plan::fingerprint(&path)?;
        let original_item = apply_property::read_item_at(&path, 0)?;
        let mut e = item_create::Edit {
            expected_source_sha256: before.sha256.clone(),
            kind: Kind::Bumper,
            name: "existing".into(),
            x: 100.0,
            y: 200.0,
        };
        assert!(item_create::plan(&path, "source.vpx", &e).is_err());
        e.name = "NewBumper".into();
        let p = item_create::plan(&path, "source.vpx", &e)?;
        assert_eq!(p.new_index, 1);
        let r = apply(src.path(), out.path(), "new.vpx", &p, |_| Ok(()))?;
        let target = out.path().join("new.vpx");
        assert!(matches_plan(&target, &p)? && r.mac_verified && r.script_unchanged);
        assert_eq!(apply_property::read_item_at(&target, 0)?, original_item);
        assert_eq!(change_plan::fingerprint(&path)?, before);
        assert!(apply(src.path(), out.path(), "new.vpx", &p, |_| Ok(())).is_err());
        Ok(())
    }
}
