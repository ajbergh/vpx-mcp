//! Selective property mutation on a private staging copy only.
//! Refuses absent, duplicate or noncanonical sized BIFF fields; never rewrites
//! an entire object or GameData. The pinned VPin parser verifies typed readback.
use crate::{
    apply_plan,
    change_plan::{self, Fingerprint},
    property_plan::{self, Plan, Property},
    structured_audit::{self, AuditQuery, Counts, ScriptParseStatus},
    workspace::Workspace,
};
use anyhow::{Context, Result, bail};
use serde::Serialize;
use std::{
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use vpin::vpx::{self, gameitem};

const MAX_ITEM: usize = 32 * 1024 * 1024;

#[derive(Debug, Serialize)]
pub struct Receipt {
    pub schema_version: u32,
    pub operation: String,
    pub plan_id: String,
    pub output_name: String,
    pub source: Fingerprint,
    pub output: Fingerprint,
    pub index: usize,
    pub item_name: String,
    pub property: Property,
    pub old_value: f32,
    pub new_value: f32,
    pub changed_biff_tag: String,
    pub unchanged_other_streams: usize,
    pub gamedata_unchanged: bool,
    pub mac_verified: bool,
    pub source_unchanged: bool,
    pub script_parse_status: ScriptParseStatus,
    pub audit_counts: Counts,
    pub runtime_tested: bool,
}

// Exact tags from the pinned VPin 0.42.0 readers/writers. The item type is
// independently verified with VPin before and after editing.
fn tag(p: Property) -> &'static [u8; 4] {
    match p {
        Property::CenterX | Property::CenterY => b"VCEN",
        Property::FlipperStrength => b"STRG",
        Property::FlipperMass | Property::BumperForce => b"FORC",
        Property::FlipperElasticity => b"ELAS",
        Property::FlipperFriction => b"FRIC",
        Property::BumperRadius | Property::KickerRadius => b"RADI",
        Property::BumperThreshold => b"THRS",
        Property::LightIntensity => b"BWTH",
        Property::LightFadeSpeedUp => b"FASP",
        Property::LightFadeSpeedDown => b"FASD",
        Property::KickerOrientation => b"KORI",
        Property::KickerScatter => b"KSCT",
        Property::FlipperStartAngle => b"ANGS",
        Property::FlipperEndAngle => b"ANGE",
        Property::FlipperHeight => b"FHGT",
        Property::FlipperReturn => b"FRTN",
        Property::FlipperRampUp => b"RPUP",
        Property::BumperHeightScale => b"HISC",
        Property::BumperOrientation => b"ORIN",
        Property::BumperRingSpeed => b"RISP",
        Property::LightFalloffRadius => b"RADI",
        Property::LightFalloffPower => b"FAPO",
        Property::LightTransmissionScale => b"TRMS",
        Property::LightDepthBias => b"LIDB",
        Property::LightMeshRadius => b"BMSC",
        Property::LightBulbHaloHeight => b"BHHI",
        Property::KickerHitAccuracy => b"KHAC",
        Property::PrimitiveRotationX => b"RTV0",
        Property::PrimitiveRotationY => b"RTV1",
        Property::PrimitiveRotationZ => b"RTV2",
        Property::PrimitiveTranslationX => b"RTV3",
        Property::PrimitiveTranslationY => b"RTV4",
        Property::PrimitiveTranslationZ => b"RTV5",
        Property::PrimitiveObjectRotationX => b"RTV6",
        Property::PrimitiveObjectRotationY => b"RTV7",
        Property::PrimitiveObjectRotationZ => b"RTV8",
        Property::PrimitiveElasticity => b"ELAS",
        Property::PrimitiveFriction => b"RFCT",
        Property::PrimitiveDepthBias => b"PIDB",
        Property::FlasherHeight => b"FHEI",
        Property::FlasherRotationX => b"FROX",
        Property::FlasherRotationY => b"FROY",
        Property::FlasherRotationZ => b"FROZ",
        Property::FlasherModulateVsAdd => b"MOVA",
        Property::FlasherDepthBias => b"FLDB",
        Property::FlasherPositionX => b"FLAX",
        Property::FlasherPositionY => b"FLAY",
        Property::PrimitivePositionX | Property::HitTargetPositionX => b"VPOS",
        Property::PrimitivePositionY | Property::HitTargetPositionY => b"VPOS",
        Property::PrimitivePositionZ | Property::HitTargetPositionZ => b"VPOS",
        Property::PrimitiveSizeX | Property::HitTargetSizeX => b"VSIZ",
        Property::PrimitiveSizeY | Property::HitTargetSizeY => b"VSIZ",
        Property::PrimitiveSizeZ | Property::HitTargetSizeZ => b"VSIZ",
        Property::PlungerWidth => b"WDTH",
        Property::PlungerHeight => b"HIGH",
        Property::PlungerZAdjust => b"ZADJ",
        Property::PlungerStroke => b"HPSL",
        Property::PlungerSpeedPull => b"SPDP",
        Property::PlungerSpeedFire => b"SPDF",
        Property::PlungerMechStrength => b"MEST",
        Property::PlungerParkPosition => b"MPRK",
        Property::PlungerScatterVelocity => b"PSCV",
        Property::PlungerMomentumXfer => b"MOMX",
        Property::PlungerRodDiam => b"RODD",
        Property::PlungerRingGap => b"RNGG",
        Property::PlungerRingDiam => b"RNGD",
        Property::PlungerRingWidth => b"RNGW",
        Property::PlungerSpringDiam => b"SPRD",
        Property::PlungerSpringGauge => b"SPRG",
        Property::PlungerSpringLoops => b"SPRL",
        Property::PlungerSpringEndLoops => b"SPRE",
        Property::SpinnerRotation => b"ROTA",
        Property::SpinnerHeight => b"HIGH",
        Property::SpinnerLength => b"LGTH",
        Property::SpinnerDamping => b"AFRC",
        Property::SpinnerElasticity => b"SELA",
        Property::GateLength => b"LGTH",
        Property::GateHeight => b"HGTH",
        Property::GateRotation => b"ROTA",
        Property::GateElasticity => b"ELAS",
        Property::GateFriction => b"GFRC",
        Property::GateDamping => b"AFRC",
        Property::GateGravityFactor => b"GGFC",
        Property::WallThreshold => b"THRS",
        Property::WallSlingshotForce => b"SLGF",
        Property::WallSlingshotThreshold => b"SLTH",
        Property::WallElasticity => b"ELAS",
        Property::WallElasticityFalloff => b"ELFO",
        Property::WallFriction => b"WFCT",
        Property::WallScatter => b"WSCT",
        Property::RampHeightBottom => b"HTBT",
        Property::RampHeightTop => b"HTTP",
        Property::RampWidthBottom => b"WDBT",
        Property::RampWidthTop => b"WDTP",
        Property::RampLeftWallHeight => b"WLHL",
        Property::RampRightWallHeight => b"WLHR",
        Property::RampLeftWallHeightVisible => b"WVHL",
        Property::RampRightWallHeightVisible => b"WVHR",
        Property::RampThreshold => b"THRS",
        Property::RampElasticity => b"ELAS",
        Property::RampFriction => b"RFCT",
        Property::RampScatter => b"RSCT",
        Property::RampDepthBias => b"RADB",
        Property::RubberHeight => b"HTTP",
        Property::RubberHitHeight => b"HTHI",
        Property::RubberElasticity => b"ELAS",
        Property::RubberElasticityFalloff => b"ELFO",
        Property::RubberFriction => b"RFCT",
        Property::RubberScatter => b"RSCT",
        Property::RubberRotationX => b"ROTX",
        Property::RubberRotationY => b"ROTY",
        Property::RubberRotationZ => b"ROTZ",
        Property::TriggerHitHeight => b"THOT",
        Property::HitTargetRotation => b"ROTZ",
        Property::HitTargetThreshold => b"THRS",
        Property::HitTargetElasticity => b"ELAS",
        Property::HitTargetElasticityFalloff => b"ELFO",
        Property::HitTargetFriction => b"RFCT",
        Property::HitTargetScatter => b"RSCT",
        Property::HitTargetDepthBias => b"PIDB",
        Property::HitTargetDropSpeed => b"DRSP",
        Property::DecalWidth => b"WDTH",
        Property::DecalHeight => b"HIGH",
        Property::DecalRotation => b"ROTA",
        Property::FlipperElasticityFalloff => b"ELFO",
        Property::FlipperScatter => b"SCTR",
        Property::FlipperTorqueDamping => b"TODA",
        Property::FlipperTorqueDampingAngle => b"TDAA",
        Property::BumperScatter => b"BSCT",
        Property::BumperRingDropOffset => b"RDLI",
        Property::LightHeight => b"HGHT",
        Property::LightBulbModulateVsAdd => b"BMVA",
        Property::KickerHitHeight => b"KHHI",
        Property::PrimitiveThreshold => b"THRS",
        Property::PrimitiveElasticityFalloff => b"ELFO",
        Property::PrimitiveScatter => b"RSCT",
        Property::PrimitiveCollisionReductionFactor => b"CORF",
        Property::PrimitiveAlpha => b"FALP",
        Property::PrimitiveReflectionStrength => b"RSTR",
        Property::PrimitiveRefractionThickness => b"RTHI",
    }
}

