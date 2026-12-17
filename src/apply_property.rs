//! Selective property mutation on a private staging copy only.
//! Refuses absent, duplicate or noncanonical sized BIFF fields; never rewrites
//! an entire object or GameData. The pinned VPin parser verifies typed readback.
use anyhow::{Context, Result, bail};
use crate::{apply_plan, change_plan::{self, Fingerprint}, property_plan::{self, Plan, Property},
    structured_audit::{self, AuditQuery, Counts, ScriptParseStatus}, workspace::Workspace};
use serde::Serialize;
use std::{fs::File, io::{self, Read, Write}, path::{Path, PathBuf}};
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
    }
}

fn u32_at(data: &[u8], at: usize) -> Result<u32> {
    let end = at.checked_add(4).context("BIFF offset overflow")?;
    Ok(u32::from_le_bytes(data.get(at..end).context("Truncated BIFF field")?.try_into()?))
}

/// A game-item stream starts with a four-byte item-type number. Each top-level
/// supported record has a four-byte size (tag + payload), then a four-byte tag.
/// Do not search raw bytes for a tag: embedded strings and child records can
/// contain identical bytes. Refuse noncanonical layouts rather than guessing.
fn payload_offset(data: &[u8], wanted: &[u8; 4]) -> Result<usize> {
    u32_at(data, 0)?;
    let mut at = 4usize;
    let mut found = None;
    while at < data.len() {
        let size = u32_at(data, at)? as usize;
        if size < 4 { bail!("Invalid item BIFF record size"); }
        let start = at.checked_add(4).context("BIFF offset overflow")?;
        let payload = start.checked_add(4).context("BIFF offset overflow")?;
        let end = start.checked_add(size).context("BIFF size overflow")?;
        let record_tag = data.get(start..payload).context("Truncated item BIFF tag")?;
        if end > data.len() { bail!("Truncated item BIFF record"); }
        if record_tag == b"ENDB" {
            if size != 4 || end != data.len() { bail!("Noncanonical item ENDB"); }
            return found.context("Property has no explicit supported BIFF record");
        }
        if record_tag == wanted {
            if size != 8 || found.is_some() { bail!("Ambiguous or non-f32 property record"); }
            found = Some(payload);
        }
        at = end;
    }
    bail!("Missing item ENDB")
}

fn item_path(index: usize) -> PathBuf {
    Path::new(std::path::MAIN_SEPARATOR_STR).join("GameStg").join(format!("GameItem{index}"))
}

fn read_item(path: &Path, stream: &Path) -> Result<Vec<u8>> {
    let mut compound = cfb::open(path)?;
    let mut bytes = Vec::new();
    compound.open_stream(stream)?.take((MAX_ITEM + 1) as u64).read_to_end(&mut bytes)?;
    if bytes.len() > MAX_ITEM { bail!("Game item exceeds 32 MiB editing limit"); }
    Ok(bytes)
}

fn verify_identity(item: &gameitem::GameItemEnum, plan: &Plan, expected: f32) -> Result<()> {
    if item.name() != plan.item_name || item.type_name() != plan.item_type
        || item.is_locked() != Some(false) {
        bail!("Game item identity or lock changed");
    }
    if plan.property.read(item)?.to_bits() != expected.to_bits() {
        bail!("Stored property does not match expected f32 bits");
    }
    Ok(())
}

fn patched(original: &[u8], plan: &Plan) -> Result<Vec<u8>> {
    verify_identity(&gameitem::read(original)?, plan, plan.old_value)?;
    let offset = payload_offset(original, tag(plan.property))?;
    if u32_at(original, offset)? != plan.old_value.to_bits() {
        bail!("Raw f32 differs from reviewed stored value");
    }
    let mut bytes = original.to_vec();
    bytes[offset..offset+4].copy_from_slice(&plan.new_value.to_le_bytes());
    verify_identity(&gameitem::read(&bytes)?, plan, plan.new_value)?;
    Ok(bytes)
}

pub(crate) fn matches_plan(path: &Path, plan: &Plan) -> Result<bool> {
    let mut file = vpx::open(path)?;
    let items = file.read_gameitems()?;
    let item = items.get(plan.index).context("Object index missing")?;
    Ok(verify_identity(item, plan, plan.new_value).is_ok())
}

