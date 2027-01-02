//! One-call object index with coordinates (C3 of the conversion workflow).
//!
//! The device join needs `(name, type, x, y)` for every game item. This reads
//! the same game items `vpx_get_game_item` uses and maps each type to one
//! uniform position definition, so a caller does not have to page through
//! property calls or write a BIFF parser.
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use vpin::vpx::{self, gameitem::GameItemEnum};

/// Default and maximum rows returned by one call.
pub const DEFAULT_LIMIT: usize = 2000;
pub const MAX_LIMIT: usize = 20_000;
/// Serialized size ceiling for one response.
const MAX_JSON: usize = 8 * 1024 * 1024;
/// Points returned per item when `include_points` is set.
const MAX_POINTS: usize = 512;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TableIdentity {
    /// File name of the indexed table.
    pub path: String,
    /// SHA-256 of the table file, lowercase hex.
    pub sha256: String,
    /// Playfield width in table units, when the table stores one.
    pub width: Option<f32>,
    /// Playfield height in table units, when the table stores one.
    pub height: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Counts {
    /// Game items in the table.
    pub total: usize,
    /// Rows returned by this call.
    pub returned: usize,
    /// Item count per type.
    pub by_type: BTreeMap<String, usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ItemRow {
    /// Stored game item index.
    pub index: usize,
    pub name: String,
    /// Item type, for example `Trigger` or `Light`.
    #[serde(rename = "type")]
    pub item_type: String,
    /// Pivot x in table units; null when the type has no single pivot.
    pub x: Option<f32>,
    /// Pivot y in table units; null when the type has no single pivot.
    pub y: Option<f32>,
    /// Stored Z coordinate in table units, where the type stores one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z: Option<f32>,
    /// Radius for round items (trigger, bumper, kicker, ball).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f32>,
    /// Rotation around z in degrees, when stored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<f32>,
    /// Bounding box `[min_x, min_y, max_x, max_y]` for shapes built from points.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounding_box: Option<[f32; 4]>,
    /// Editor layer name, or the numeric layer when unnamed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part_group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible: Option<bool>,
    /// Collections the item belongs to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub collections: Vec<String>,
    /// Selected raw stored properties for startup/automation checks: ball Z,
    /// kicker enabled/orientation, timer interval/enabled and light/flasher
    /// visibility state details.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub properties: BTreeMap<String, serde_json::Value>,
    /// Bounded drag points when `include_points` was requested.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub points: Option<Vec<[f32; 2]>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ObjectIndex {
    pub schema_version: u32,
    pub table: TableIdentity,
    pub counts: Counts,
    pub items: Vec<ItemRow>,
    /// Continue with this offset, or null when complete.
    pub next_offset: Option<usize>,
    /// Types whose points were omitted because the point budget was exceeded.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points_omitted: Vec<String>,
}

/// The position and size shorthand of one item type.
#[derive(Default)]
struct Geometry {
    x: Option<f32>,
    y: Option<f32>,
    z: Option<f32>,
    radius: Option<f32>,
    width: Option<f32>,
    height: Option<f32>,
    angle: Option<f32>,
    bounding_box: Option<[f32; 4]>,
    points: Vec<[f32; 2]>,
}

fn bounds(points: &[[f32; 2]]) -> Option<[f32; 4]> {
    let mut iterator = points.iter();
    let first = *iterator.next()?;
    let mut box_ = [first[0], first[1], first[0], first[1]];
    for point in iterator {
        box_[0] = box_[0].min(point[0]);
        box_[1] = box_[1].min(point[1]);
        box_[2] = box_[2].max(point[0]);
        box_[3] = box_[3].max(point[1]);
    }
    Some(box_)
}

fn finite(value: f32) -> Option<f32> {
    value.is_finite().then_some(value)
}

fn drag_points(points: &[vpin::vpx::gameitem::dragpoint::DragPoint]) -> Vec<[f32; 2]> {
    points
        .iter()
        .take(MAX_POINTS)
        .map(|point| [point.x, point.y])
        .collect()
}

/// Maps one item to its uniform position definition. Every variant is covered
/// here so a new type cannot silently report no position.
fn geometry(item: &GameItemEnum) -> Geometry {
    let center = |x: f32, y: f32| Geometry {
        x: finite(x),
        y: finite(y),
        ..Geometry::default()
    };
    let from_points = |points: Vec<[f32; 2]>| {
        let bounding_box = bounds(&points);
        Geometry {
            x: bounding_box.map(|b| (b[0] + b[2]) / 2.0),
            y: bounding_box.map(|b| (b[1] + b[3]) / 2.0),
            bounding_box,
            points,
            ..Geometry::default()
        }
    };
    match item {
        GameItemEnum::Wall(v) => from_points(drag_points(&v.drag_points)),
        GameItemEnum::Flipper(v) => center(v.center.x, v.center.y),
        GameItemEnum::Timer(v) => center(v.center.x, v.center.y),
        GameItemEnum::Plunger(v) => Geometry {
            width: finite(v.width),
            height: finite(v.height),
            ..center(v.center.x, v.center.y)
        },
        GameItemEnum::TextBox(v) => center(v.ver1.x, v.ver1.y),
        GameItemEnum::Bumper(v) => Geometry {
            radius: finite(v.radius),
            ..center(v.center.x, v.center.y)
        },
        GameItemEnum::Trigger(v) => Geometry {
            radius: finite(v.radius),
            ..center(v.center.x, v.center.y)
        },
        GameItemEnum::Light(v) => {
            if v.drag_points.is_empty() {
                Geometry {
                    height: v.height.and_then(finite),
                    radius: finite(v.falloff_radius),
                    ..center(v.center.x, v.center.y)
                }
            } else {
                // A shaped light is drawn from drag points; the box is its
                // extent and its centre is the position.
                from_points(drag_points(&v.drag_points))
            }
        }
        GameItemEnum::Kicker(v) => Geometry {
            radius: finite(v.radius),
            ..center(v.center.x, v.center.y)
        },
        GameItemEnum::Decal(v) => center(v.center.x, v.center.y),
        GameItemEnum::Gate(v) => Geometry {
            width: finite(v.length),
            ..center(v.center.x, v.center.y)
        },
        GameItemEnum::Spinner(v) => center(v.center.x, v.center.y),
        GameItemEnum::Ramp(v) => from_points(drag_points(&v.drag_points)),
        GameItemEnum::Reel(v) => Geometry {
            width: finite(v.width),
            height: finite(v.height),
            ..Geometry::default()
        },
        GameItemEnum::LightSequencer(v) => center(v.center.x, v.center.y),
        GameItemEnum::Primitive(v) => Geometry {
            z: finite(v.position.z),
            width: finite(v.size.x),
            height: finite(v.size.y),
            ..center(v.position.x, v.position.y)
        },
        GameItemEnum::Flasher(v) => from_points(drag_points(&v.drag_points)),
        GameItemEnum::Rubber(v) => from_points(drag_points(&v.drag_points)),
        GameItemEnum::HitTarget(v) => Geometry {
            z: finite(v.position.z),
            width: finite(v.size.x),
            height: finite(v.size.y),
            angle: finite(v.rot_z),
            ..center(v.position.x, v.position.y)
        },
        GameItemEnum::Ball(v) => Geometry {
            z: finite(v.pos.z),
            radius: finite(v.radius),
            ..center(v.pos.x, v.pos.y)
        },
        GameItemEnum::PartGroup(v) => center(v.center.x, v.center.y),
        GameItemEnum::Generic(..) => Geometry::default(),
    }
}

/// Query for one page of the object index.
#[derive(Debug, Clone, Default)]
pub struct Query {
    /// Types to keep, case-insensitive; empty keeps every type.
    pub types: Vec<String>,
    /// Include bounded drag points per item.
    pub include_points: bool,
    pub offset: usize,
    pub limit: usize,
}

fn sha256(path: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    let bytes = std::fs::read(path).context("Cannot read the table for its digest")?;
    let digest = Sha256::digest(&bytes);
    Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// The surface an item rests on, for the types that store one.
fn surface(item: &GameItemEnum) -> Option<String> {
    let value = match item {
        GameItemEnum::Flipper(v) => &v.surface,
        GameItemEnum::Plunger(v) => &v.surface,
        GameItemEnum::Bumper(v) => &v.surface,
        GameItemEnum::Trigger(v) => &v.surface,
        GameItemEnum::Light(v) => &v.surface,
        GameItemEnum::Kicker(v) => &v.surface,
        GameItemEnum::Gate(v) => &v.surface,
        GameItemEnum::Spinner(v) => &v.surface,
        _ => return None,
    };
    (!value.is_empty()).then(|| value.clone())
}

fn insert_finite(map: &mut BTreeMap<String, serde_json::Value>, key: &str, value: f32) {
    if let Some(value) = finite(value) {
        map.insert(key.to_string(), serde_json::json!(value));
    }
}

fn kicker_type_name(value: &vpin::vpx::gameitem::kicker::KickerType) -> String {
    use vpin::vpx::gameitem::kicker::KickerType;
    match value {
        KickerType::Invisible => "invisible",
        KickerType::Hole => "hole",
        KickerType::Cup => "cup",
        KickerType::HoleSimple => "hole_simple",
        KickerType::Williams => "williams",
        KickerType::Gottlieb => "gottlieb",
        KickerType::Cup2 => "cup2",
        _ => "other",
    }
    .to_string()
}

/// Selected raw stored properties useful for startup and automation checks.
fn selected_properties(item: &GameItemEnum) -> BTreeMap<String, serde_json::Value> {
    let mut map = BTreeMap::new();
    match item {
        GameItemEnum::Ball(v) => {
            insert_finite(&mut map, "z", v.pos.z);
            insert_finite(&mut map, "radius", v.radius);
            insert_finite(&mut map, "mass", v.mass);
            map.insert(
                "force_reflection".into(),
                serde_json::json!(v.force_reflection),
            );
            map.insert("decal_mode".into(), serde_json::json!(v.decal_mode));
            insert_finite(&mut map, "bulb_intensity_scale", v.bulb_intensity_scale);
        }
        GameItemEnum::Kicker(v) => {
            map.insert("enabled".into(), serde_json::json!(v.is_enabled));
            insert_finite(&mut map, "orientation", v.orientation);
            map.insert("fall_through".into(), serde_json::json!(v.fall_through));
            map.insert("legacy_mode".into(), serde_json::json!(v.legacy_mode));
            map.insert(
                "kicker_type".into(),
                serde_json::json!(kicker_type_name(&v.kicker_type)),
            );
            insert_finite(&mut map, "scatter", v.scatter);
            insert_finite(&mut map, "hit_accuracy", v.hit_accuracy);
        }
        GameItemEnum::Timer(v) => {
            map.insert("timer_interval".into(), serde_json::json!(v.timer.interval));
            map.insert(
                "timer_enabled".into(),
                serde_json::json!(v.timer.is_enabled),
            );
            map.insert("backglass".into(), serde_json::json!(v.backglass));
        }
        GameItemEnum::Light(v) => {
            map.insert("visible_state".into(), serde_json::json!(v.visible));
            map.insert("state_u32".into(), serde_json::json!(v.state_u32));
            if let Some(state) = v.state.and_then(finite) {
                map.insert("state".into(), serde_json::json!(state));
            }
            map.insert("is_bulb_light".into(), serde_json::json!(v.is_bulb_light));
            map.insert("is_image_mode".into(), serde_json::json!(v.is_image_mode));
            map.insert("blink_pattern".into(), serde_json::json!(v.blink_pattern));
            map.insert("blink_interval".into(), serde_json::json!(v.blink_interval));
            insert_finite(&mut map, "intensity", v.intensity);
            if let Some(height) = v.height {
                insert_finite(&mut map, "height", height);
            }
        }
        GameItemEnum::Flasher(v) => {
            map.insert("visible_state".into(), serde_json::json!(v.is_visible));
            insert_finite(&mut map, "height", v.height);
            insert_finite(&mut map, "alpha", v.alpha as f32);
            map.insert(
                "add_blend".into(),
                serde_json::json!(format!("{:?}", v.add_blend)),
            );
            if let Some(mode) = &v.render_mode {
                map.insert("render_mode".into(), serde_json::json!(format!("{mode:?}")));
            }
            if let Some(backglass) = v.backglass {
                map.insert("backglass".into(), serde_json::json!(backglass));
            }
        }
        _ => {}
    }
    map
}
/// Stored playfield coordinate bounds from GameData.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayfieldBounds {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl PlayfieldBounds {
    pub fn width(self) -> f32 {
        self.right - self.left
    }

    pub fn height(self) -> f32 {
        self.bottom - self.top
    }
}

/// Indexes the game items of a table with their coordinates.
pub fn index(path: &Path, query: &Query) -> Result<ObjectIndex> {
    Ok(index_and_bounds(path, query)?.0)
}

/// Indexes the game items and returns the GameData playfield bounds from the
/// same read.
pub fn index_and_bounds(path: &Path, query: &Query) -> Result<(ObjectIndex, PlayfieldBounds)> {
    if query.offset > MAX_LIMIT {
        bail!("offset exceeds {MAX_LIMIT}");
    }
    if query.limit == 0 || query.limit > MAX_LIMIT {
        bail!("limit must be 1–{MAX_LIMIT}");
    }
    let mut file = vpx::open(path).context("Cannot open VPX")?;
    let gamedata = file.read_gamedata()?;
    let items = file.read_gameitems()?;
    let collections = file.read_collections()?;
    let mut membership: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for collection in &collections {
        for name in &collection.items {
            membership
                .entry(name.as_str())
                .or_default()
                .push(collection.name.clone());
        }
    }
    let wanted: Vec<String> = query
        .types
        .iter()
        .map(|name| name.to_ascii_lowercase())
        .collect();
    let mut by_type: BTreeMap<String, usize> = BTreeMap::new();
    let mut rows: Vec<ItemRow> = Vec::new();
    let mut points_omitted: Vec<String> = Vec::new();
    let mut points_used = 0usize;
    for (index, item) in items.iter().enumerate() {
        let item_type = item.type_name().to_string();
        *by_type.entry(item_type.clone()).or_insert(0) += 1;
        if !wanted.is_empty() && !wanted.contains(&item_type.to_ascii_lowercase()) {
            continue;
        }
        let shape = geometry(item);
        let mut points = None;
        if query.include_points {
            if points_used + shape.points.len() <= MAX_POINTS * 16 {
                points_used += shape.points.len();
                points = Some(shape.points.clone());
            } else if !points_omitted.contains(&item_type) {
                points_omitted.push(item_type.clone());
            }
        }
        rows.push(ItemRow {
            index,
            name: item.name().to_string(),
            item_type,
            x: shape.x,
            y: shape.y,
            z: shape.z,
            radius: shape.radius,
            width: shape.width,
            height: shape.height,
            angle: shape.angle,
            bounding_box: shape.bounding_box,
            layer: item
                .editor_layer_name()
                .as_deref()
                .filter(|name| !name.is_empty())
                .map(str::to_string)
                .or_else(|| item.editor_layer().map(|layer| layer.to_string())),
            part_group: item.part_group_name().map(str::to_string),
            surface: surface(item),
            visible: item.is_visible(),
            collections: membership.get(item.name()).cloned().unwrap_or_default(),
            properties: selected_properties(item),
            points,
        });
    }
    let total = rows.len();
    let page: Vec<ItemRow> = rows
        .into_iter()
        .skip(query.offset)
        .take(query.limit)
        .collect();
    let returned = page.len();
    let next_offset = (query.offset + returned < total).then_some(query.offset + returned);
    let bounds = PlayfieldBounds {
        left: gamedata.left,
        top: gamedata.top,
        right: gamedata.right,
        bottom: gamedata.bottom,
    };
    Ok((
        ObjectIndex {
            schema_version: 1,
            table: TableIdentity {
                path: path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                sha256: sha256(path)?,
                width: finite(gamedata.right - gamedata.left),
                height: finite(gamedata.bottom - gamedata.top),
            },
            counts: Counts {
                total: items.len(),
                returned,
                by_type,
            },
            items: page,
            next_offset,
            points_omitted,
        },
        bounds,
    ))
}

/// Entry point for `--object-index <table> [--types a,b] [--include-points]
/// [--offset N] [--limit N] [--out <fresh.json>]`.
pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    let options = match parse(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_OBJECT_INDEX_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let table = match crate::cli_path::resolve_table_file(&options.table) {
        Ok(table) => table,
        Err(error) => {
            eprintln!("VPX_OBJECT_INDEX_INVALID_INPUT: {error:#}");
            return 2;
        }
    };
    let index = match index(&table, &options.query) {
        Ok(index) => index,
        Err(error) => {
            eprintln!("VPX_OBJECT_INDEX_EXECUTION_ERROR: {error:#}");
            return 4;
        }
    };
    let text = match serde_json::to_string(&index) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("VPX_OBJECT_INDEX_OUTPUT_ERROR: {error}");
            return 4;
        }
    };
    if text.len() > MAX_JSON {
        eprintln!(
            "VPX_OBJECT_INDEX_OUTPUT_ERROR: index exceeds the {MAX_JSON} byte ceiling; lower --limit or drop --include-points"
        );
        return 4;
    }
    if let Some(path) = &options.out {
        if path.exists() {
            eprintln!(
                "VPX_OBJECT_INDEX_OUTPUT_ERROR: {} already exists",
                path.display()
            );
            return 4;
        }
        if let Err(error) = std::fs::write(path, format!("{text}\n")) {
            eprintln!("VPX_OBJECT_INDEX_OUTPUT_ERROR: {error}");
            return 4;
        }
        println!(
            "{} items indexed into {} ({} returned)",
            index.counts.total,
            path.display(),
            index.counts.returned
        );
        return 0;
    }
    println!("{text}");
    0
}