fn u32_at(data: &[u8], at: usize) -> Result<u32> {
    let end = at.checked_add(4).context("BIFF offset overflow")?;
    Ok(u32::from_le_bytes(
        data.get(at..end)
            .context("Truncated BIFF field")?
            .try_into()?,
    ))
}

/// A game-item stream starts with a four-byte item-type number. Each top-level
/// supported record has a four-byte size (tag + payload), then a four-byte tag.
/// Do not search raw bytes for a tag: embedded strings and child records can
/// contain identical bytes. Refuse noncanonical layouts rather than guessing.
fn component_layout(p: Property) -> (usize, usize) {
    match p {
        Property::CenterX => (8, 0),
        Property::CenterY => (8, 4),
        Property::PrimitivePositionX | Property::HitTargetPositionX => (16, 0),
        Property::PrimitivePositionY | Property::HitTargetPositionY => (16, 4),
        Property::PrimitivePositionZ | Property::HitTargetPositionZ => (16, 8),
        Property::PrimitiveSizeX | Property::HitTargetSizeX => (16, 0),
        Property::PrimitiveSizeY | Property::HitTargetSizeY => (16, 4),
        Property::PrimitiveSizeZ | Property::HitTargetSizeZ => (16, 8),
        _ => (4, 0),
    }
}

