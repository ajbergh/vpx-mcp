//! Exact existing image/material reference replacement; never inserts absent tags.
use crate::{
    apply_plan, apply_property,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    PrimitiveImage,
    PrimitiveMaterial,
    FlipperImage,
    FlipperMaterial,
    FlipperRubberMaterial,
    KickerMaterial,
    BumperCapMaterial,
    WallTopImage,
    WallSideImage,
    WallTopMaterial,
    WallSideMaterial,
    WallSlingshotMaterial,
    RampImage,
    RampMaterial,
    RubberImage,
    RubberMaterial,
    WallPhysicsMaterial,
    RampPhysicsMaterial,
    RubberPhysicsMaterial,
    FlasherImageA,
    FlasherImageB,
    BumperSurface,
    DecalSurface,
    FlipperSurface,
    GateSurface,
    KickerSurface,
    LightSurface,
    PlungerSurface,
    SpinnerSurface,
    TriggerSurface,
    HitTargetImage,
    HitTargetMaterial,
    HitTargetPhysicsMaterial,
    DecalImage,
    DecalMaterial,
}
impl Field {
    fn tag(self) -> &'static [u8; 4] {
        match self {
            Self::PrimitiveImage
            | Self::FlipperImage
            | Self::WallTopImage
            | Self::RampImage
            | Self::RubberImage
            | Self::HitTargetImage
            | Self::DecalImage => b"IMAG",
            Self::FlipperRubberMaterial => b"RUMA",
            Self::FlasherImageA => b"IMAG",
            Self::FlasherImageB => b"IMAB",
            Self::BumperSurface
            | Self::DecalSurface
            | Self::FlipperSurface
            | Self::GateSurface
            | Self::KickerSurface
            | Self::LightSurface
            | Self::PlungerSurface
            | Self::SpinnerSurface
            | Self::TriggerSurface => b"SURF",
            Self::WallSideImage => b"SIMG",
            Self::WallTopMaterial => b"TOMA",
            Self::WallSideMaterial => b"SIMA",
            Self::WallSlingshotMaterial => b"SLMA",
            Self::WallPhysicsMaterial
            | Self::RampPhysicsMaterial
            | Self::RubberPhysicsMaterial
            | Self::HitTargetPhysicsMaterial => b"MAPH",
            _ => b"MATR",
        }
    }
    fn image(self) -> bool {
        matches!(
            self,
            Self::PrimitiveImage
                | Self::FlipperImage
                | Self::WallTopImage
                | Self::WallSideImage
                | Self::RampImage
                | Self::RubberImage
                | Self::FlasherImageA
                | Self::FlasherImageB
                | Self::HitTargetImage
                | Self::DecalImage
        )
    }
    fn surface(self) -> bool {
        matches!(
            self,
            Self::BumperSurface
                | Self::DecalSurface
                | Self::FlipperSurface
                | Self::GateSurface
                | Self::KickerSurface
                | Self::LightSurface
                | Self::PlungerSurface
                | Self::SpinnerSurface
                | Self::TriggerSurface
        )
    }
    fn physics(self) -> bool {
        matches!(
            self,
            Self::WallPhysicsMaterial
                | Self::RampPhysicsMaterial
                | Self::RubberPhysicsMaterial
                | Self::HitTargetPhysicsMaterial
        )
    }
    fn read(self, item: &GameItemEnum) -> Result<&str> {
        Ok(match (self, item) {
            (Self::PrimitiveImage, GameItemEnum::Primitive(v)) => &v.image,
            (Self::PrimitiveMaterial, GameItemEnum::Primitive(v)) => &v.material,
            (Self::FlipperImage, GameItemEnum::Flipper(v)) => v
                .image
                .as_deref()
                .context("Explicit flipper image absent")?,
            (Self::FlipperMaterial, GameItemEnum::Flipper(v)) => &v.material,
            (Self::FlipperRubberMaterial, GameItemEnum::Flipper(v)) => &v.rubber_material,
            (Self::KickerMaterial, GameItemEnum::Kicker(v)) => &v.material,
            (Self::BumperCapMaterial, GameItemEnum::Bumper(v)) => &v.cap_material,
            (Self::WallTopImage, GameItemEnum::Wall(v)) => &v.image,
            (Self::WallSideImage, GameItemEnum::Wall(v)) => &v.side_image,
            (Self::WallTopMaterial, GameItemEnum::Wall(v)) => &v.top_material,
            (Self::WallSideMaterial, GameItemEnum::Wall(v)) => &v.side_material,
            (Self::WallSlingshotMaterial, GameItemEnum::Wall(v)) => &v.slingshot_material,
            (Self::RampImage, GameItemEnum::Ramp(v)) => &v.image,
            (Self::RampMaterial, GameItemEnum::Ramp(v)) => &v.material,
            (Self::RubberImage, GameItemEnum::Rubber(v)) => &v.image,
            (Self::RubberMaterial, GameItemEnum::Rubber(v)) => &v.material,
            (Self::WallPhysicsMaterial, GameItemEnum::Wall(v)) => v
                .physics_material
                .as_deref()
                .context("Explicit physics material absent")?,
            (Self::RampPhysicsMaterial, GameItemEnum::Ramp(v)) => v
                .physics_material
                .as_deref()
                .context("Explicit physics material absent")?,
            (Self::RubberPhysicsMaterial, GameItemEnum::Rubber(v)) => v
                .physics_material
                .as_deref()
                .context("Explicit physics material absent")?,
            (Self::FlasherImageA, GameItemEnum::Flasher(v)) => &v.image_a,
            (Self::FlasherImageB, GameItemEnum::Flasher(v)) => &v.image_b,
            (Self::BumperSurface, GameItemEnum::Bumper(v)) => &v.surface,
            (Self::DecalSurface, GameItemEnum::Decal(v)) => &v.surface,
            (Self::FlipperSurface, GameItemEnum::Flipper(v)) => &v.surface,
            (Self::GateSurface, GameItemEnum::Gate(v)) => &v.surface,
            (Self::KickerSurface, GameItemEnum::Kicker(v)) => &v.surface,
            (Self::LightSurface, GameItemEnum::Light(v)) => &v.surface,
            (Self::PlungerSurface, GameItemEnum::Plunger(v)) => &v.surface,
            (Self::SpinnerSurface, GameItemEnum::Spinner(v)) => &v.surface,
            (Self::TriggerSurface, GameItemEnum::Trigger(v)) => &v.surface,
            (Self::HitTargetImage, GameItemEnum::HitTarget(v)) => &v.image,
            (Self::HitTargetMaterial, GameItemEnum::HitTarget(v)) => &v.material,
            (Self::HitTargetPhysicsMaterial, GameItemEnum::HitTarget(v)) => v
                .physics_material
                .as_deref()
                .context("Explicit physics material absent")?,
            (Self::DecalImage, GameItemEnum::Decal(v)) => &v.image,
            (Self::DecalMaterial, GameItemEnum::Decal(v)) => &v.material,
            _ => bail!("Reference field does not match object type"),
        })
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub expected_source_sha256: String,
    pub index: usize,
    pub expected_name: String,
    pub field: Field,
    pub expected_value: String,
    pub new_value: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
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
    pub field: Field,
    pub old_reference: String,
    pub new_reference: String,
    pub original_stream_sha256: String,
    pub proposed_stream_sha256: String,
    pub proposed_stream_bytes: usize,
    pub apply_enabled: bool,
}
pub(crate) fn patch(raw: &[u8], p: &Plan) -> Result<Vec<u8>> {
    let item = vpx::gameitem::read(raw)?;
    if item.name() != p.item_name
        || item.type_name() != p.item_type
        || item.is_locked() != Some(false)
        || p.field.read(&item)? != p.old_reference
    {
        bail!("Object identity or original reference changed");
    }
    let bytes = item_patch::narrow_string(raw, p.field.tag(), &p.old_reference, &p.new_reference)?;
    let item = vpx::gameitem::read(&bytes)?;
    if item.name() != p.item_name
        || item.type_name() != p.item_type
        || item.is_locked() != Some(false)
        || p.field.read(&item)? != p.new_reference
    {
        bail!("Reference typed readback mismatch");
    }
    Ok(bytes)
}
pub fn plan(path: &Path, relative: &str, e: &Edit) -> Result<Plan> {
    if e.expected_name.is_empty()
        || e.expected_name.len() > 256
        || e.expected_name.contains('\0')
        || (!e.field.surface() && e.new_value.is_empty())
        || e.expected_value == e.new_value
    {
        bail!(
            "Expected exact item name and a distinct reference; only surface references may be cleared"
        );
    }
    let source = change_plan::fingerprint(path)?;
    if source.sha256 != e.expected_source_sha256 {
        bail!("Source fingerprint mismatch");
    }
    let mut f = vpx::open(path)?;
    let d = f.read_gamedata()?;
    if d.locked.unwrap_or(0) & 1 != 0 {
        bail!("Table editor-locked");
    }
    let items = f.read_gameitems()?;
    let item = items.get(e.index).context("Item index out of range")?;
    if item.name() != e.expected_name
        || item.is_locked() != Some(false)
        || items
            .iter()
            .filter(|i| i.name().eq_ignore_ascii_case(&e.expected_name))
            .count()
            != 1
    {
        bail!("Object identity ambiguous or locked");
    }
    if e.field.read(item)? != e.expected_value {
        bail!("Stored reference differs from expected value");
    }
    if e.field.surface() {
        // Surface references are restricted to uniquely named, unlocked
        // wall objects; empty means return to the ordinary playfield.
        if !e.new_value.is_empty() {
            let candidates: Vec<_> = items
                .iter()
                .filter(|v| v.name().eq_ignore_ascii_case(&e.new_value))
                .collect();
            if candidates.len() != 1
                || candidates[0].name() != e.new_value
                || !matches!(candidates[0],GameItemEnum::Wall(v) if !v.drag_points.is_empty()&&v.height_top.is_finite())
                || candidates[0].is_locked() != Some(false)
            {
                bail!("Surface destination must identify one unlocked wall exactly");
            }
        }
    } else {
        let names: Vec<String> = if e.field.image() {
            f.read_images()?.into_iter().map(|i| i.name).collect()
        } else if let Some(modern) = &d.materials {
            modern.iter().map(|m| m.name.clone()).collect()
        } else if e.field.physics() {
            d.materials_physics_old
                .as_ref()
                .context("Legacy physics material catalog unavailable")?
                .iter()
                .map(|m| m.name.clone())
                .collect()
        } else {
            d.materials_old.iter().map(|m| m.name.clone()).collect()
        };
        if names
            .iter()
            .filter(|n| n.eq_ignore_ascii_case(&e.new_value))
            .count()
            != 1
            || !names.iter().any(|n| n == &e.new_value)
        {
            bail!("New reference must match one existing catalog entry exactly");
        }
    }
    let raw = apply_property::read_item_at(path, e.index)?;
    let mut p = Plan {
        schema_version: 1,
        plan_id: String::new(),
        operation: "preview_reference_assignment".into(),
        source_path: relative.into(),
        source,
        index: e.index,
        item_name: item.name().into(),
        item_type: item.type_name(),
        field: e.field,
        old_reference: e.expected_value.clone(),
        new_reference: e.new_value.clone(),
        original_stream_sha256: change_plan::sha(&raw),
        proposed_stream_sha256: String::new(),
        proposed_stream_bytes: 0,
        apply_enabled: false,
    };
    let proposed = patch(&raw, &p)?;
    p.proposed_stream_sha256 = change_plan::sha(&proposed);
    p.proposed_stream_bytes = proposed.len();
    if change_plan::fingerprint(path)? != p.source {
        bail!("Source changed during planning");
    }
    let mut bytes = b"vpx-mcp-reference-assignment-v1\0".to_vec();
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
            field: p.field,
            expected_value: p.old_reference.clone(),
            new_value: p.new_reference.clone(),
        },
    )?;
    if &rebuilt != p {
        bail!("Reference assignment differs from recomputed preview");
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
    let raw = apply_property::read_item_at(path, p.index)?;
    let item = vpx::gameitem::read(&raw)?;
    Ok(raw.len() == p.proposed_stream_bytes
        && change_plan::sha(&raw) == p.proposed_stream_sha256
        && item.name() == p.item_name
        && item.type_name() == p.item_type
        && p.field.read(&item)? == p.new_reference)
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
    let (data, mut streams) = apply_plan::snapshot(stage.path())?;
    let slot = item_create::item_path(p.index);
    let raw = apply_property::read_item_at(stage.path(), p.index)?;
    if streams.remove(&slot) != Some((raw.len() as u64, p.original_stream_sha256.clone()))
        || change_plan::sha(&raw) != p.original_stream_sha256
    {
        bail!("Original stream hash mismatch");
    }
    let expected = patch(&raw, p)?;
    if expected.len() != p.proposed_stream_bytes
        || change_plan::sha(&expected) != p.proposed_stream_sha256
    {
        bail!("Patched stream differs from reviewed manifest");
    }
    {
        let mut c = cfb::open_rw(stage.path())?;
        c.create_stream(&slot)?.write_all(&expected)?;
        c.flush()?;
    }
    let mac = vpx::open(stage.path())?.compute_mac()?;
    {
        let mut c = cfb::open_rw(stage.path())?;
        c.create_stream("/GameStg/MAC")?.write_all(&mac)?;
        c.flush()?;
    }
    apply_plan::require_mac(stage.path())?;
    let (after, mut after_streams) = apply_plan::snapshot(stage.path())?;
    if after_streams.remove(&slot)
        != Some((expected.len() as u64, p.proposed_stream_sha256.clone()))
        || after != data
        || after_streams != streams
        || !matches_plan(stage.path(), p)?
    {
        bail!("Unexpected reference assignment side effects");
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
        .context("Cannot publish without overwrite")?;
    Ok(
        serde_json::json!({"schema_version":1,"operation":"reference_assignment","plan_id":p.plan_id,
        "output_name":name,"source":p.source,"output":output,"index":p.index,"item_name":p.item_name,
        "field":p.field,"old_reference":p.old_reference,"new_reference":p.new_reference,
        "unchanged_other_streams":streams.len(),"gamedata_unchanged":true,"source_unchanged":true,
        "mac_verified":true,"runtime_tested":false}),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    use vpin::vpx::{gameitem::primitive::Primitive, image::ImageData, pinbinary::PinBinary};
    #[test]
    fn surface_assignment_and_clear_preserve_bytes_and_block_wall_removal() -> Result<()> {
        use crate::geometry::{Point, Shape};
        use vpin::vpx::gameitem::flipper::Flipper;
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut t = vpx::read(&path)?;
        let mut f = Flipper::default();
        f.name = "ElevatedFlipper".into();
        f.center.x = 150.0;
        f.center.y = 150.0;
        t.add_game_item(GameItemEnum::Flipper(f));
        t.add_game_item(
            Shape::Wall {
                points: vec![
                    Point { x: 100.0, y: 100.0 },
                    Point { x: 200.0, y: 100.0 },
                    Point { x: 200.0, y: 200.0 },
                ],
                height_bottom: 0.0,
                height_top: 50.0,
                collidable: true,
            }
            .item("UpperDeck"),
        );
        vpx::write(&path, &t)?;
        let before = change_plan::fingerprint(&path)?;
        let mut e = Edit {
            expected_source_sha256: before.sha256.clone(),
            index: 0,
            expected_name: "ElevatedFlipper".into(),
            field: Field::FlipperSurface,
            expected_value: "".into(),
            new_value: "UpperDeck".into(),
        };
        let p = plan(&path, "source.vpx", &e)?;
        let old = apply_property::read_item_at(&path, 0)?;
        let changed = patch(&old, &p)?;
        assert_eq!(
            item_patch::narrow_string(&changed, b"SURF", "UpperDeck", "")?,
            old
        );
        apply(src.path(), out.path(), "assigned.vpx", &p, |_| Ok(()))?;
        let assigned = out.path().join("assigned.vpx");
        assert!(matches_plan(&assigned, &p)?);
        let fp = change_plan::fingerprint(&assigned)?;
        assert!(
            crate::item_remove::plan(
                &assigned,
                "assigned.vpx",
                &crate::item_remove::Edit {
                    expected_source_sha256: fp.sha256.clone(),
                    index: 1,
                    expected_name: "UpperDeck".into()
                }
            )
            .is_err()
        );
        e.expected_source_sha256 = fp.sha256;
        e.expected_value = "UpperDeck".into();
        e.new_value = "".into();
        let q = plan(&assigned, "assigned.vpx", &e)?;
        assert_eq!(patch(&changed, &q)?, old);
        e.new_value = "ElevatedFlipper".into();
        assert!(plan(&assigned, "assigned.vpx", &e).is_err());
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }
    #[test]
    fn geometry_references_preserve_nested_points_and_other_bytes() -> Result<()> {
        use crate::geometry::{Point, Shape};
        use vpin::vpx::material::{SaveMaterial, SavePhysicsMaterial};
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut t = vpx::read(&path)?;
        t.gamedata.materials_size = 1;
        t.gamedata.materials_old = vec![SaveMaterial {
            name: "Surface".into(),
            ..Default::default()
        }];
        t.gamedata.materials_physics_old = Some(vec![SavePhysicsMaterial {
            name: "Physics".into(),
            ..Default::default()
        }]);
        let pts = vec![
            Point { x: 100.0, y: 100.0 },
            Point { x: 200.0, y: 100.0 },
            Point { x: 200.0, y: 200.0 },
        ];
        let shapes = [
            Shape::Wall {
                points: pts.clone(),
                height_bottom: 0.0,
                height_top: 50.0,
                collidable: true,
            },
            Shape::Ramp {
                points: pts.clone(),
                height_bottom: 0.0,
                height_top: 50.0,
                width_bottom: 80.0,
                width_top: 60.0,
                left_wall_height: 20.0,
                right_wall_height: 20.0,
                smooth: true,
                collidable: true,
            },
            Shape::Rubber {
                points: pts,
                height: 25.0,
                thickness: 8,
                smooth: true,
                collidable: true,
            },
        ];
        for (i, s) in shapes.iter().enumerate() {
            let mut item = s.item(&format!("Geometry{i}"));
            match &mut item {
                GameItemEnum::Wall(v) => v.physics_material = Some(String::new()),
                GameItemEnum::Ramp(v) => v.physics_material = Some(String::new()),
                GameItemEnum::Rubber(v) => v.physics_material = Some(String::new()),
                _ => bail!("Wrong type"),
            }
            t.add_game_item(item);
        }
        vpx::write(&path, &t)?;
        let before = change_plan::fingerprint(&path)?;
        for (index, field, dest) in [
            (0, Field::WallTopMaterial, "Surface"),
            (0, Field::WallSideMaterial, "Surface"),
            (0, Field::WallSlingshotMaterial, "Surface"),
            (1, Field::RampMaterial, "Surface"),
            (2, Field::RubberMaterial, "Surface"),
            (0, Field::WallPhysicsMaterial, "Physics"),
            (1, Field::RampPhysicsMaterial, "Physics"),
            (2, Field::RubberPhysicsMaterial, "Physics"),
        ] {
            let raw = apply_property::read_item_at(&path, index)?;
            let item = vpx::gameitem::read(&raw)?;
            let e = Edit {
                expected_source_sha256: before.sha256.clone(),
                index,
                expected_name: format!("Geometry{index}"),
                field,
                expected_value: field.read(&item)?.into(),
                new_value: dest.into(),
            };
            let p = plan(&path, "source.vpx", &e)?;
            let changed = patch(&raw, &p)?;
            assert!(shapes[index].matches(&vpx::gameitem::read(&changed)?, &e.expected_name));
            assert_eq!(
                item_patch::narrow_string(&changed, field.tag(), dest, &e.expected_value)?,
                raw
            );
        }
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }
    #[test]
    fn material_assignments_cover_supported_fields_and_refuse_ambiguous_catalog() -> Result<()> {
        use vpin::vpx::{
            gameitem::{bumper::Bumper, flipper::Flipper, kicker::Kicker},
            material::Material,
        };
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut t = vpx::read(&path)?;
        let mut material = Material::default();
        material.name = "NewMaterial".into();
        t.gamedata.materials = Some(vec![material]);
        let mut primitive = Primitive::default();
        primitive.name = "PrimitiveObject".into();
        let mut flipper = Flipper::default();
        flipper.name = "FlipperObject".into();
        let mut kicker = Kicker::default();
        kicker.name = "KickerObject".into();
        let mut bumper = Bumper::default();
        bumper.name = "BumperObject".into();
        for item in [
            GameItemEnum::Primitive(Box::new(primitive)),
            GameItemEnum::Flipper(flipper),
            GameItemEnum::Kicker(kicker),
            GameItemEnum::Bumper(bumper),
        ] {
            t.add_game_item(item);
        }
        vpx::write(&path, &t)?;
        let before = change_plan::fingerprint(&path)?;
        let items = vpx::open(&path)?.read_gameitems()?;
        for (n, (index, field)) in [
            (0, Field::PrimitiveMaterial),
            (1, Field::FlipperMaterial),
            (1, Field::FlipperRubberMaterial),
            (2, Field::KickerMaterial),
            (3, Field::BumperCapMaterial),
        ]
        .into_iter()
        .enumerate()
        {
            let e = Edit {
                expected_source_sha256: before.sha256.clone(),
                index,
                expected_name: items[index].name().into(),
                field,
                expected_value: field.read(&items[index])?.into(),
                new_value: "NewMaterial".into(),
            };
            let p = plan(&path, "source.vpx", &e)?;
            let name = format!("material{n}.vpx");
            apply(src.path(), out.path(), &name, &p, |_| Ok(()))?;
            assert!(matches_plan(&out.path().join(name), &p)?);
        }
        assert_eq!(change_plan::fingerprint(&path)?, before);
        let mut material = Material::default();
        material.name = "NEWMATERIAL".into();
        t.gamedata.materials.as_mut().unwrap().push(material);
        vpx::write(&path, &t)?;
        let e = Edit {
            expected_source_sha256: change_plan::fingerprint(&path)?.sha256,
            index: 0,
            expected_name: "PrimitiveObject".into(),
            field: Field::PrimitiveMaterial,
            expected_value: Field::PrimitiveMaterial.read(&items[0])?.into(),
            new_value: "NewMaterial".into(),
        };
        assert!(plan(&path, "source.vpx", &e).is_err());
        Ok(())
    }

    #[test]
    fn image_reference_assignment_preserves_unrelated_streams() -> Result<()> {
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut t = vpx::read(&path)?;
        let mut p = Primitive::default();
        p.name = "Object".into();
        p.image = "".into();
        t.add_game_item(GameItemEnum::Primitive(Box::new(p)));
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(2, 2, image::Rgb([1, 2, 3])))
            .write_to(&mut png, image::ImageFormat::Png)?;
        t.add_or_replace_image(ImageData {
            name: "Texture".into(),
            path: "texture.png".into(),
            width: 2,
            height: 2,
            jpeg: Some(PinBinary {
                name: "Texture".into(),
                path: "texture.png".into(),
                internal_name: None,
                data: png.into_inner(),
            }),
            ..Default::default()
        });
        vpx::write(&path, &t)?;
        let before = change_plan::fingerprint(&path)?;
        let mut e = Edit {
            expected_source_sha256: before.sha256.clone(),
            index: 0,
            expected_name: "Object".into(),
            field: Field::PrimitiveImage,
            expected_value: "".into(),
            new_value: "Missing".into(),
        };
        assert!(plan(&path, "source.vpx", &e).is_err());
        e.new_value = "Texture".into();
        let p = plan(&path, "source.vpx", &e)?;
        apply(src.path(), out.path(), "new.vpx", &p, |_| Ok(()))?;
        assert!(matches_plan(&out.path().join("new.vpx"), &p)?);
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }
}