pub(crate) fn apply(source_root: &Path, output_root: &Path, name: &str, plan: &Plan,
    before_publish: impl FnOnce(&Fingerprint) -> Result<()>) -> Result<Receipt> {
    let source = Workspace::new(source_root)?.resolve(&plan.source_path)?;
    let root = apply_plan::output_directory(source_root, output_root)?;
    let target = apply_plan::output_path(&root, name)?;
    property_plan::validate_plan(&source, &plan.source_path, plan)?;
    apply_plan::require_mac(&source)?;

    let mut stage = tempfile::Builder::new().prefix(".vpx-mcp-stage-").suffix(".vpx").tempfile_in(&root)?;
    {
        let mut input = File::open(&source)?;
        io::copy(&mut input, stage.as_file_mut())?;
        stage.as_file_mut().flush()?;
    }
    if change_plan::fingerprint(stage.path())? != plan.source { bail!("Staging copy differs from reviewed source"); }
    let (before_data, mut before_streams) = apply_plan::snapshot(stage.path())?;
    let path = item_path(plan.index);
    let original = read_item(stage.path(), &path)?;
    let expected = patched(&original, plan)?;
    let old = before_streams.remove(&path).context("Missing target stream fingerprint")?;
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
    let new = after_streams.remove(&path).context("Missing modified target stream")?;
    if new != (expected.len() as u64, change_plan::sha(&expected))
        || read_item(stage.path(), &path)? != expected
        || before_data != after_data || before_streams != after_streams {
        bail!("Unexpected non-property stream or GameData change");
    }
    if !matches_plan(stage.path(), plan)? { bail!("Typed property readback mismatch"); }
    let audit = structured_audit::audit(stage.path(), &AuditQuery { limit: Some(1), ..Default::default() })?;
    if audit.script_parse_status == ScriptParseStatus::ParserErrorReported {
        bail!("Staged table has an upstream script parser error; refusing publication");
    }
    stage.as_file().sync_all()?;
    let output = change_plan::fingerprint(stage.path())?;
    if change_plan::fingerprint(&source)? != plan.source { bail!("Source changed before publication"); }
    before_publish(&output)?;
    stage.persist_noclobber(&target).map_err(|e| e.error).context("Cannot publish without overwrite")?;
    Ok(Receipt { schema_version: 1, operation: "object_property_replace".into(),
        plan_id: plan.plan_id.clone(), output_name: name.into(), source: plan.source.clone(), output,
        index: plan.index, item_name: plan.item_name.clone(), property: plan.property,
        old_value: plan.old_value, new_value: plan.new_value,
        changed_biff_tag: String::from_utf8_lossy(tag(plan.property)).into_owned(),
        unchanged_other_streams: before_streams.len(), gamedata_unchanged: true,
        mac_verified: true, source_unchanged: true, script_parse_status: audit.script_parse_status,
        audit_counts: audit.total_counts, runtime_tested: false })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::property_plan::Edit;
    use vpin::vpx::gameitem::{GameItemEnum, flipper::Flipper, bumper::Bumper, light::Light, kicker::Kicker};

    fn fixture(root: &Path) -> Result<PathBuf> {
        let path = root.join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        let mut flipper = Flipper::default();
        flipper.name = "Flipper1".into();
        flipper.strength = 2200.0;
        flipper.is_locked = false;
        let mut bumper = Bumper::default();
        bumper.name = "Bumper1".into();
        bumper.is_locked = false;
        let mut light = Light::default();
        light.name = "Light1".into();
        light.is_locked = false;
        let mut kicker = Kicker::default();
        kicker.name = "Kicker1".into();
        kicker.is_locked = false;
        for item in [GameItemEnum::Flipper(flipper), GameItemEnum::Bumper(bumper),
                     GameItemEnum::Light(light), GameItemEnum::Kicker(kicker)] {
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
            (0, vec![Property::FlipperStrength, Property::FlipperMass, Property::FlipperElasticity, Property::FlipperFriction]),
            (1, vec![Property::BumperForce, Property::BumperRadius, Property::BumperThreshold]),
            (2, vec![Property::LightIntensity, Property::LightFadeSpeedUp, Property::LightFadeSpeedDown]),
            (3, vec![Property::KickerRadius, Property::KickerOrientation, Property::KickerScatter]),
        ] {
            for property in props {
                let old = property.read(&items[index])?;
                let (min,max) = property.bounds();
                let new = if old == min { max } else { min };
                let plan = property_plan::plan(&path, "source.vpx", &Edit { expected_source_sha256: fp.sha256.clone(),
                    index, expected_name: items[index].name().into(), property, expected_value: old, new_value: new })?;
                let raw = read_item(&path, &item_path(index))?;
                let changed = patched(&raw, &plan)?;
                let offset = payload_offset(&raw, tag(property))?;
                assert_eq!(raw.len(), changed.len());
                assert_eq!(raw[..offset], changed[..offset]);
                assert_eq!(raw[offset+4..], changed[offset+4..]);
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
        let plan = property_plan::plan(&path, "source.vpx", &Edit { expected_source_sha256: source.sha256.clone(),
            index: 0, expected_name: "Flipper1".into(), property: Property::FlipperStrength,
            expected_value: 2200.0, new_value: 2400.0 })?;
        let receipt = apply(root.path(), output.path(), "edited.vpx", &plan, |_| Ok(()))?;
        let target = output.path().join("edited.vpx");
        assert!(receipt.gamedata_unchanged && receipt.mac_verified && matches_plan(&target, &plan)?);
        assert_eq!(change_plan::fingerprint(&path)?, source);
        assert!(apply(root.path(), output.path(), "edited.vpx", &plan, |_| Ok(())).is_err());
        assert_eq!(change_plan::fingerprint(&target)?, receipt.output);
        let mut bad = plan.clone();
        bad.new_value = 2600.0;
        assert!(apply(root.path(), output.path(), "bad.vpx", &bad, |_| Ok(())).is_err());
        assert!(apply(root.path(), output.path(), "blocked.vpx", &plan, |_| bail!("Cancelled before publish")).is_err());
        assert_eq!(std::fs::read_dir(output.path())?.count(), 1);
        Ok(())
    }

    #[test]
    fn missing_duplicate_truncated_and_embedded_tags_are_not_guessed() {
        let record = [8,0,0,0,b'S',b'T',b'R',b'G',0,0,0,0];
        let end = [4,0,0,0,b'E',b'N',b'D',b'B'];
        let mut raw = vec![0,0,0,0];
        raw.extend_from_slice(&record);
        raw.extend_from_slice(&record);
        raw.extend_from_slice(&end);
        assert!(payload_offset(&raw, b"STRG").is_err());
        assert!(payload_offset(&raw, b"FORC").is_err());
        raw.truncate(raw.len()-1);
        assert!(payload_offset(&raw, b"STRG").is_err());
        let mut nested = vec![0,0,0,0,16,0,0,0,b'N',b'A',b'M',b'E'];
        nested.extend_from_slice(&record);
        nested.extend_from_slice(&end);
        assert!(payload_offset(&nested, b"STRG").is_err());
    }
}