fn payload_offset(data: &[u8], wanted: &[u8; 4], layout: (usize, usize)) -> Result<usize> {
    let r = crate::item_patch::record(data, wanted)?;
    if r.len() != 8 + layout.0 || layout.1 + 4 > layout.0 {
        bail!("Incorrectly sized property record");
    }
    Ok(r.start + 8 + layout.1)
}

fn item_path(index: usize) -> PathBuf {
    Path::new(std::path::MAIN_SEPARATOR_STR)
        .join("GameStg")
        .join(format!("GameItem{index}"))
}

fn read_item(path: &Path, stream: &Path) -> Result<Vec<u8>> {
    let mut compound = cfb::open(path)?;
    let mut bytes = Vec::new();
    compound
        .open_stream(stream)?
        .take((MAX_ITEM + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_ITEM {
        bail!("Game item exceeds 32 MiB editing limit");
    }
    Ok(bytes)
}

pub(crate) fn read_item_at(path: &Path, index: usize) -> Result<Vec<u8>> {
    read_item(path, &item_path(index))
}

pub(crate) fn check_record(raw: &[u8], property: Property, value: f32) -> Result<usize> {
    let offset = payload_offset(raw, tag(property), component_layout(property))?;
    if u32_at(raw, offset)? != value.to_bits() {
        bail!("Raw f32 differs from stored typed value");
    }
    Ok(offset)
}

fn verify_identity(item: &gameitem::GameItemEnum, plan: &Plan, expected: f32) -> Result<()> {
    if item.name() != plan.item_name
        || item.type_name() != plan.item_type
        || item.is_locked() != Some(false)
    {
        bail!("Game item identity or lock changed");
    }
    if plan.property.read(item)?.to_bits() != expected.to_bits() {
        bail!("Stored property does not match expected f32 bits");
    }
    Ok(())
}

pub(crate) fn patched(original: &[u8], plan: &Plan) -> Result<Vec<u8>> {
    verify_identity(&gameitem::read(original)?, plan, plan.old_value)?;
    let offset = check_record(original, plan.property, plan.old_value)?;
    let mut bytes = original.to_vec();
    bytes[offset..offset + 4].copy_from_slice(&plan.new_value.to_le_bytes());
    verify_identity(&gameitem::read(&bytes)?, plan, plan.new_value)?;
    Ok(bytes)
}

pub(crate) fn matches_plan(path: &Path, plan: &Plan) -> Result<bool> {
    let mut file = vpx::open(path)?;
    let items = file.read_gameitems()?;
    let item = items.get(plan.index).context("Object index missing")?;
    Ok(verify_identity(item, plan, plan.new_value).is_ok())
}

pub(crate) fn apply(
    source_root: &Path,
    output_root: &Path,
    name: &str,
    plan: &Plan,
    before_publish: impl FnOnce(&Fingerprint) -> Result<()>,
) -> Result<Receipt> {
    let source = Workspace::new(source_root)?.resolve(&plan.source_path)?;
    let root = apply_plan::output_directory(source_root, output_root)?;
    let target = apply_plan::output_path(&root, name)?;
    property_plan::validate_plan(&source, &plan.source_path, plan)?;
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
    if change_plan::fingerprint(stage.path())? != plan.source {
        bail!("Staging copy differs from reviewed source");
    }
    let (before_data, mut before_streams) = apply_plan::snapshot(stage.path())?;
    let path = item_path(plan.index);
    let original = read_item(stage.path(), &path)?;
    let expected = patched(&original, plan)?;
    let old = before_streams
        .remove(&path)
        .context("Missing target stream fingerprint")?;
    if old != (original.len() as u64, change_plan::sha(&original)) {
        bail!("Target stream changed before edit");
    }
    {
        let mut compound = cfb::open_rw(stage.path())?;
        // open_stream starts at offset zero. Payload length never changes.
        compound.open_stream(&path)?.write_all(&expected)?;
        compound.flush()?;
    }
    // Use upstream's public MAC computation without rewriting GameData.
    let mac = vpx::open(stage.path())?.compute_mac()?;
    {
        let mut compound = cfb::open_rw(stage.path())?;
        compound.create_stream("/GameStg/MAC")?.write_all(&mac)?;
        compound.flush()?;
    }
    apply_plan::require_mac(stage.path())?;
    let (after_data, mut after_streams) = apply_plan::snapshot(stage.path())?;
    let new = after_streams
        .remove(&path)
        .context("Missing modified target stream")?;
    if new != (expected.len() as u64, change_plan::sha(&expected))
        || read_item(stage.path(), &path)? != expected
        || before_data != after_data
        || before_streams != after_streams
    {
        bail!("Unexpected non-property stream or GameData change");
    }
    if !matches_plan(stage.path(), plan)? {
        bail!("Typed property readback mismatch");
    }
    let audit = structured_audit::audit(
        stage.path(),
        &AuditQuery {
            limit: Some(1),
            ..Default::default()
        },
    )?;
    if audit.script_parse_status == ScriptParseStatus::ParserErrorReported {
        bail!("Staged table has an upstream script parser error; refusing publication");
    }
    stage.as_file().sync_all()?;
    let output = change_plan::fingerprint(stage.path())?;
    if change_plan::fingerprint(&source)? != plan.source {
        bail!("Source changed before publication");
    }
    before_publish(&output)?;
    stage
        .persist_noclobber(&target)
        .map_err(|e| e.error)
        .context("Cannot publish without overwrite")?;
    Ok(Receipt {
        schema_version: 1,
        operation: "object_property_replace".into(),
        plan_id: plan.plan_id.clone(),
        output_name: name.into(),
        source: plan.source.clone(),
        output,
        index: plan.index,
        item_name: plan.item_name.clone(),
        property: plan.property,
        old_value: plan.old_value,
        new_value: plan.new_value,
        changed_biff_tag: String::from_utf8_lossy(tag(plan.property)).into_owned(),
        unchanged_other_streams: before_streams.len(),
        gamedata_unchanged: true,
        mac_verified: true,
        source_unchanged: true,
        script_parse_status: audit.script_parse_status,
        audit_counts: audit.total_counts,
        runtime_tested: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::property_plan::Edit;
    use vpin::vpx::gameitem::{
        GameItemEnum, bumper::Bumper, flasher::Flasher, flipper::Flipper, gate::Gate,
        kicker::Kicker, light::Light, plunger::Plunger, primitive::Primitive, spinner::Spinner,
    };

    fn fixture(root: &Path) -> Result<PathBuf> {
        let path = root.join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        let mut flipper = Flipper::default();
        flipper.name = "Flipper1".into();
        flipper.strength = 2200.0;
        flipper.is_locked = false;
        flipper.scatter = Some(0.5);
        flipper.torque_damping = Some(0.5);
        flipper.torque_damping_angle = Some(0.5);
        let mut bumper = Bumper::default();
        bumper.name = "Bumper1".into();
        bumper.is_locked = false;
        bumper.scatter = Some(0.5);
        bumper.ring_drop_offset = Some(0.5);
        let mut light = Light::default();
        light.name = "Light1".into();
        light.is_locked = false;
        light.height = Some(0.5);
        let mut kicker = Kicker::default();
        kicker.name = "Kicker1".into();
        kicker.is_locked = false;
        kicker.hit_height = Some(0.5);
        let mut primitive = Primitive::default();
        primitive.name = "Primitive1".into();
        primitive.is_locked = false;
        primitive.collision_reduction_factor = Some(0.5);
        primitive.alpha = Some(0.5);
        primitive.reflection_strength = Some(0.5);
        primitive.refraction_thickness = Some(0.5);
        let mut flasher = Flasher::default();
        flasher.name = "Flasher1".into();
        flasher.is_locked = false;
        flasher.pos_x = Some(10.0);
        flasher.pos_y = Some(20.0);
        let mut plunger = Plunger::default();
        plunger.name = "Plunger1".into();
        plunger.is_locked = false;
        let mut spinner = Spinner::default();
        spinner.name = "Spinner1".into();
        spinner.is_locked = false;
        let mut gate = Gate::default();
        gate.name = "Gate1".into();
        gate.is_locked = false;
        gate.damping = Some(0.985);
        gate.gravity_factor = Some(0.25);
        let mut wall = vpin::vpx::gameitem::wall::Wall::default();
        wall.name = "Wall1".into();
        wall.elasticity_falloff = Some(0.1);
        let mut ramp = vpin::vpx::gameitem::ramp::Ramp::default();
        ramp.name = "Ramp1".into();
        ramp.threshold = Some(1.0);
        let mut rubber = vpin::vpx::gameitem::rubber::Rubber::default();
        rubber.name = "Rubber1".into();
        rubber.hit_height = Some(25.0);
        let mut trigger = vpin::vpx::gameitem::trigger::Trigger::default();
        trigger.name = "Trigger1".into();
        let mut target = vpin::vpx::gameitem::hittarget::HitTarget::default();
        target.name = "Target1".into();
        let mut decal = vpin::vpx::gameitem::decal::Decal::default();
        decal.name = "Decal1".into();
        for item in [
            GameItemEnum::Flipper(flipper),
            GameItemEnum::Bumper(bumper),
            GameItemEnum::Light(light),
            GameItemEnum::Kicker(kicker),
            GameItemEnum::Primitive(Box::new(primitive)),
            GameItemEnum::Flasher(flasher),
            GameItemEnum::Plunger(plunger),
            GameItemEnum::Spinner(spinner),
            GameItemEnum::Gate(gate),
            GameItemEnum::Wall(wall),
            GameItemEnum::Ramp(ramp),
            GameItemEnum::Rubber(rubber),
            GameItemEnum::Trigger(trigger),
            GameItemEnum::HitTarget(target),
            GameItemEnum::Decal(decal),
        ] {
            table.add_game_item(item);
        }
        table.set_script("Option Explicit\r\nConst Value = 1\r\n".into());
        vpx::write(&path, &table)?;
        Ok(path)
    }

    #[test]
    fn each_allowlisted_tag_roundtrips_with_only_four_payload_bytes_changed() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = fixture(dir.path())?;
        let fp = change_plan::fingerprint(&path)?;
        let items = vpx::open(&path)?.read_gameitems()?;
        for (index, props) in [
            (
                0,
                vec![
                    Property::CenterX,
                    Property::CenterY,
                    Property::FlipperStrength,
                    Property::FlipperMass,
                    Property::FlipperElasticity,
                    Property::FlipperFriction,
                    Property::FlipperStartAngle,
                    Property::FlipperEndAngle,
                    Property::FlipperHeight,
                    Property::FlipperReturn,
                    Property::FlipperRampUp,
                    Property::FlipperElasticityFalloff,
                    Property::FlipperScatter,
                    Property::FlipperTorqueDamping,
                    Property::FlipperTorqueDampingAngle,
                ],
            ),
            (
                1,
                vec![
                    Property::CenterX,
                    Property::CenterY,
                    Property::BumperForce,
                    Property::BumperRadius,
                    Property::BumperThreshold,
                    Property::BumperHeightScale,
                    Property::BumperOrientation,
                    Property::BumperRingSpeed,
                    Property::BumperScatter,
                    Property::BumperRingDropOffset,
                ],
            ),
            (
                2,
                vec![
                    Property::CenterX,
                    Property::CenterY,
                    Property::LightIntensity,
                    Property::LightFadeSpeedUp,
                    Property::LightFadeSpeedDown,
                    Property::LightFalloffRadius,
                    Property::LightFalloffPower,
                    Property::LightTransmissionScale,
                    Property::LightDepthBias,
                    Property::LightMeshRadius,
                    Property::LightBulbHaloHeight,
                    Property::LightHeight,
                    Property::LightBulbModulateVsAdd,
                ],
            ),
            (
                3,
                vec![
                    Property::CenterX,
                    Property::CenterY,
                    Property::KickerRadius,
                    Property::KickerOrientation,
                    Property::KickerScatter,
                    Property::KickerHitAccuracy,
                    Property::KickerHitHeight,
                ],
            ),
            (
                4,
                vec![
                    Property::PrimitiveRotationX,
                    Property::PrimitiveRotationY,
                    Property::PrimitiveRotationZ,
                    Property::PrimitiveTranslationX,
                    Property::PrimitiveTranslationY,
                    Property::PrimitiveTranslationZ,
                    Property::PrimitiveObjectRotationX,
                    Property::PrimitiveObjectRotationY,
                    Property::PrimitiveObjectRotationZ,
                    Property::PrimitiveElasticity,
                    Property::PrimitiveFriction,
                    Property::PrimitiveDepthBias,
                    Property::PrimitivePositionX,
                    Property::PrimitivePositionY,
                    Property::PrimitivePositionZ,
                    Property::PrimitiveSizeX,
                    Property::PrimitiveSizeY,
                    Property::PrimitiveSizeZ,
                    Property::PrimitiveThreshold,
                    Property::PrimitiveElasticityFalloff,
                    Property::PrimitiveScatter,
                    Property::PrimitiveCollisionReductionFactor,
                    Property::PrimitiveAlpha,
                    Property::PrimitiveReflectionStrength,
                    Property::PrimitiveRefractionThickness,
                ],
            ),
            (
                5,
                vec![
                    Property::FlasherHeight,
                    Property::FlasherRotationX,
                    Property::FlasherRotationY,
                    Property::FlasherRotationZ,
                    Property::FlasherModulateVsAdd,
                    Property::FlasherDepthBias,
                    Property::FlasherPositionX,
                    Property::FlasherPositionY,
                ],
            ),
            (
                6,
                vec![
                    Property::CenterX,
                    Property::CenterY,
                    Property::PlungerWidth,
                    Property::PlungerHeight,
                    Property::PlungerZAdjust,
                    Property::PlungerStroke,
                    Property::PlungerSpeedPull,
                    Property::PlungerSpeedFire,
                    Property::PlungerMechStrength,
                    Property::PlungerParkPosition,
                    Property::PlungerScatterVelocity,
                    Property::PlungerMomentumXfer,
                    Property::PlungerRodDiam,
                    Property::PlungerRingGap,
                    Property::PlungerRingDiam,
                    Property::PlungerRingWidth,
                    Property::PlungerSpringDiam,
                    Property::PlungerSpringGauge,
                    Property::PlungerSpringLoops,
                    Property::PlungerSpringEndLoops,
                ],
            ),
            (
                7,
                vec![
                    Property::CenterX,
                    Property::CenterY,
                    Property::SpinnerRotation,
                    Property::SpinnerHeight,
                    Property::SpinnerLength,
                    Property::SpinnerDamping,
                    Property::SpinnerElasticity,
                ],
            ),
            (
                8,
                vec![
                    Property::CenterX,
                    Property::CenterY,
                    Property::GateLength,
                    Property::GateHeight,
                    Property::GateRotation,
                    Property::GateElasticity,
                    Property::GateFriction,
                    Property::GateDamping,
                    Property::GateGravityFactor,
                ],
            ),
            (
                9,
                vec![
                    Property::WallThreshold,
                    Property::WallSlingshotForce,
                    Property::WallSlingshotThreshold,
                    Property::WallElasticity,
                    Property::WallElasticityFalloff,
                    Property::WallFriction,
                    Property::WallScatter,
                ],
            ),
            (
                10,
                vec![
                    Property::RampHeightBottom,
                    Property::RampHeightTop,
                    Property::RampWidthBottom,
                    Property::RampWidthTop,
                    Property::RampLeftWallHeight,
                    Property::RampRightWallHeight,
                    Property::RampLeftWallHeightVisible,
                    Property::RampRightWallHeightVisible,
                    Property::RampThreshold,
                    Property::RampElasticity,
                    Property::RampFriction,
                    Property::RampScatter,
                    Property::RampDepthBias,
                ],
            ),
            (
                11,
                vec![
                    Property::RubberHeight,
                    Property::RubberHitHeight,
                    Property::RubberElasticity,
                    Property::RubberElasticityFalloff,
                    Property::RubberFriction,
                    Property::RubberScatter,
                    Property::RubberRotationX,
                    Property::RubberRotationY,
                    Property::RubberRotationZ,
                ],
            ),
            (
                12,
                vec![
                    Property::CenterX,
                    Property::CenterY,
                    Property::TriggerHitHeight,
                ],
            ),
            (
                13,
                vec![
                    Property::HitTargetRotation,
                    Property::HitTargetThreshold,
                    Property::HitTargetElasticity,
                    Property::HitTargetElasticityFalloff,
                    Property::HitTargetFriction,
                    Property::HitTargetScatter,
                    Property::HitTargetDepthBias,
                    Property::HitTargetDropSpeed,
                    Property::HitTargetPositionX,
                    Property::HitTargetPositionY,
                    Property::HitTargetPositionZ,
                    Property::HitTargetSizeX,
                    Property::HitTargetSizeY,
                    Property::HitTargetSizeZ,
                ],
            ),
            (
                14,
                vec![
                    Property::CenterX,
                    Property::CenterY,
                    Property::DecalWidth,
                    Property::DecalHeight,
                    Property::DecalRotation,
                ],
            ),
        ] {
            for property in props {
                let old = property.read(&items[index])?;
                let (min, max) = property.bounds();
                let new = if old == min { max } else { min };
                let plan = property_plan::plan(
                    &path,
                    "source.vpx",
                    &Edit {
                        expected_source_sha256: fp.sha256.clone(),
                        index,
                        expected_name: items[index].name().into(),
                        property,
                        expected_value: old,
                        new_value: new,
                    },
                )?;
                let raw = read_item(&path, &item_path(index))?;
                let changed = patched(&raw, &plan)?;
                let offset = payload_offset(&raw, tag(property), component_layout(property))?;
                assert_eq!(raw.len(), changed.len());
                assert_eq!(raw[..offset], changed[..offset]);
                assert_eq!(raw[offset + 4..], changed[offset + 4..]);
                assert_eq!(u32_at(&changed, offset)?, new.to_bits());
            }
        }
        assert_eq!(change_plan::fingerprint(&path)?, fp);
        Ok(())
    }

    #[test]
    fn property_copy_no_clobber_and_stale_rejection() -> Result<()> {
        let root = tempfile::tempdir()?;
        let output = tempfile::tempdir()?;
        let path = fixture(root.path())?;
        let source = change_plan::fingerprint(&path)?;
        let plan = property_plan::plan(
            &path,
            "source.vpx",
            &Edit {
                expected_source_sha256: source.sha256.clone(),
                index: 0,
                expected_name: "Flipper1".into(),
                property: Property::FlipperStrength,
                expected_value: 2200.0,
                new_value: 2400.0,
            },
        )?;
        let receipt = apply(root.path(), output.path(), "edited.vpx", &plan, |_| Ok(()))?;
        let target = output.path().join("edited.vpx");
        assert!(
            receipt.gamedata_unchanged && receipt.mac_verified && matches_plan(&target, &plan)?
        );
        assert_eq!(change_plan::fingerprint(&path)?, source);
        assert!(apply(root.path(), output.path(), "edited.vpx", &plan, |_| Ok(())).is_err());
        assert_eq!(change_plan::fingerprint(&target)?, receipt.output);
        let mut bad = plan.clone();
        bad.new_value = 2600.0;
        assert!(apply(root.path(), output.path(), "bad.vpx", &bad, |_| Ok(())).is_err());
        assert!(
            apply(root.path(), output.path(), "blocked.vpx", &plan, |_| bail!(
                "Cancelled before publish"
            ))
            .is_err()
        );
        assert_eq!(std::fs::read_dir(output.path())?.count(), 1);
        Ok(())
    }

    #[test]
    fn missing_duplicate_truncated_and_embedded_tags_are_not_guessed() {
        let record = [8, 0, 0, 0, b'S', b'T', b'R', b'G', 0, 0, 0, 0];
        let end = [4, 0, 0, 0, b'E', b'N', b'D', b'B'];
        let mut raw = vec![0, 0, 0, 0];
        raw.extend_from_slice(&record);
        raw.extend_from_slice(&record);
        raw.extend_from_slice(&end);
        assert!(payload_offset(&raw, b"STRG", (4, 0)).is_err());
        assert!(payload_offset(&raw, b"FORC", (4, 0)).is_err());
        raw.truncate(raw.len() - 1);
        assert!(payload_offset(&raw, b"STRG", (4, 0)).is_err());
        let mut nested = vec![0, 0, 0, 0, 16, 0, 0, 0, b'N', b'A', b'M', b'E'];
        nested.extend_from_slice(&record);
        nested.extend_from_slice(&end);
        assert!(payload_offset(&nested, b"STRG", (4, 0)).is_err());
    }
}
