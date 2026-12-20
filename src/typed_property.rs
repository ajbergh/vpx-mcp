//! Exact typed boolean/RGB edits of existing canonical object BIFF records.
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
#[serde(untagged)]
pub enum Value {
    Bool(bool),
    Rgb([u8; 3]),
    Integer(i32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    FlipperVisible,
    FlipperEnabled,
    FlipperReflectionEnabled,
    BumperCapVisible,
    BumperBaseVisible,
    BumperRingVisible,
    BumperSocketVisible,
    BumperHitEvent,
    BumperCollidable,
    BumperReflectionEnabled,
    KickerEnabled,
    KickerFallThrough,
    PrimitiveVisible,
    PrimitiveHitEvent,
    PrimitiveCollidable,
    PrimitiveReflectionEnabled,
    PrimitiveBackfacesEnabled,
    FlasherVisible,
    FlasherDisplayTexture,
    LightVisible,
    LightShowBulbMesh,
    LightReflectionOnBall,
    LightColor,
    LightColor2,
    FlasherColor,
    HitTargetVisible,
    HitTargetHitEvent,
    HitTargetCollidable,
    HitTargetReflectionEnabled,
    TimerEnabled,
    TimerInterval,
    TextBoxTransparent,
    TextBoxIsDmd,
    TextBoxFontColor,
    TextBoxBackColor,
}

impl Field {
    const ALL: [Self; 35] = [
        Self::FlipperVisible,
        Self::FlipperEnabled,
        Self::FlipperReflectionEnabled,
        Self::BumperCapVisible,
        Self::BumperBaseVisible,
        Self::BumperRingVisible,
        Self::BumperSocketVisible,
        Self::BumperHitEvent,
        Self::BumperCollidable,
        Self::BumperReflectionEnabled,
        Self::KickerEnabled,
        Self::KickerFallThrough,
        Self::PrimitiveVisible,
        Self::PrimitiveHitEvent,
        Self::PrimitiveCollidable,
        Self::PrimitiveReflectionEnabled,
        Self::PrimitiveBackfacesEnabled,
        Self::FlasherVisible,
        Self::FlasherDisplayTexture,
        Self::LightVisible,
        Self::LightShowBulbMesh,
        Self::LightReflectionOnBall,
        Self::LightColor,
        Self::LightColor2,
        Self::FlasherColor,
        Self::HitTargetVisible,
        Self::HitTargetHitEvent,
        Self::HitTargetCollidable,
        Self::HitTargetReflectionEnabled,
        Self::TimerEnabled,
        Self::TimerInterval,
        Self::TextBoxTransparent,
        Self::TextBoxIsDmd,
        Self::TextBoxFontColor,
        Self::TextBoxBackColor,
    ];
    fn tag(self) -> &'static [u8; 4] {
        match self {
            Self::FlipperVisible => b"VSBL",
            Self::FlipperEnabled => b"ENBL",
            Self::FlipperReflectionEnabled => b"REEN",
            Self::BumperCapVisible => b"CAVI",
            Self::BumperBaseVisible => b"BSVS",
            Self::BumperRingVisible => b"RIVS",
            Self::BumperSocketVisible => b"SKVS",
            Self::BumperHitEvent => b"HAHE",
            Self::BumperCollidable => b"COLI",
            Self::BumperReflectionEnabled => b"REEN",
            Self::KickerEnabled => b"EBLD",
            Self::KickerFallThrough => b"FATH",
            Self::PrimitiveVisible => b"TVIS",
            Self::PrimitiveHitEvent => b"HTEV",
            Self::PrimitiveCollidable => b"CLDR",
            Self::PrimitiveReflectionEnabled => b"REEN",
            Self::PrimitiveBackfacesEnabled => b"EBFC",
            Self::FlasherVisible => b"FVIS",
            Self::FlasherDisplayTexture => b"DSPT",
            Self::LightVisible => b"VSBL",
            Self::LightShowBulbMesh => b"SHBM",
            Self::LightReflectionOnBall => b"SHRB",
            Self::LightColor => b"COLR",
            Self::LightColor2 => b"COL2",
            Self::FlasherColor => b"COLR",
            Self::HitTargetVisible => b"TVIS",
            Self::HitTargetHitEvent => b"HTEV",
            Self::HitTargetCollidable => b"CLDR",
            Self::HitTargetReflectionEnabled => b"REEN",
            Self::TimerEnabled => b"TMON",
            Self::TimerInterval => b"TMIN",
            Self::TextBoxTransparent => b"TRNS",
            Self::TextBoxIsDmd => b"IDMD",
            Self::TextBoxFontColor => b"CLRF",
            Self::TextBoxBackColor => b"CLRB",
        }
    }
    fn read(self, item: &GameItemEnum) -> Result<Value> {
        Ok(match (self, item) {
            (Self::FlipperVisible, GameItemEnum::Flipper(v)) => Value::Bool(v.is_visible),
            (Self::FlipperEnabled, GameItemEnum::Flipper(v)) => Value::Bool(v.is_enabled),
            (Self::FlipperReflectionEnabled, GameItemEnum::Flipper(v)) => {
                Value::Bool(v.is_reflection_enabled.context("Explicit boolean absent")?)
            }
            (Self::BumperCapVisible, GameItemEnum::Bumper(v)) => Value::Bool(v.is_cap_visible),
            (Self::BumperBaseVisible, GameItemEnum::Bumper(v)) => Value::Bool(v.is_base_visible),
            (Self::BumperRingVisible, GameItemEnum::Bumper(v)) => {
                Value::Bool(v.is_ring_visible.context("Explicit boolean absent")?)
            }
            (Self::BumperSocketVisible, GameItemEnum::Bumper(v)) => {
                Value::Bool(v.is_socket_visible.context("Explicit boolean absent")?)
            }
            (Self::BumperHitEvent, GameItemEnum::Bumper(v)) => {
                Value::Bool(v.hit_event.context("Explicit boolean absent")?)
            }
            (Self::BumperCollidable, GameItemEnum::Bumper(v)) => {
                Value::Bool(v.is_collidable.context("Explicit boolean absent")?)
            }
            (Self::BumperReflectionEnabled, GameItemEnum::Bumper(v)) => {
                Value::Bool(v.is_reflection_enabled.context("Explicit boolean absent")?)
            }
            (Self::KickerEnabled, GameItemEnum::Kicker(v)) => Value::Bool(v.is_enabled),
            (Self::KickerFallThrough, GameItemEnum::Kicker(v)) => Value::Bool(v.fall_through),
            (Self::PrimitiveVisible, GameItemEnum::Primitive(v)) => Value::Bool(v.is_visible),
            (Self::PrimitiveHitEvent, GameItemEnum::Primitive(v)) => Value::Bool(v.hit_event),
            (Self::PrimitiveCollidable, GameItemEnum::Primitive(v)) => Value::Bool(v.is_collidable),
            (Self::PrimitiveReflectionEnabled, GameItemEnum::Primitive(v)) => {
                Value::Bool(v.is_reflection_enabled.context("Explicit boolean absent")?)
            }
            (Self::PrimitiveBackfacesEnabled, GameItemEnum::Primitive(v)) => {
                Value::Bool(v.backfaces_enabled.context("Explicit boolean absent")?)
            }
            (Self::FlasherVisible, GameItemEnum::Flasher(v)) => Value::Bool(v.is_visible),
            (Self::FlasherDisplayTexture, GameItemEnum::Flasher(v)) => {
                Value::Bool(v.display_texture)
            }
            (Self::LightVisible, GameItemEnum::Light(v)) => {
                Value::Bool(v.visible.context("Explicit boolean absent")?)
            }
            (Self::LightShowBulbMesh, GameItemEnum::Light(v)) => Value::Bool(v.show_bulb_mesh),
            (Self::LightReflectionOnBall, GameItemEnum::Light(v)) => {
                Value::Bool(v.show_reflection_on_ball)
            }
            (Self::LightColor, GameItemEnum::Light(v)) => {
                Value::Rgb([v.color.r, v.color.g, v.color.b])
            }
            (Self::LightColor2, GameItemEnum::Light(v)) => {
                Value::Rgb([v.color2.r, v.color2.g, v.color2.b])
            }
            (Self::FlasherColor, GameItemEnum::Flasher(v)) => {
                Value::Rgb([v.color.r, v.color.g, v.color.b])
            }
            (Self::HitTargetVisible, GameItemEnum::HitTarget(v)) => Value::Bool(v.is_visible),
            (Self::HitTargetHitEvent, GameItemEnum::HitTarget(v)) => Value::Bool(v.use_hit_event),
            (Self::HitTargetCollidable, GameItemEnum::HitTarget(v)) => Value::Bool(v.is_collidable),
            (Self::HitTargetReflectionEnabled, GameItemEnum::HitTarget(v)) => {
                Value::Bool(v.is_reflection_enabled)
            }
            (Self::TimerEnabled, GameItemEnum::Timer(v)) => Value::Bool(v.timer.is_enabled),
            (Self::TimerInterval, GameItemEnum::Timer(v)) => Value::Integer(v.timer.interval),
            (Self::TextBoxTransparent, GameItemEnum::TextBox(v)) => Value::Bool(v.is_transparent),
            (Self::TextBoxIsDmd, GameItemEnum::TextBox(v)) => {
                Value::Bool(v.is_dmd.context("Explicit boolean absent")?)
            }
            (Self::TextBoxFontColor, GameItemEnum::TextBox(v)) => {
                Value::Rgb([v.font_color.r, v.font_color.g, v.font_color.b])
            }
            (Self::TextBoxBackColor, GameItemEnum::TextBox(v)) => {
                Value::Rgb([v.back_color.r, v.back_color.g, v.back_color.b])
            }
            _ => bail!("Typed field does not match object type"),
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
    pub expected_value: Value,
    pub new_value: Value,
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
    pub old_value: Value,
    pub new_value: Value,
    pub original_stream_sha256: String,
    pub proposed_stream_sha256: String,
    pub proposed_stream_bytes: usize,
    pub apply_enabled: bool,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct EditableField {
    pub field: Field,
    pub stored_value: Value,
    pub explicit_record_verified: bool,
    pub eligible_for_preview: bool,
}

/// Return the verified payload offset without copying potentially large streams.
fn checked_payload(raw: &[u8], field: Field, old: Value) -> Result<usize> {
    let r = item_patch::record(raw, field.tag())?;
    let payload = &raw[r.start + 8..r.end];
    if payload.len() != 4 {
        bail!("Invalid typed record size");
    }
    let matches = match old {
        Value::Bool(v) => payload == [u8::from(v), 0, 0, 0],
        Value::Rgb(v) => payload[..3] == v,
        Value::Integer(v) => payload == v.to_le_bytes(),
    };
    if !matches {
        bail!("Raw value differs from reviewed typed value");
    }
    Ok(r.start + 8)
}

pub(crate) fn editable_fields(
    item: &GameItemEnum,
    raw: &[u8],
    identity_eligible: bool,
) -> Vec<EditableField> {
    Field::ALL
        .into_iter()
        .filter_map(|field| {
            let stored_value = field.read(item).ok()?;
            let explicit_record_verified = checked_payload(raw, field, stored_value).is_ok();
            Some(EditableField {
                field,
                stored_value,
                explicit_record_verified,
                eligible_for_preview: explicit_record_verified && identity_eligible,
            })
        })
        .collect()
}

/// Boolean values use canonical little-endian 0/1; RGB retains the fourth
/// unused COLORREF byte, which can contain nonzero historical data.
fn patch_payload(raw: &[u8], field: Field, old: Value, new: Value) -> Result<Vec<u8>> {
    let at = checked_payload(raw, field, old)?;
    let mut out = raw.to_vec();
    match (old, new) {
        (Value::Bool(_), Value::Bool(new)) => out[at] = u8::from(new),
        (Value::Rgb(_), Value::Rgb(new)) => out[at..at + 3].copy_from_slice(&new),
        (Value::Integer(_), Value::Integer(new))
            if field == Field::TimerInterval && (1..=600000).contains(&new) =>
        {
            out[at..at + 4].copy_from_slice(&new.to_le_bytes())
        }
        _ => bail!("Incompatible typed value"),
    }
    Ok(out)
}

pub(crate) fn verify_item(item: &GameItemEnum, p: &Plan, expected: Value) -> Result<()> {
    if item.name() != p.item_name
        || item.type_name() != p.item_type
        || item.is_locked() != Some(false)
        || p.field.read(item)? != expected
    {
        bail!("Object identity, lock or typed value differs from reviewed value");
    }
    Ok(())
}

pub(crate) fn patch(raw: &[u8], p: &Plan) -> Result<Vec<u8>> {
    verify_item(&vpx::gameitem::read(raw)?, p, p.old_value)?;
    let out = patch_payload(raw, p.field, p.old_value, p.new_value)?;
    verify_item(&vpx::gameitem::read(&out)?, p, p.new_value)?;
    Ok(out)
}

pub fn plan(path: &Path, relative: &str, e: &Edit) -> Result<Plan> {
    if e.expected_name.is_empty()
        || e.expected_name.len() > 256
        || e.expected_name.contains('\0')
        || e.expected_value == e.new_value
    {
        bail!("Expected exact object name and distinct typed values");
    }
    let source = change_plan::fingerprint(path)?;
    if source.sha256 != e.expected_source_sha256 {
        bail!("Source fingerprint mismatch");
    }
    let mut f = vpx::open(path)?;
    if f.read_gamedata()?.locked.unwrap_or(0) & 1 != 0 {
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
        bail!("Stored typed value differs from expected value");
    }
    let raw = apply_property::read_item_at(path, e.index)?;
    let mut p = Plan {
        schema_version: 1,
        plan_id: String::new(),
        operation: "preview_typed_object_property_replace".into(),
        source_path: relative.into(),
        source,
        index: e.index,
        item_name: item.name().into(),
        item_type: item.type_name(),
        field: e.field,
        old_value: e.expected_value,
        new_value: e.new_value,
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
    let mut bytes = b"vpx-mcp-typed-object-property-v1\0".to_vec();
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
            expected_value: p.old_value,
            new_value: p.new_value,
        },
    )?;
    if &rebuilt != p {
        bail!("Typed property plan differs from recomputed preview");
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
        && verify_item(&item, p, p.new_value).is_ok())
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
        bail!("Unexpected typed property side effects");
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
        serde_json::json!({"schema_version":1,"operation":"typed_object_property_replace","plan_id":p.plan_id,
        "output_name":name,"source":p.source,"output":output,"index":p.index,"item_name":p.item_name,
        "field":p.field,"old_value":p.old_value,"new_value":p.new_value,
        "unchanged_other_streams":streams.len(),"gamedata_unchanged":true,"source_unchanged":true,
        "mac_verified":true,"runtime_tested":false}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use vpin::vpx::gameitem::{flipper::Flipper, light::Light, textbox::TextBox};

    #[test]
    fn typed_payload_preserves_color_reserved_byte_and_refuses_noncanonical_bool() -> Result<()> {
        fn raw(tag: &[u8; 4], bytes: [u8; 4]) -> Vec<u8> {
            [
                0u32.to_le_bytes().as_slice(),
                &8u32.to_le_bytes(),
                tag,
                &bytes,
                &4u32.to_le_bytes(),
                b"ENDB",
            ]
            .concat()
        }
        let rgb = raw(b"COLR", [1, 2, 3, 255]);
        let changed = patch_payload(
            &rgb,
            Field::LightColor,
            Value::Rgb([1, 2, 3]),
            Value::Rgb([4, 5, 6]),
        )?;
        assert_eq!(changed, raw(b"COLR", [4, 5, 6, 255]));
        let flag = raw(b"VSBL", [1, 0, 0, 0]);
        assert_eq!(
            patch_payload(
                &flag,
                Field::FlipperVisible,
                Value::Bool(true),
                Value::Bool(false)
            )?,
            raw(b"VSBL", [0, 0, 0, 0])
        );
        assert!(
            patch_payload(
                &raw(b"VSBL", [2, 0, 0, 0]),
                Field::FlipperVisible,
                Value::Bool(true),
                Value::Bool(false)
            )
            .is_err()
        );
        assert!(
            patch_payload(
                &flag,
                Field::FlipperVisible,
                Value::Bool(true),
                Value::Rgb([1, 2, 3])
            )
            .is_err()
        );
        assert_eq!(serde_json::from_str::<Value>("1")?, Value::Integer(1));
        assert!(
            patch_payload(
                &raw(b"TMIN", 100i32.to_le_bytes()),
                Field::TimerInterval,
                Value::Integer(100),
                Value::Integer(0)
            )
            .is_err()
        );
        assert_eq!(
            patch_payload(
                &raw(b"TMIN", 100i32.to_le_bytes()),
                Field::TimerInterval,
                Value::Integer(100),
                Value::Integer(500)
            )?,
            raw(b"TMIN", 500i32.to_le_bytes())
        );
        assert!(serde_json::from_str::<Value>("[256,0,0]").is_err());
        Ok(())
    }

    #[test]
    fn timer_interval_and_enabled_are_exact_typed_edits() -> Result<()> {
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut t = vpx::read(&path)?;
        let mut timer = vpx::gameitem::timer::Timer::default();
        timer.name = "Clock".into();
        timer.timer.interval = 100;
        timer.timer.is_enabled = false;
        t.add_game_item(GameItemEnum::Timer(timer));
        vpx::write(&path, &t)?;
        let before = change_plan::fingerprint(&path)?;
        for (field, old, new, name) in [
            (
                Field::TimerInterval,
                Value::Integer(100),
                Value::Integer(250),
                "interval.vpx",
            ),
            (
                Field::TimerEnabled,
                Value::Bool(false),
                Value::Bool(true),
                "enabled.vpx",
            ),
        ] {
            let p = plan(
                &path,
                "source.vpx",
                &Edit {
                    expected_source_sha256: before.sha256.clone(),
                    index: 0,
                    expected_name: "Clock".into(),
                    field,
                    expected_value: old,
                    new_value: new,
                },
            )?;
            apply(src.path(), out.path(), name, &p, |_| Ok(()))?;
            assert!(matches_plan(&out.path().join(name), &p)?);
        }
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }

    #[test]
    fn text_box_boolean_and_rgb_edits_preserve_other_records() -> Result<()> {
        let root = tempfile::tempdir()?;
        let output = tempfile::tempdir()?;
        let path = root.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        let mut textbox = TextBox::default();
        textbox.name = "Caption".into();
        textbox.is_dmd = Some(false);
        table.add_game_item(GameItemEnum::TextBox(textbox));
        vpx::write(&path, &table)?;
        let before = change_plan::fingerprint(&path)?;
        let raw = apply_property::read_item_at(&path, 0)?;
        let item = vpx::gameitem::read(&raw)?;
        let eligible: Vec<_> = editable_fields(&item, &raw, true)
            .into_iter()
            .filter(|field| field.eligible_for_preview)
            .map(|field| field.field)
            .collect();
        for field in [
            Field::TextBoxTransparent,
            Field::TextBoxIsDmd,
            Field::TextBoxFontColor,
            Field::TextBoxBackColor,
        ] {
            assert!(eligible.contains(&field));
        }

        for (field, old_value, new_value, name) in [
            (
                Field::TextBoxTransparent,
                Value::Bool(false),
                Value::Bool(true),
                "transparent.vpx",
            ),
            (
                Field::TextBoxIsDmd,
                Value::Bool(false),
                Value::Bool(true),
                "dmd.vpx",
            ),
            (
                Field::TextBoxFontColor,
                Value::Rgb([255, 255, 255]),
                Value::Rgb([1, 2, 3]),
                "font-color.vpx",
            ),
            (
                Field::TextBoxBackColor,
                Value::Rgb([0, 0, 0]),
                Value::Rgb([4, 5, 6]),
                "background-color.vpx",
            ),
        ] {
            let p = plan(
                &path,
                "source.vpx",
                &Edit {
                    expected_source_sha256: before.sha256.clone(),
                    index: 0,
                    expected_name: "Caption".into(),
                    field,
                    expected_value: old_value,
                    new_value,
                },
            )?;
            assert_eq!(validate_plan(&path, "source.vpx", &p)?.plan_id, p.plan_id);
            apply(root.path(), output.path(), name, &p, |_| Ok(()))?;
            assert!(matches_plan(&output.path().join(name), &p)?);
        }
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }

    #[test]
    fn reviewed_boolean_and_rgb_copy_preserve_source_and_reject_tampering() -> Result<()> {
        let root = tempfile::tempdir()?;
        let output = tempfile::tempdir()?;
        let path = root.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        let mut flipper = Flipper::default();
        flipper.name = "Left".into();
        flipper.is_locked = false;
        flipper.is_visible = true;
        let mut light = Light::default();
        light.name = "Lamp".into();
        light.is_locked = false;
        light.drag_points.clear();
        let old_rgb = Value::Rgb([light.color.r, light.color.g, light.color.b]);
        table.add_game_item(GameItemEnum::Flipper(flipper));
        table.add_game_item(GameItemEnum::Light(light));
        vpx::write(&path, &table)?;
        let before = change_plan::fingerprint(&path)?;
        for (index, name, field, old_value, new_value) in [
            (
                0,
                "Left",
                Field::FlipperVisible,
                Value::Bool(true),
                Value::Bool(false),
            ),
            (1, "Lamp", Field::LightColor, old_rgb, Value::Rgb([1, 2, 3])),
        ] {
            let edit = Edit {
                expected_source_sha256: before.sha256.clone(),
                index,
                expected_name: name.into(),
                field,
                expected_value: old_value,
                new_value,
            };
            let p = plan(&path, "source.vpx", &edit)?;
            assert_eq!(validate_plan(&path, "source.vpx", &p)?.plan_id, p.plan_id);
            let mut bad = p.clone();
            bad.proposed_stream_bytes += 1;
            assert!(validate_plan(&path, "source.vpx", &bad).is_err());
            let filename = format!("edited{index}.vpx");
            let receipt = apply(root.path(), output.path(), &filename, &p, |_| Ok(()))?;
            assert_eq!(receipt["mac_verified"], true);
            assert!(matches_plan(&output.path().join(&filename), &p)?);
            assert!(apply(root.path(), output.path(), &filename, &p, |_| Ok(())).is_err());
            assert_eq!(change_plan::fingerprint(&path)?, before);
        }
        Ok(())
    }
}