struct Options {
    table: std::path::PathBuf,
    query: Query,
    out: Option<std::path::PathBuf>,
}

fn parse(args: Vec<std::ffi::OsString>) -> Result<Options> {
    let mut args = args.into_iter();
    let mut table = None;
    let mut query = Query {
        limit: DEFAULT_LIMIT,
        ..Query::default()
    };
    let mut out = None;
    while let Some(value) = args.next() {
        let text = value
            .into_string()
            .map_err(|_| anyhow::anyhow!("arguments must be Unicode"))?;
        let mut next = |name: &str| -> Result<String> {
            args.next()
                .and_then(|value| value.into_string().ok())
                .ok_or_else(|| anyhow::anyhow!("{name} requires a value"))
        };
        match text.as_str() {
            "--types" => {
                query.types = next("--types")?
                    .split(',')
                    .map(|name| name.trim().to_string())
                    .filter(|name| !name.is_empty())
                    .collect();
            }
            "--include-points" => query.include_points = true,
            "--offset" => query.offset = next("--offset")?.parse()?,
            "--limit" => query.limit = next("--limit")?.parse()?,
            "--out" => {
                if out
                    .replace(std::path::PathBuf::from(next("--out")?))
                    .is_some()
                {
                    anyhow::bail!("--out may be supplied once");
                }
            }
            other if other.starts_with("--") => anyhow::bail!("unknown option {other}"),
            other => {
                if table.replace(std::path::PathBuf::from(other)).is_some() {
                    anyhow::bail!("exactly one table path is accepted");
                }
            }
        }
    }
    Ok(Options {
        table: table.ok_or_else(|| anyhow::anyhow!("a table path is required"))?,
        query,
        out,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> Result<std::path::PathBuf> {
        let dir = tempfile::tempdir()?;
        let path = dir.keep().join("Index.vpx");
        vpin::vpx::new_minimal_vpx(&path)?;
        let mut table = vpin::vpx::read(&path)?;
        let mut trigger = vpin::vpx::gameitem::trigger::Trigger::default();
        trigger.name = "Sw13".to_string();
        trigger.center.x = 55.10002;
        trigger.center.y = 205.17308;
        trigger.radius = 30.0;
        table.add_game_item(GameItemEnum::Trigger(trigger));
        let mut light = vpin::vpx::gameitem::light::Light::default();
        light.name = "l41".to_string();
        light.center.x = 512.0;
        light.center.y = 1040.5;
        table.add_game_item(GameItemEnum::Light(light));
        vpin::vpx::write(&path, &table)?;
        Ok(path)
    }

    #[test]
    fn rows_carry_position_type_and_counts() -> Result<()> {
        let path = table()?;
        let index = index(
            &path,
            &Query {
                limit: DEFAULT_LIMIT,
                ..Query::default()
            },
        )?;
        assert_eq!(index.counts.total, 2);
        assert_eq!(index.counts.returned, 2);
        assert_eq!(index.counts.by_type.get("Trigger"), Some(&1));
        let trigger = &index.items[0];
        assert_eq!(trigger.name, "Sw13");
        assert_eq!(trigger.item_type, "Trigger");
        assert_eq!(trigger.x, Some(55.10002));
        assert_eq!(trigger.y, Some(205.17308));
        assert_eq!(trigger.radius, Some(30.0));
        let light = &index.items[1];
        assert_eq!(light.name, "l41");
        assert_eq!(light.x, Some(512.0));
        assert_eq!(light.y, Some(1040.5));
        assert!(index.table.width.is_some());
        assert_eq!(index.table.path, "Index.vpx");
        Ok(())
    }

    #[test]
    fn type_filter_paging_and_points_are_bounded() -> Result<()> {
        let path = table()?;
        let filtered = index(
            &path,
            &Query {
                types: vec!["trigger".to_string()],
                include_points: true,
                offset: 0,
                limit: 1,
            },
        )?;
        assert_eq!(filtered.counts.returned, 1);
        assert_eq!(filtered.counts.total, 2);
        assert_eq!(filtered.items[0].name, "Sw13");
        assert_eq!(filtered.next_offset, None);
        assert!(
            index(
                &path,
                &Query {
                    offset: 0,
                    limit: MAX_LIMIT + 1,
                    ..Query::default()
                }
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn rows_include_z_and_selected_startup_properties() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("Properties.vpx");
        vpin::vpx::new_minimal_vpx(&path)?;
        let mut table = vpin::vpx::read(&path)?;
        let mut ball = vpin::vpx::gameitem::ball::Ball::default();
        ball.name = "Ball1".to_string();
        ball.pos.x = 100.0;
        ball.pos.y = 200.0;
        ball.pos.z = 12.5;
        table.add_game_item(GameItemEnum::Ball(ball));
        let mut kicker = vpin::vpx::gameitem::kicker::Kicker::default();
        kicker.name = "Kick1".to_string();
        kicker.is_enabled = false;
        kicker.orientation = 45.0;
        table.add_game_item(GameItemEnum::Kicker(kicker));
        let mut timer = vpin::vpx::gameitem::timer::Timer::default();
        timer.name = "Timer1".to_string();
        timer.timer.interval = 250;
        timer.timer.is_enabled = true;
        table.add_game_item(GameItemEnum::Timer(timer));
        let mut light = vpin::vpx::gameitem::light::Light::default();
        light.name = "Light1".to_string();
        light.state_u32 = 2;
        light.state = Some(0.5);
        light.visible = Some(true);
        table.add_game_item(GameItemEnum::Light(light));
        vpin::vpx::write(&path, &table)?;
        let index = index(
            &path,
            &Query {
                limit: DEFAULT_LIMIT,
                ..Query::default()
            },
        )?;
        let row = |name: &str| {
            index
                .items
                .iter()
                .find(|item| item.name == name)
                .expect("row")
        };
        let ball = row("Ball1");
        assert_eq!(ball.z, Some(12.5));
        assert_eq!(ball.properties["z"], serde_json::json!(12.5));
        let kicker = row("Kick1");
        assert_eq!(kicker.properties["enabled"], serde_json::json!(false));
        assert_eq!(kicker.properties["orientation"], serde_json::json!(45.0));
        let timer = row("Timer1");
        assert_eq!(timer.properties["timer_interval"], serde_json::json!(250));
        assert_eq!(timer.properties["timer_enabled"], serde_json::json!(true));
        let light = row("Light1");
        assert_eq!(light.properties["state_u32"], serde_json::json!(2));
        assert_eq!(light.properties["state"], serde_json::json!(0.5));
        assert_eq!(light.properties["visible_state"], serde_json::json!(true));
        Ok(())
    }
}
