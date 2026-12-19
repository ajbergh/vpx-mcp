//! Conservative append-only creation. Generate one default item in a private
//! minimal table using the pinned VPin writer; never serialize the source.
use crate::{
    apply_plan, apply_property,
    change_plan::{self, Fingerprint, PlanValidation},
    table_plan,
};
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use vpin::vpx::{
    self,
    gameitem::{
        GameItemEnum, bumper::Bumper, decal::Decal, flipper::Flipper, gate::Gate,
        hittarget::HitTarget, kicker::Kicker, light::Light, plunger::Plunger, primitive::Primitive,
        spinner::Spinner, textbox::TextBox, timer::Timer,
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Flipper,
    Bumper,
    Kicker,
    Light,
    Plunger,
    Spinner,
    Gate,
    Primitive,
    Wall,
    Ramp,
    Rubber,
    Trigger,
    Flasher,
    HitTarget,
    Timer,
    Decal,
    TextBox,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub expected_source_sha256: String,
    pub kind: Kind,
    pub name: String,
    pub x: f32,
    pub y: f32,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DuplicateEdit {
    pub expected_source_sha256: String,
    pub index: usize,
    pub expected_name: String,
    pub name: String,
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DuplicateOrigin {
    pub index: usize,
    pub name: String,
    pub stream_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub schema_version: u32,
    pub plan_id: String,
    pub operation: String,
    pub source_path: String,
    pub source: Fingerprint,
    pub kind: Kind,
    pub item_name: String,
    pub item_type: String,
    pub x: f32,
    pub y: f32,
    pub new_index: usize,
    pub original_item_count: u32,
    pub version: u32,
    pub new_stream_sha256: String,
    pub new_stream_bytes: usize,
    pub apply_enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duplicate_origin: Option<DuplicateOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geometry: Option<crate::geometry::Shape>,
}
pub(crate) fn item_path(index: usize) -> PathBuf {
    PathBuf::from(std::path::MAIN_SEPARATOR_STR)
        .join("GameStg")
        .join(format!("GameItem{index}"))
}
const TEXTBOX_WIDTH: f32 = 100.0;
const TEXTBOX_HEIGHT: f32 = 50.0;
const BACKDROP_WIDTH: f32 = 1000.0;
const BACKDROP_HEIGHT: f32 = 750.0;
fn valid_name(s: &str) -> bool {
    // Restrictive script-friendly identifier; no claim of VBScript namespace
    // or runtime uniqueness beyond existing stored items and collections.
    !s.is_empty()
        && s.len() <= 31
        && s.as_bytes()[0].is_ascii_alphabetic()
        && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}
pub(crate) fn generate(
    kind: Kind,
    name: &str,
    x: f32,
    y: f32,
    version: u32,
) -> Result<(u32, String, Vec<u8>)> {
    if !matches!(version, 1072 | 1080) {
        bail!("Unsupported object authoring format");
    }
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("template.vpx");
    vpx::new_minimal_vpx(&path)?;
    let mut table = vpx::read(&path)?;
    table.version = vpx::version::Version::new(version);
    let item = match kind {
        Kind::Flipper => {
            let mut v = Flipper::default();
            v.name = name.into();
            v.center.x = x;
            v.center.y = y;
            GameItemEnum::Flipper(v)
        }
        Kind::Bumper => {
            let mut v = Bumper::default();
            v.name = name.into();
            v.center.x = x;
            v.center.y = y;
            GameItemEnum::Bumper(v)
        }
        Kind::Kicker => {
            let mut v = Kicker::default();
            v.name = name.into();
            v.center.x = x;
            v.center.y = y;
            GameItemEnum::Kicker(v)
        }
        Kind::Light => {
            let mut v = Light::default();
            v.name = name.into();
            v.center.x = x;
            v.center.y = y;
            GameItemEnum::Light(v)
        }
        Kind::Plunger => {
            let mut v = Plunger::default();
            v.name = name.into();
            v.center.x = x;
            v.center.y = y;
            GameItemEnum::Plunger(v)
        }
        Kind::Spinner => {
            let mut v = Spinner::default();
            v.name = name.into();
            v.center.x = x;
            v.center.y = y;
            GameItemEnum::Spinner(v)
        }
        Kind::Gate => {
            let mut v = Gate::default();
            v.name = name.into();
            v.center.x = x;
            v.center.y = y;
            GameItemEnum::Gate(v)
        }
        Kind::Primitive => {
            let mut v = Primitive::default();
            v.name = name.into();
            v.position.x = x;
            v.position.y = y;
            GameItemEnum::Primitive(Box::new(v))
        }
        Kind::HitTarget => {
            let mut v = HitTarget::default();
            v.name = name.into();
            v.position.x = x;
            v.position.y = y;
            GameItemEnum::HitTarget(v)
        }
        Kind::Timer => {
            let mut v = Timer::default();
            v.name = name.into();
            v.center.x = x;
            v.center.y = y;
            v.timer.is_enabled = false;
            v.timer.interval = 100;
            GameItemEnum::Timer(v)
        }
        Kind::Decal => {
            let mut v = Decal::default();
            v.name = name.into();
            v.center.x = x;
            v.center.y = y;
            GameItemEnum::Decal(v)
        }
        Kind::TextBox => {
            let mut v = TextBox::default();
            v.name = name.into();
            v.ver1.x = x;
            v.ver1.y = y;
            v.ver2.x = x + TEXTBOX_WIDTH;
            v.ver2.y = y + TEXTBOX_HEIGHT;
            GameItemEnum::TextBox(v)
        }
        _ => bail!("Geometry kinds require the control-point planner"),
    };
    let item_type = item.type_name();
    table.add_game_item(item);
    vpx::write(&path, &table)?;
    let raw = apply_property::read_item_at(&path, 0)?;
    let version = vpx::open(&path)?.read_version()?.u32();
    if !matches_item(&vpx::gameitem::read(&raw)?, kind, name, x, y) {
        bail!("Generated object readback mismatch");
    }
    Ok((version, item_type, raw))
}
pub(crate) fn matches_item(item: &GameItemEnum, kind: Kind, name: &str, x: f32, y: f32) -> bool {
    if item.name() != name || item.is_locked() != Some(false) {
        return false;
    }
    if let (Kind::TextBox, GameItemEnum::TextBox(v)) = (kind, item) {
        return v.ver1.x.to_bits() == x.to_bits() && v.ver1.y.to_bits() == y.to_bits();
    }
    let (cx, cy) = match (kind, item) {
        (Kind::Flipper, GameItemEnum::Flipper(v)) => (v.center.x, v.center.y),
        (Kind::Bumper, GameItemEnum::Bumper(v)) => (v.center.x, v.center.y),
        (Kind::Kicker, GameItemEnum::Kicker(v)) => (v.center.x, v.center.y),
        (Kind::Light, GameItemEnum::Light(v)) => (v.center.x, v.center.y),
        (Kind::Plunger, GameItemEnum::Plunger(v)) => (v.center.x, v.center.y),
        (Kind::Spinner, GameItemEnum::Spinner(v)) => (v.center.x, v.center.y),
        (Kind::Gate, GameItemEnum::Gate(v)) => (v.center.x, v.center.y),
        (Kind::Primitive, GameItemEnum::Primitive(v)) => (v.position.x, v.position.y),
        (Kind::HitTarget, GameItemEnum::HitTarget(v)) => (v.position.x, v.position.y),
        (Kind::Timer, GameItemEnum::Timer(v)) if !v.backglass => (v.center.x, v.center.y),
        (Kind::Decal, GameItemEnum::Decal(v)) if !v.backglass => (v.center.x, v.center.y),
        (Kind::Wall, GameItemEnum::Wall(v)) if !v.drag_points.is_empty() => {
            (v.drag_points[0].x, v.drag_points[0].y)
        }
        (Kind::Ramp, GameItemEnum::Ramp(v)) if !v.drag_points.is_empty() => {
            (v.drag_points[0].x, v.drag_points[0].y)
        }
        (Kind::Rubber, GameItemEnum::Rubber(v)) if !v.drag_points.is_empty() => {
            (v.drag_points[0].x, v.drag_points[0].y)
        }
        (Kind::Trigger, GameItemEnum::Trigger(v))
            if !v.drag_points.is_empty()
                && matches!(v.shape, vpin::vpx::gameitem::trigger::TriggerShape::None)
                && !v.is_visible =>
        {
            (v.center.x, v.center.y)
        }
        (Kind::Flasher, GameItemEnum::Flasher(v))
            if crate::geometry::supported_flasher(v) && !v.drag_points.is_empty() =>
        {
            (v.drag_points[0].x, v.drag_points[0].y)
        }
        _ => return false,
    };
    cx.to_bits() == x.to_bits() && cy.to_bits() == y.to_bits()
}
pub fn plan(path: &Path, relative: &str, edit: &Edit) -> Result<Plan> {
    plan_internal(path, relative, edit, None, None)
}
pub fn plan_geometry(path: &Path, relative: &str, e: &crate::geometry::Edit) -> Result<Plan> {
    e.geometry.validate()?;
    let (x, y) = e.geometry.anchor();
    plan_internal(
        path,
        relative,
        &Edit {
            expected_source_sha256: e.expected_source_sha256.clone(),
            kind: e.geometry.kind(),
            name: e.name.clone(),
            x,
            y,
        },
        Some(&e.geometry),
        None,
    )
}
fn plan_internal(
    path: &Path,
    relative: &str,
    edit: &Edit,
    geometry: Option<&crate::geometry::Shape>,
    generated_override: Option<(u32, String, Vec<u8>)>,
) -> Result<Plan> {
    if !valid_name(&edit.name) || !edit.x.is_finite() || !edit.y.is_finite() {
        bail!("Invalid name or position");
    }
    let source = change_plan::fingerprint(path)?;
    if source.sha256 != edit.expected_source_sha256 {
        bail!("Source fingerprint mismatch");
    }
    let mut file = vpx::open(path)?;
    let version = file.read_version()?.u32();
    let data = file.read_gamedata()?;
    if data.locked.unwrap_or(0) & 1 != 0 {
        bail!("Table is editor-locked");
    }
    let bounds = if edit.kind == Kind::TextBox {
        (0.0, BACKDROP_WIDTH, 0.0, BACKDROP_HEIGHT)
    } else {
        (data.left, data.right, data.top, data.bottom)
    };
    if !(bounds.0..=bounds.1).contains(&edit.x) || !(bounds.2..=bounds.3).contains(&edit.y) {
        bail!("Object position anchor must be within its supported coordinate bounds");
    }
    if edit.kind == Kind::TextBox && generated_override.is_none() {
        let opposite = (edit.x + TEXTBOX_WIDTH, edit.y + TEXTBOX_HEIGHT);
        if [opposite.0, opposite.1].iter().any(|v| !v.is_finite())
            || !(bounds.0..=bounds.1).contains(&opposite.0)
            || !(bounds.2..=bounds.3).contains(&opposite.1)
        {
            bail!("Text-box rectangle must remain within the 1000x750 backdrop bounds");
        }
    }
    if let Some(shape) = geometry {
        if shape.points().iter().any(|p| {
            !(data.left..=data.right).contains(&p.x) || !(data.top..=data.bottom).contains(&p.y)
        }) {
            bail!("Every control point must be within stored playfield bounds");
        }
    }
    let items = file.read_gameitems()?;
    if items.len() != data.gameitems_size as usize || items.len() >= 10000 {
        bail!("Unsupported game-item count");
    }
    if items
        .iter()
        .any(|i| i.name().eq_ignore_ascii_case(&edit.name))
        || file
            .read_collections()?
            .iter()
            .any(|c| c.name.eq_ignore_ascii_case(&edit.name))
    {
        bail!("Object or collection name already exists");
    }
    let (raw, streams) = apply_plan::snapshot(path)?;
    let prefix = PathBuf::from(std::path::MAIN_SEPARATOR_STR).join("GameStg");
    let slot_count = streams
        .keys()
        .filter(|p| {
            p.parent() == Some(prefix.as_path())
                && p.file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.to_ascii_lowercase().starts_with("gameitem"))
        })
        .count();
    if slot_count != items.len() || (0..items.len()).any(|i| !streams.contains_key(&item_path(i))) {
        bail!("Noncanonical game-item stream slots");
    }
    table_plan::patch_u32(&raw, b"SEDT", data.gameitems_size, data.gameitems_size + 1)?;
    let (generated_version, item_type, generated) = match (geometry, generated_override) {
        (_, Some(raw)) => raw,
        (Some(shape), None) => crate::geometry::generate(shape, &edit.name, version)?,
        (None, None) => generate(edit.kind, &edit.name, edit.x, edit.y, version)?,
    };
    if generated_version != version {
        bail!("Source format version differs from pinned default authoring template");
    }
    if change_plan::fingerprint(path)? != source {
        bail!("Source changed during planning");
    }
    let mut p = Plan {
        schema_version: 1,
        plan_id: String::new(),
        operation: if geometry.is_some() {
            "preview_geometry_append"
        } else {
            "preview_item_append"
        }
        .into(),
        source_path: relative.into(),
        source,
        kind: edit.kind,
        item_name: edit.name.clone(),
        item_type,
        x: edit.x,
        y: edit.y,
        new_index: items.len(),
        original_item_count: data.gameitems_size,
        version,
        new_stream_sha256: change_plan::sha(&generated),
        new_stream_bytes: generated.len(),
        apply_enabled: false,
        duplicate_origin: None,
        geometry: geometry.cloned(),
    };
    let mut bytes = if geometry.is_some() {
        b"vpx-mcp-geometry-append-v1\0".to_vec()
    } else {
        b"vpx-mcp-item-append-v1\0".to_vec()
    };
    bytes.extend(serde_json::to_vec(&p)?);
    p.plan_id = change_plan::sha(&bytes);
    Ok(p)
}
/// Clone the exact stored simple item, changing only its explicit name and
/// center. Refuse scripted or grouped sources until dependency analysis can
/// establish stronger guarantees.
fn duplicate_stream(
    path: &Path,
    index: usize,
    expected_name: &str,
    name: &str,
    x: f32,
    y: f32,
) -> Result<(Kind, String, Vec<u8>, String)> {
    if !valid_name(expected_name) || !valid_name(name) || !x.is_finite() || !y.is_finite() {
        bail!("Invalid duplicate identity or position");
    }
    let mut f = vpx::open(path)?;
    let data = f.read_gamedata()?;
    if !data.code.string.trim().is_empty() {
        bail!("Initial duplication requires an empty script");
    }
    let items = f.read_gameitems()?;
    let item = items
        .get(index)
        .context("Original item index out of range")?;
    if item.name() != expected_name
        || item.is_locked() != Some(false)
        || items
            .iter()
            .filter(|i| i.name().eq_ignore_ascii_case(expected_name))
            .count()
            != 1
    {
        bail!("Original item identity ambiguous or locked");
    }
    if item.part_group_name().is_some_and(|n| !n.is_empty())
        || f.read_collections()?.iter().any(|c| {
            c.items
                .iter()
                .any(|n| n.eq_ignore_ascii_case(expected_name))
        })
    {
        bail!("Grouped or collected item duplication is unsupported");
    }
    let (kind, center) = match item {
        GameItemEnum::Flipper(v) => (Kind::Flipper, (v.center.x, v.center.y)),
        GameItemEnum::Bumper(v) => (Kind::Bumper, (v.center.x, v.center.y)),
        GameItemEnum::Kicker(v) => (Kind::Kicker, (v.center.x, v.center.y)),
        GameItemEnum::Plunger(v) => (Kind::Plunger, (v.center.x, v.center.y)),
        GameItemEnum::Spinner(v) => (Kind::Spinner, (v.center.x, v.center.y)),
        GameItemEnum::Gate(v) => (Kind::Gate, (v.center.x, v.center.y)),
        GameItemEnum::Light(v) if !v.is_backglass => (Kind::Light, (v.center.x, v.center.y)),
        GameItemEnum::Primitive(v) => (Kind::Primitive, (v.position.x, v.position.y)),
        GameItemEnum::HitTarget(v) => (Kind::HitTarget, (v.position.x, v.position.y)),
        GameItemEnum::TextBox(v) => (Kind::TextBox, (v.ver1.x, v.ver1.y)),
        GameItemEnum::Timer(v) if !v.backglass => (Kind::Timer, (v.center.x, v.center.y)),
        GameItemEnum::Decal(v) if !v.backglass => (Kind::Decal, (v.center.x, v.center.y)),
        GameItemEnum::Wall(v) if !v.drag_points.is_empty() => {
            (Kind::Wall, (v.drag_points[0].x, v.drag_points[0].y))
        }
        GameItemEnum::Ramp(v) if !v.drag_points.is_empty() => {
            (Kind::Ramp, (v.drag_points[0].x, v.drag_points[0].y))
        }
        GameItemEnum::Rubber(v) if !v.drag_points.is_empty() => {
            (Kind::Rubber, (v.drag_points[0].x, v.drag_points[0].y))
        }
        GameItemEnum::Trigger(v)
            if !v.drag_points.is_empty()
                && matches!(v.shape, vpin::vpx::gameitem::trigger::TriggerShape::None)
                && !v.is_visible =>
        {
            (Kind::Trigger, (v.center.x, v.center.y))
        }
        GameItemEnum::Flasher(v)
            if crate::geometry::supported_flasher(v) && !v.drag_points.is_empty() =>
        {
            (Kind::Flasher, (v.drag_points[0].x, v.drag_points[0].y))
        }
        _ => bail!("Unsupported duplication type or empty geometry"),
    };
    if !center.0.is_finite() || !center.1.is_finite() {
        bail!("Nonfinite original center");
    }
    let raw = apply_property::read_item_at(path, index)?;
    let hash = change_plan::sha(&raw);
    let renamed = crate::item_patch::wide_string(&raw, b"NAME", expected_name, name)?;
    let result = if matches!(
        kind,
        Kind::Wall | Kind::Ramp | Kind::Rubber | Kind::Trigger | Kind::Flasher
    ) || matches!(item,GameItemEnum::Light(v) if !v.drag_points.is_empty())
    {
        crate::geometry_edit::translate(
            &renamed,
            x,
            y,
            (data.left, data.right, data.top, data.bottom),
        )?
    } else if let GameItemEnum::Primitive(v) = item {
        crate::item_patch::position_xy(
            &renamed,
            (v.position.x, v.position.y, v.position.z),
            (x, y),
        )?
    } else if let GameItemEnum::HitTarget(v) = item {
        crate::item_patch::position_xy(
            &renamed,
            (v.position.x, v.position.y, v.position.z),
            (x, y),
        )?
    } else if let GameItemEnum::TextBox(v) = item {
        let delta = (x - v.ver1.x, y - v.ver1.y);
        let opposite = (v.ver2.x + delta.0, v.ver2.y + delta.1);
        if [delta.0, delta.1, opposite.0, opposite.1]
            .iter()
            .any(|value| !value.is_finite())
            || !(0.0..=BACKDROP_WIDTH).contains(&x)
            || !(0.0..=BACKDROP_HEIGHT).contains(&y)
            || !(0.0..=BACKDROP_WIDTH).contains(&opposite.0)
            || !(0.0..=BACKDROP_HEIGHT).contains(&opposite.1)
        {
            bail!("Translated text-box rectangle must remain within the 1000x750 backdrop bounds");
        }
        crate::item_patch::textbox_origin(&renamed, (v.ver1.x, v.ver1.y), (x, y))?
    } else {
        crate::item_patch::center(&renamed, center, (x, y))?
    };
    if !matches_item(&vpx::gameitem::read(&result)?, kind, name, x, y) {
        bail!("Duplicate typed readback failed");
    }
    Ok((kind, item.type_name(), result, hash))
}
pub fn plan_duplicate(path: &Path, relative: &str, e: &DuplicateEdit) -> Result<Plan> {
    let before = change_plan::fingerprint(path)?;
    if before.sha256 != e.expected_source_sha256 {
        bail!("Source fingerprint mismatch");
    }
    let (kind, item_type, raw, hash) =
        duplicate_stream(path, e.index, &e.expected_name, &e.name, e.x, e.y)?;
    let edit = Edit {
        expected_source_sha256: e.expected_source_sha256.clone(),
        kind,
        name: e.name.clone(),
        x: e.x,
        y: e.y,
    };
    let mut p = if matches!(
        kind,
        Kind::Wall | Kind::Ramp | Kind::Rubber | Kind::Trigger | Kind::Flasher | Kind::TextBox
    ) {
        let version = vpx::open(path)?.read_version()?.u32();
        if version != 1072 && version != 1080 {
            bail!("Unsupported geometry duplication format");
        }
        plan_internal(
            path,
            relative,
            &edit,
            None,
            Some((version, item_type.clone(), raw.clone())),
        )?
    } else {
        plan(path, relative, &edit)?
    };
    if p.source != before || p.item_type != item_type {
        bail!("Source or item type changed");
    }
    p.operation = "preview_item_duplicate".into();
    p.duplicate_origin = Some(DuplicateOrigin {
        index: e.index,
        name: e.expected_name.clone(),
        stream_sha256: hash,
    });
    p.new_stream_sha256 = change_plan::sha(&raw);
    p.new_stream_bytes = raw.len();
    p.plan_id.clear();
    let mut bytes = b"vpx-mcp-item-duplicate-v1\0".to_vec();
    bytes.extend(serde_json::to_vec(&p)?);
    p.plan_id = change_plan::sha(&bytes);
    if change_plan::fingerprint(path)? != before {
        bail!("Source changed during duplication preview");
    }
    Ok(p)
}
pub(crate) fn generate_for_plan(path: &Path, p: &Plan) -> Result<(u32, String, Vec<u8>)> {
    if let Some(shape) = &p.geometry {
        return crate::geometry::generate(shape, &p.item_name, p.version);
    }
    match &p.duplicate_origin {
        None => generate(p.kind, &p.item_name, p.x, p.y, p.version),
        Some(origin) => {
            let (kind, item_type, raw, hash) =
                duplicate_stream(path, origin.index, &origin.name, &p.item_name, p.x, p.y)?;
            if kind != p.kind || hash != origin.stream_sha256 {
                bail!("Original duplicate stream changed");
            }
            Ok((vpx::open(path)?.read_version()?.u32(), item_type, raw))
        }
    }
}

pub fn validate_plan(path: &Path, relative: &str, p: &Plan) -> Result<PlanValidation> {
    if p.schema_version != 1 || p.source_path != relative || p.apply_enabled {
        bail!("Unsupported item append plan");
    }
    let rebuilt = match (p.operation.as_str(), &p.duplicate_origin, &p.geometry) {
        ("preview_geometry_append", None, Some(shape)) => plan_geometry(
            path,
            relative,
            &crate::geometry::Edit {
                expected_source_sha256: p.source.sha256.clone(),
                name: p.item_name.clone(),
                geometry: shape.clone(),
            },
        )?,
        ("preview_item_append", None, None) => plan(
            path,
            relative,
            &Edit {
                expected_source_sha256: p.source.sha256.clone(),
                kind: p.kind,
                name: p.item_name.clone(),
                x: p.x,
                y: p.y,
            },
        )?,
        ("preview_item_duplicate", Some(origin), None) => plan_duplicate(
            path,
            relative,
            &DuplicateEdit {
                expected_source_sha256: p.source.sha256.clone(),
                index: origin.index,
                expected_name: origin.name.clone(),
                name: p.item_name.clone(),
                x: p.x,
                y: p.y,
            },
        )?,
        _ => bail!("Unsupported item append operation"),
    };
    if serde_json::to_vec(&rebuilt)? != serde_json::to_vec(p)? {
        bail!("Item append plan differs from recomputed preview");
    }
    Ok(PlanValidation {
        schema_version: 1,
        plan_id: rebuilt.plan_id,
        source: rebuilt.source,
        status: "matches_current_source_preview_only".into(),
        apply_enabled: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn duplicate_preserves_original_stream_and_nondefault_physics() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut t = vpx::read(&path)?;
        let mut f = Flipper::default();
        f.name = "Original".into();
        f.strength = 2700.0;
        t.add_game_item(GameItemEnum::Flipper(f));
        vpx::write(&path, &t)?;
        let source = change_plan::fingerprint(&path)?;
        let e = DuplicateEdit {
            expected_source_sha256: source.sha256.clone(),
            index: 0,
            expected_name: "Original".into(),
            name: "CopyOfOriginal".into(),
            x: 100.0,
            y: 200.0,
        };
        let p = plan_duplicate(&path, "source.vpx", &e)?;
        assert_eq!(validate_plan(&path, "source.vpx", &p)?.plan_id, p.plan_id);
        let (_, _, raw) = generate_for_plan(&path, &p)?;
        let GameItemEnum::Flipper(copy) = vpx::gameitem::read(&raw)? else {
            bail!("Wrong type")
        };
        assert_eq!(copy.strength, 2700.0);
        assert_eq!(copy.name, "CopyOfOriginal");
        assert_eq!(change_plan::fingerprint(&path)?, source);
        Ok(())
    }

    #[test]
    fn primitive_and_pointless_light_duplicate_preserve_nonposition_bytes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut t = vpx::read(&path)?;
        let mut p = Primitive::default();
        p.name = "OriginalPrimitive".into();
        p.position.x = 100.0;
        p.position.y = 200.0;
        p.position.z = 23.0;
        p.elasticity = 0.7;
        let mut l = Light::default();
        l.name = "OriginalLight".into();
        l.center.x = 110.0;
        l.center.y = 210.0;
        l.drag_points.clear();
        l.intensity = 12.0;
        t.add_game_item(GameItemEnum::Primitive(Box::new(p)));
        t.add_game_item(GameItemEnum::Light(l));
        vpx::write(&path, &t)?;
        let before = change_plan::fingerprint(&path)?;
        for (index, name) in ["OriginalPrimitive", "OriginalLight"].iter().enumerate() {
            let edit = DuplicateEdit {
                expected_source_sha256: before.sha256.clone(),
                index,
                expected_name: (*name).into(),
                name: "Clone".into(),
                x: 300.0,
                y: 400.0,
            };
            let plan = plan_duplicate(&path, "source.vpx", &edit)?;
            let (_, _, raw) = generate_for_plan(&path, &plan)?;
            let renamed = crate::item_patch::wide_string(&raw, b"NAME", "Clone", name)?;
            let reversed = if index == 0 {
                crate::item_patch::position_xy(&renamed, (300.0, 400.0, 23.0), (100.0, 200.0))?
            } else {
                crate::item_patch::center(&renamed, (300.0, 400.0), (110.0, 210.0))?
            };
            assert_eq!(reversed, apply_property::read_item_at(&path, index)?);
            assert_eq!(
                validate_plan(&path, "source.vpx", &plan)?.plan_id,
                plan.plan_id
            );
        }
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }
    #[test]
    fn geometry_duplicate_translates_all_points_and_preserves_other_bytes() -> Result<()> {
        use crate::geometry::{Point, Shape};
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut t = vpx::read(&path)?;
        let s = Shape::Wall {
            points: vec![
                Point { x: 100.0, y: 100.0 },
                Point { x: 200.0, y: 100.0 },
                Point { x: 200.0, y: 200.0 },
            ],
            height_bottom: 0.0,
            height_top: 50.0,
            collidable: true,
        };
        t.add_game_item(s.item("WallOriginal"));
        vpx::write(&path, &t)?;
        let before = change_plan::fingerprint(&path)?;
        let e = DuplicateEdit {
            expected_source_sha256: before.sha256.clone(),
            index: 0,
            expected_name: "WallOriginal".into(),
            name: "WallClone".into(),
            x: 300.0,
            y: 400.0,
        };
        let p = plan_duplicate(&path, "source.vpx", &e)?;
        let (_, _, raw) = generate_for_plan(&path, &p)?;
        let GameItemEnum::Wall(v) = vpx::gameitem::read(&raw)? else {
            bail!("Wrong clone type")
        };
        assert_eq!((v.drag_points[1].x, v.drag_points[1].y), (400.0, 400.0));
        let renamed = crate::item_patch::wide_string(&raw, b"NAME", "WallClone", "WallOriginal")?;
        let reversed =
            crate::geometry_edit::translate(&renamed, 100.0, 100.0, (0.0, 1000.0, 0.0, 2000.0))?;
        assert_eq!(reversed, apply_property::read_item_at(&path, 0)?);
        assert_eq!(validate_plan(&path, "source.vpx", &p)?.plan_id, p.plan_id);
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }
    #[test]
    fn expanded_duplicate_preserves_all_nonidentity_records() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut t = vpx::read(&path)?;
        let mut a = Plunger::default();
        a.name = "OriginalPlunger".into();
        a.stroke = 77.0;
        let mut b = Spinner::default();
        b.name = "OriginalSpinner".into();
        b.length = 55.0;
        let mut c = Gate::default();
        c.name = "OriginalGate".into();
        c.length = 66.0;
        for item in [
            GameItemEnum::Plunger(a),
            GameItemEnum::Spinner(b),
            GameItemEnum::Gate(c),
        ] {
            t.add_game_item(item);
        }
        vpx::write(&path, &t)?;
        let before = change_plan::fingerprint(&path)?;
        for (index, name) in ["OriginalPlunger", "OriginalSpinner", "OriginalGate"]
            .iter()
            .enumerate()
        {
            let e = DuplicateEdit {
                expected_source_sha256: before.sha256.clone(),
                index,
                expected_name: (*name).into(),
                name: "ClonedItem".into(),
                x: 150.0,
                y: 250.0,
            };
            let p = plan_duplicate(&path, "source.vpx", &e)?;
            let (_, _, raw) = generate_for_plan(&path, &p)?;
            let original = apply_property::read_item_at(&path, index)?;
            let (x, y) = match vpx::gameitem::read(&original)? {
                GameItemEnum::Plunger(v) => (v.center.x, v.center.y),
                GameItemEnum::Spinner(v) => (v.center.x, v.center.y),
                GameItemEnum::Gate(v) => (v.center.x, v.center.y),
                _ => bail!("Unexpected source type"),
            };
            let renamed = crate::item_patch::wide_string(&raw, b"NAME", "ClonedItem", name)?;
            assert_eq!(
                crate::item_patch::center(&renamed, (150.0, 250.0), (x, y))?,
                original
            );
            assert_eq!(validate_plan(&path, "source.vpx", &p)?.plan_id, p.plan_id);
        }
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }
    #[test]
    fn format_1080_item_and_geometry_append_preserve_version_and_other_streams() -> Result<()> {
        use crate::geometry::{Point, Shape};
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let next = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut t = vpx::read(&path)?;
        t.version = vpx::version::Version::new(1080);
        vpx::write(&path, &t)?;
        let before = change_plan::fingerprint(&path)?;
        let p = plan(
            &path,
            "source.vpx",
            &Edit {
                expected_source_sha256: before.sha256.clone(),
                kind: Kind::Flipper,
                name: "Flipper1080".into(),
                x: 100.0,
                y: 200.0,
            },
        )?;
        assert_eq!(p.version, 1080);
        crate::apply_item::apply(src.path(), out.path(), "first.vpx", &p, |_| Ok(()))?;
        let first = out.path().join("first.vpx");
        assert!(crate::apply_item::matches_plan(&first, &p)?);
        let first_fp = change_plan::fingerprint(&first)?;
        let q = plan_geometry(
            &first,
            "first.vpx",
            &crate::geometry::Edit {
                expected_source_sha256: first_fp.sha256.clone(),
                name: "Wall1080".into(),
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
            },
        )?;
        crate::apply_item::apply(out.path(), next.path(), "second.vpx", &q, |_| Ok(()))?;
        let second = next.path().join("second.vpx");
        assert!(crate::apply_item::matches_plan(&second, &q)?);
        assert_eq!(vpx::open(&second)?.read_version()?.u32(), 1080);
        assert_eq!(
            apply_property::read_item_at(&first, 0)?,
            apply_property::read_item_at(&second, 0)?
        );
        assert_eq!(change_plan::fingerprint(&path)?, before);
        assert_eq!(change_plan::fingerprint(&first)?, first_fp);
        assert!(generate(Kind::Flipper, "Unsupported", 100.0, 100.0, 1090).is_err());
        Ok(())
    }
    #[test]
    fn new_simple_types_roundtrip_append_duplicate_and_remove() -> Result<()> {
        for kind in [Kind::HitTarget, Kind::Timer, Kind::Decal, Kind::TextBox] {
            let src = tempfile::tempdir()?;
            let a = tempfile::tempdir()?;
            let b = tempfile::tempdir()?;
            let c = tempfile::tempdir()?;
            let path = src.path().join("source.vpx");
            vpx::new_minimal_vpx(&path)?;
            let before = change_plan::fingerprint(&path)?;
            let p = plan(
                &path,
                "source.vpx",
                &Edit {
                    expected_source_sha256: before.sha256.clone(),
                    kind,
                    name: "Original".into(),
                    x: 100.0,
                    y: 200.0,
                },
            )?;
            crate::apply_item::apply(src.path(), a.path(), "created.vpx", &p, |_| Ok(()))?;
            let created = a.path().join("created.vpx");
            if kind == Kind::TextBox {
                let items = vpx::open(&created)?.read_gameitems()?;
                let GameItemEnum::TextBox(textbox) = &items[0] else {
                    bail!("Expected created text box");
                };
                assert_eq!((textbox.ver1.x, textbox.ver1.y), (100.0, 200.0));
                assert_eq!((textbox.ver2.x, textbox.ver2.y), (200.0, 250.0));
                let mut table = vpx::read(&created)?;
                let GameItemEnum::TextBox(textbox) = &mut table.gameitems[0] else {
                    bail!("Expected created text box");
                };
                textbox.ver2.x = 250.0;
                textbox.ver2.y = 280.0;
                vpx::write(&created, &table)?;
            }
            let original_raw = apply_property::read_item_at(&created, 0)?;
            let d = plan_duplicate(
                &created,
                "created.vpx",
                &DuplicateEdit {
                    expected_source_sha256: change_plan::fingerprint(&created)?.sha256,
                    index: 0,
                    expected_name: "Original".into(),
                    name: "Cloned".into(),
                    x: 300.0,
                    y: 400.0,
                },
            )?;
            crate::apply_item::apply(a.path(), b.path(), "cloned.vpx", &d, |_| Ok(()))?;
            let cloned = b.path().join("cloned.vpx");
            if kind == Kind::TextBox {
                let items = vpx::open(&cloned)?.read_gameitems()?;
                let GameItemEnum::TextBox(textbox) = &items[1] else {
                    bail!("Expected duplicated text box");
                };
                assert_eq!((textbox.ver1.x, textbox.ver1.y), (300.0, 400.0));
                assert_eq!((textbox.ver2.x, textbox.ver2.y), (450.0, 480.0));
            }
            let raw = apply_property::read_item_at(&cloned, 1)?;
            let renamed = crate::item_patch::wide_string(&raw, b"NAME", "Cloned", "Original")?;
            let cloned_item = vpx::gameitem::read(&raw)?;
            let restored = match &cloned_item {
                GameItemEnum::HitTarget(v) => crate::item_patch::position_xy(
                    &renamed,
                    (v.position.x, v.position.y, v.position.z),
                    (100.0, 200.0),
                )?,
                GameItemEnum::TextBox(v) => crate::item_patch::textbox_origin(
                    &renamed,
                    (v.ver1.x, v.ver1.y),
                    (100.0, 200.0),
                )?,
                _ => crate::item_patch::center(&renamed, (300.0, 400.0), (100.0, 200.0))?,
            };
            assert_eq!(restored, original_raw);
            assert_eq!(apply_property::read_item_at(&cloned, 0)?, original_raw);
            let q = crate::item_remove::plan(
                &cloned,
                "cloned.vpx",
                &crate::item_remove::Edit {
                    expected_source_sha256: change_plan::fingerprint(&cloned)?.sha256,
                    index: 1,
                    expected_name: "Cloned".into(),
                },
            )?;
            crate::item_remove::apply(b.path(), c.path(), "removed.vpx", &q, |_| Ok(()))?;
            assert!(crate::item_remove::matches_plan(
                &c.path().join("removed.vpx"),
                &q
            )?);
            assert_eq!(change_plan::fingerprint(&path)?, before);
        }
        Ok(())
    }
    #[test]
    fn deterministic_append_preview_for_each_kind() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let source = change_plan::fingerprint(&path)?;
        for kind in [
            Kind::Flipper,
            Kind::Bumper,
            Kind::Kicker,
            Kind::Light,
            Kind::Plunger,
            Kind::Spinner,
            Kind::Gate,
            Kind::Primitive,
            Kind::HitTarget,
            Kind::Timer,
            Kind::Decal,
            Kind::TextBox,
        ] {
            let mut e = Edit {
                expected_source_sha256: source.sha256.clone(),
                kind,
                name: "NewItem".into(),
                x: 100.0,
                y: 200.0,
            };
            let p = plan(&path, "source.vpx", &e)?;
            assert_eq!(validate_plan(&path, "source.vpx", &p)?.plan_id, p.plan_id);
            let mut changed = p.clone();
            changed.x = 200.0;
            assert!(validate_plan(&path, "source.vpx", &changed).is_err());
            e.x = -100000.0;
            assert!(plan(&path, "source.vpx", &e).is_err());
            if kind == Kind::TextBox {
                e.x = 950.0;
                assert!(plan(&path, "source.vpx", &e).is_err());
                e.x = 100.0;
                e.y = 725.0;
                assert!(plan(&path, "source.vpx", &e).is_err());
            }
        }
        assert_eq!(change_plan::fingerprint(&path)?, source);
        Ok(())
    }
}
