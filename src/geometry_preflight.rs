//! Bounded static geometry preflight for extracted VPX project trees.
//!
//! This module reads the `extract` / `assemble` directory layout
//! (`gameitems.json`, `gameitems/*.json`, `script.vbs`) and reports spatial
//! defects that are easy to miss with schema-only validation: collidable ramps
//! crossing other colliders, risky spline smoothing and self-intersections,
//! narrow free gaps below the table's `BallSize`, degenerate or duplicate
//! walls, and trigger hit heights below a nearby elevated ramp.
//!
//! This is **static geometry analysis, not physics simulation**. It never
//! launches Visual Pinball, never evaluates the script, never writes into the
//! validated tree, and does not claim that a clean report guarantees gameplay.
//! Every count, point list and finding list is bounded and deterministic.
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::Serialize;
use std::{
    collections::BTreeSet,
    fs,
    path::{Component, Path},
};

pub const SCHEMA_VERSION: u32 = 1;
/// Visual Pinball's default ball diameter (`BallSize`) in VP units.
pub const DEFAULT_BALL_SIZE: f64 = 50.0;
/// Maximum recorded findings; further findings are counted as truncated.
pub const MAX_FINDINGS: usize = 200;

const MAX_ITEMS: usize = 4096;
const MAX_COLLIDERS: usize = 1024;
const MAX_SEGMENT_PAIR_CHECKS: usize = 4_000_000;
const MAX_POINTS_PER_ITEM: usize = 512;
const MAX_DIR_ENTRIES: usize = 10_000;
const MAX_JSON_BYTES: u64 = 16 * 1024 * 1024;
const MAX_SCRIPT_BYTES: u64 = 8 * 1024 * 1024;
const MAX_TEXT_CHARS: usize = 240;

const TOUCH_EPSILON: f64 = 0.5;
const POINT_EPSILON: f64 = 0.01;
const DUPLICATE_WALL_EPSILON: f64 = 0.5;
const SPLINE_MIN_DEVIATION: f64 = 12.0;
const SPLINE_DEVIATION_RATIO: f64 = 0.35;
const HEIGHT_EPSILON: f64 = 0.5;

const MAX_KICKER_AIM_SEGMENT_CHECKS: usize = 100_000;
const KICKER_AIM_MAX_PROBE: f64 = 2_000.0;
/// Stable finding codes emitted by this preflight.
pub mod codes {
    pub const RAMP_COLLIDER_INTERFERENCE: &str = "ramp.collider-interference";
    pub const WALL_ENDPOINT_SMOOTH: &str = "wall.endpoint-smooth";
    pub const RAMP_ENDPOINT_SMOOTH: &str = "ramp.endpoint-smooth";
    pub const WALL_SPLINE_DEVIATION: &str = "wall.spline-deviation";
    pub const RAMP_SPLINE_DEVIATION: &str = "ramp.spline-deviation";
    pub const WALL_SELF_INTERSECTION: &str = "wall.self-intersection";
    pub const RAMP_SELF_INTERSECTION: &str = "ramp.self-intersection";
    pub const COLLIDER_NARROW_GAP: &str = "collider.narrow-gap";
    pub const WALL_DEGENERATE_TWO_POINT: &str = "wall.degenerate-two-point";
    pub const WALL_DEGENERATE_POINTS: &str = "wall.degenerate-points";
    pub const WALL_DUPLICATE_POINTS: &str = "wall.duplicate-points";
    pub const WALL_COLLINEAR_ZERO_THICKNESS: &str = "wall.collinear-zero-thickness";
    pub const WALL_DUPLICATE_GEOMETRY: &str = "wall.duplicate-geometry";
    pub const TRIGGER_HIT_HEIGHT_BELOW_RAMP: &str = "trigger.hit-height-below-ramp";

    pub const KICKER_AIM_BLOCKED: &str = "kicker.aim-blocked";
}

const RULES_RUN: &[&str] = &[
    "geometry.ramp-collider-interference",
    "geometry.spline",
    "geometry.narrow-gap",
    "geometry.wall-degenerate",
    "geometry.trigger-height",
];
const KICKER_RULE_RUN: &str = "geometry.kicker-aim";

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Finding {
    pub severity: String,
    pub code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub object: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub related_objects: Vec<String>,
    pub message: String,
    pub fix: String,
}

#[derive(Debug, Clone, Default, Serialize, JsonSchema)]
pub struct Counts {
    pub files_scanned: usize,
    pub items: usize,
    pub walls: usize,
    pub ramps: usize,
    pub bumpers: usize,
    pub flippers: usize,
    pub targets: usize,
    pub triggers: usize,
    pub rubbers: usize,
    pub colliders: usize,
    pub findings: usize,
    pub findings_truncated: usize,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct NotRun {
    pub rule: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Report {
    pub schema_version: u32,
    /// `clean` when no findings were recorded, otherwise `findings`.
    pub status: &'static str,
    /// Table `BallSize` diameter in VP units (script `Const BallSize`, default 50).
    pub ball_size: f64,
    /// Half of [`Self::ball_size`], used as the clearance radius.
    pub ball_radius: f64,
    pub counts: Counts,
    pub findings: Vec<Finding>,
    pub rules_run: Vec<String>,
    pub rules_not_run: Vec<NotRun>,
    pub notes: Vec<String>,
    /// Always false: this is static geometry analysis, not a physics run.
    pub runtime_tested: bool,
}

/// Opt-in geometry preflight checks.
#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    /// Report `kicker.aim-blocked` when a kicker's orientation-derived aim ray
    /// immediately enters a collidable wall at an overlapping Z range.
    pub kicker_aim: bool,
}

#[derive(Debug, Clone)]
struct LoadedItem {
    file: String,
    kind: String,
    name: String,
    payload: serde_json::Value,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Point {
    x: f64,
    y: f64,
}

impl Point {
    fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    fn distance(self, other: Point) -> f64 {
        self.distance_squared(other).sqrt()
    }

    fn distance_squared(self, other: Point) -> f64 {
        (self.x - other.x).powi(2) + (self.y - other.y).powi(2)
    }
}

#[derive(Debug, Clone, Copy)]
struct ControlPoint {
    point: Point,
    smooth: bool,
}

#[derive(Debug, Clone)]
struct Segment {
    a: Point,
    b: Point,
    radius: f64,
    z_bottom: f64,
    z_top: f64,
    /// For sloped ramp segments, the ramp floor Z at `a` and `b`; the
    /// segment's collision volume at a local point spans
    /// `floor..floor + ramp_clearance`.
    ramp_z: Option<(f64, f64)>,
    ramp_clearance: f64,
}

impl Segment {
    fn local_z_range(&self, t: f64) -> (f64, f64) {
        if let Some((z_start, z_end)) = self.ramp_z {
            let floor = z_start + (z_end - z_start) * t.clamp(0.0, 1.0);
            (floor, floor + self.ramp_clearance)
        } else {
            (self.z_bottom, self.z_top)
        }
    }
}

#[derive(Debug, Clone)]
struct Shape {
    segments: Vec<Segment>,
    polygon: Option<Vec<Point>>,
    z_bottom: f64,
    z_top: f64,
    x_min: f64,
    x_max: f64,
    y_min: f64,
    y_max: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ColliderKind {
    Wall,
    Ramp,
    Bumper,
    Flipper,
    Target,
    Rubber,
}

impl ColliderKind {
    fn label(self) -> &'static str {
        match self {
            Self::Wall => "wall",
            Self::Ramp => "ramp",
            Self::Bumper => "bumper",
            Self::Flipper => "flipper",
            Self::Target => "target",
            Self::Rubber => "rubber",
        }
    }
}

#[derive(Debug, Clone)]
struct RampInfo {
    points: Vec<Point>,
    cumulative: Vec<f64>,
    total_length: f64,
    width_bottom: f64,
    width_top: f64,
    height_bottom: f64,
    height_top: f64,
}

impl RampInfo {
    fn normalized_t(&self, cumulative_distance: f64) -> f64 {
        if self.total_length <= f64::EPSILON {
            0.0
        } else {
            (cumulative_distance / self.total_length).clamp(0.0, 1.0)
        }
    }

    fn height_at(&self, cumulative_distance: f64) -> f64 {
        let t = self.normalized_t(cumulative_distance);
        self.height_bottom + (self.height_top - self.height_bottom) * t
    }

    fn half_width_at(&self, cumulative_distance: f64) -> f64 {
        let t = self.normalized_t(cumulative_distance);
        let width = self.width_bottom + (self.width_top - self.width_bottom) * t;
        (width * 0.5).max(0.0)
    }

    /// Nearest point on the centerline to `point`, returning (distance, height,
    /// half-width) at that location.
    fn nearest_to_point(&self, point: Point) -> (f64, f64, f64) {
        let mut best_distance = f64::INFINITY;
        let mut best = (best_distance, self.height_bottom, self.width_bottom * 0.5);
        if self.points.len() == 1 {
            let p = self.points[0];
            return (
                point.distance(p),
                self.height_bottom,
                (self.width_bottom * 0.5).max(0.0),
            );
        }
        for index in 0..self.points.len().saturating_sub(1) {
            let a = self.points[index];
            let b = self.points[index + 1];
            let (distance, t) = point_segment_projection(point, a, b);
            let travelled =
                self.cumulative[index] + (self.cumulative[index + 1] - self.cumulative[index]) * t;
            if distance < best_distance {
                best_distance = distance;
                best = (
                    distance,
                    self.height_at(travelled),
                    self.half_width_at(travelled),
                );
            }
        }
        best
    }

    fn point_z_at_segment_fraction(&self, segment_index: usize, fraction: f64) -> f64 {
        let start = self.cumulative[segment_index];
        let end = self.cumulative[segment_index + 1];
        self.height_at(start + (end - start) * fraction.clamp(0.0, 1.0))
    }
}

#[derive(Debug, Clone)]
struct Collider {
    name: String,
    file: String,
    kind: ColliderKind,
    shape: Shape,
    gap_check: bool,
    ramp: Option<RampInfo>,
}

#[derive(Debug, Clone)]
struct KickerInfo {
    name: String,
    file: String,
    center: Point,
    radius: f64,
    orientation: f64,
    hit_height: f64,
    surface: String,
    enabled: bool,
}
#[derive(Debug, Clone)]
enum TriggerFootprint {
    Circle { center: Point, radius: f64 },
    Polygon(Vec<Point>),
}

impl TriggerFootprint {
    fn representative_points(&self) -> Vec<Point> {
        match self {
            Self::Circle { center, .. } => vec![*center],
            Self::Polygon(points) => {
                let mut out = Vec::new();
                if points.is_empty() {
                    return out;
                }
                let mut sum = Point::new(0.0, 0.0);
                for point in points {
                    out.push(*point);
                    sum.x += point.x;
                    sum.y += point.y;
                }
                let centroid = Point::new(sum.x / points.len() as f64, sum.y / points.len() as f64);
                out.push(centroid);
                let segment_count = if points.len() >= 3 {
                    points.len()
                } else {
                    points.len().saturating_sub(1)
                };
                for index in 0..segment_count {
                    let a = points[index];
                    let b = points[(index + 1) % points.len()];
                    out.push(Point::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5));
                }
                out
            }
        }
    }

    fn center(&self) -> Point {
        match self {
            Self::Circle { center, .. } => *center,
            Self::Polygon(points) => {
                if points.is_empty() {
                    Point::new(0.0, 0.0)
                } else {
                    let (sx, sy) = points
                        .iter()
                        .fold((0.0, 0.0), |(sx, sy), p| (sx + p.x, sy + p.y));
                    Point::new(sx / points.len() as f64, sy / points.len() as f64)
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
struct TriggerInfo {
    name: String,
    file: String,
    hit_height: f64,
    surface: String,
    enabled: bool,
    footprint: TriggerFootprint,
}

#[derive(Debug, Clone)]
enum SurfaceInfo {
    Wall { name: String, height_top: f64 },
    Ramp { name: String, ramp: RampInfo },
}

impl SurfaceInfo {
    fn name(&self) -> &str {
        match self {
            Self::Wall { name, .. } | Self::Ramp { name, .. } => name,
        }
    }
}

#[derive(Debug, Clone)]
struct WallRecord {
    name: String,
    file: String,
    points: Vec<Point>,
    z_bottom: f64,
    z_top: f64,
}

struct Collector {
    findings: Vec<Finding>,
    truncated: usize,
}

impl Collector {
    fn new() -> Self {
        Self {
            findings: Vec::new(),
            truncated: 0,
        }
    }

    fn push(
        &mut self,
        severity: &str,
        code: &str,
        file: Option<&str>,
        object: Option<&str>,
        related: Vec<String>,
        message: String,
        fix: &str,
    ) {
        if self.findings.len() >= MAX_FINDINGS {
            self.truncated += 1;
            return;
        }
        self.findings.push(Finding {
            severity: severity.to_string(),
            code: code.to_string(),
            file: file.map(|value| bound_text(value, MAX_TEXT_CHARS)),
            object: object.map(|value| bound_text(value, MAX_TEXT_CHARS)),
            related_objects: related
                .into_iter()
                .map(|value| bound_text(&value, MAX_TEXT_CHARS))
                .collect(),
            message: bound_text(&message, MAX_TEXT_CHARS),
            fix: bound_text(fix, MAX_TEXT_CHARS),
        });
    }
}

fn bound_text(text: &str, max: usize) -> String {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    if end == text.len() {
        text.to_owned()
    } else {
        format!("{}...", &text[..end])
    }
}

fn has_safe_child_name(name: &str) -> bool {
    if name.is_empty() || name.contains('/') || name.contains('\\') {
        return false;
    }
    let mut components = Path::new(name).components();
    matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none()
}

fn read_regular_json(root: &Path, rel: &str, notes: &mut Vec<String>) -> Option<serde_json::Value> {
    let path = root.join(rel);
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => {
            notes.push(format!("could not inspect {rel}: {error}"));
            return None;
        }
    };
    if metadata.file_type().is_symlink() {
        notes.push(format!("skipped symbolic link {rel}"));
        return None;
    }
    if !metadata.is_file() {
        return None;
    }
    if metadata.len() > MAX_JSON_BYTES {
        notes.push(format!(
            "skipped {rel}: above {MAX_JSON_BYTES}-byte JSON limit"
        ));
        return None;
    }
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) => {
            notes.push(format!("could not read {rel}: {error}"));
            return None;
        }
    };
    match serde_json::from_slice(&bytes) {
        Ok(value) => Some(value),
        Err(error) => {
            notes.push(format!("skipped malformed JSON {rel}: {error}"));
            None
        }
    }
}

fn split_item(value: serde_json::Value) -> Option<(String, serde_json::Value)> {
    let serde_json::Value::Object(mut map) = value else {
        return None;
    };
    if map.len() == 1 {
        let key = map.keys().next()?.clone();
        let payload = map.remove(&key)?;
        if payload.is_object() {
            return Some((key, payload));
        }
        return None;
    }
    if let Some(serde_json::Value::String(kind)) = map.get("type").cloned() {
        map.remove("type");
        return Some((kind, serde_json::Value::Object(map)));
    }
    None
}

fn load_script(root: &Path, notes: &mut Vec<String>) -> Option<String> {
    let path = root.join("script.vbs");
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => {
            notes.push(format!("could not inspect script.vbs: {error}"));
            return None;
        }
    };
    if metadata.file_type().is_symlink() {
        notes.push("skipped symbolic link script.vbs".to_string());
        return None;
    }
    if !metadata.is_file() {
        return None;
    }
    if metadata.len() > MAX_SCRIPT_BYTES {
        notes.push(format!(
            "skipped script.vbs: above {MAX_SCRIPT_BYTES}-byte script limit"
        ));
        return None;
    }
    match fs::read(&path) {
        Ok(bytes) => Some(String::from_utf8_lossy(&bytes).into_owned()),
        Err(error) => {
            notes.push(format!("could not read script.vbs: {error}"));
            None
        }
    }
}

fn load_items(root: &Path, notes: &mut Vec<String>) -> (Vec<LoadedItem>, usize) {
    let mut raw: Vec<(String, serde_json::Value)> = Vec::new();
    let mut loaded_files: BTreeSet<String> = BTreeSet::new();
    let dir = root.join("gameitems");
    let dir_present = fs::symlink_metadata(&dir)
        .map(|metadata| metadata.is_dir() && !metadata.file_type().is_symlink())
        .unwrap_or(false);

    if let Some(value) = read_regular_json(root, "gameitems.json", notes) {
        match value {
            serde_json::Value::Array(entries) => {
                let is_index = entries.iter().any(|entry| entry.get("file_name").is_some());
                if is_index {
                    for entry in entries.into_iter().take(MAX_ITEMS) {
                        let Some(file_name) =
                            entry.get("file_name").and_then(serde_json::Value::as_str)
                        else {
                            notes.push(
                                "skipped gameitems.json index entry without string file_name"
                                    .to_string(),
                            );
                            continue;
                        };
                        if !has_safe_child_name(file_name) {
                            notes.push(format!(
                                "skipped unsafe gameitems.json file_name '{file_name}'"
                            ));
                            continue;
                        }
                        let rel = format!("gameitems/{file_name}");
                        if let Some(value) = read_regular_json(root, &rel, notes) {
                            loaded_files.insert(file_name.to_string());
                            raw.push((rel, value));
                        }
                    }
                } else {
                    for entry in entries.into_iter().take(MAX_ITEMS) {
                        raw.push(("gameitems.json".to_string(), entry));
                    }
                }
            }
            _ => notes.push(
                "gameitems.json is not an array; inline game items were not read".to_string(),
            ),
        }
    }

    if dir_present {
        let mut names = Vec::new();
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten().take(MAX_DIR_ENTRIES) {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.to_ascii_lowercase().ends_with(".json") {
                    names.push(name);
                }
            }
        }
        names.sort();
        for name in names {
            if loaded_files.contains(&name) {
                continue;
            }
            let rel = format!("gameitems/{name}");
            if let Some(value) = read_regular_json(root, &rel, notes) {
                raw.push((rel, value));
            }
        }
    }

    let mut items = Vec::new();
    let mut files_scanned = BTreeSet::new();
    for (file, value) in raw {
        files_scanned.insert(file.clone());
        if items.len() >= MAX_ITEMS {
            notes.push(format!(
                "stopped after {MAX_ITEMS} game items; remaining items were not analysed"
            ));
            break;
        }
        let Some((kind, payload)) = split_item(value) else {
            continue;
        };
        let name = payload
            .get("name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string();
        items.push(LoadedItem {
            file,
            kind,
            name,
            payload,
        });
    }
    items.sort_by(|a, b| {
        a.file
            .cmp(&b.file)
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.kind.cmp(&b.kind))
    });
    let files = files_scanned.len();
    (items, files)
}

fn strip_vbscript_comments_and_split(line: &str) -> Vec<String> {
    let mut statements = Vec::new();
    let mut current = String::new();
    let mut in_string = false;
    let mut in_comment = false;
    let mut chars = line.chars().peekable();
    let trimmed_lower = line.trim_start().to_ascii_lowercase();
    if trimmed_lower.starts_with("rem ") || trimmed_lower == "rem" {
        return statements;
    }
    while let Some(ch) = chars.next() {
        if in_comment {
            break;
        }
        if ch == '"' {
            if in_string && chars.peek() == Some(&'"') {
                current.push(ch);
                current.push(chars.next().unwrap_or('"'));
                continue;
            }
            in_string = !in_string;
            current.push(ch);
            continue;
        }
        if !in_string && ch == '\'' {
            in_comment = true;
            continue;
        }
        if !in_string && ch == ':' {
            statements.push(current.trim().to_string());
            current.clear();
            continue;
        }
        current.push(ch);
    }
    if !current.trim().is_empty() {
        statements.push(current.trim().to_string());
    }
    statements
}

/// Parses the first positive finite `Const BallSize = <number>` declaration.
/// No script expression is evaluated; a non-literal RHS is ignored.
pub fn ball_size_from_script(script: &str) -> Option<f64> {
    let mut found = None;
    for line in script.lines() {
        for statement in strip_vbscript_comments_and_split(line) {
            let lower = statement.to_ascii_lowercase();
            let mut rest = lower.trim_start();
            for modifier in ["public", "private", "global"] {
                if let Some(tail) = rest.strip_prefix(modifier)
                    && tail.chars().next().is_some_and(|ch| ch.is_whitespace())
                {
                    rest = tail.trim_start();
                    break;
                }
            }
            let rest = match rest.strip_prefix("const") {
                Some(rest) if rest.chars().next().is_some_and(|ch| ch.is_whitespace()) => {
                    rest.trim_start()
                }
                _ => continue,
            };
            let Some((lhs, rhs)) = rest.split_once('=') else {
                continue;
            };
            let lhs_tokens: Vec<&str> = lhs.split_whitespace().collect();
            if lhs_tokens != ["ballsize"] {
                continue;
            }
            let rhs = rhs.trim();
            let mut number = String::new();
            for ch in rhs.chars() {
                if ch.is_ascii_digit() || ch == '.' || ch == '-' || ch == '+' {
                    number.push(ch);
                } else {
                    break;
                }
            }
            if let Ok(value) = number.parse::<f64>()
                && value.is_finite()
                && value >= 1.0
                && value <= 500.0
                && found.is_none()
            {
                found = Some(value);
            }
        }
    }
    found
}

fn read_f64(payload: &serde_json::Value, key: &str, default: f64) -> f64 {
    payload
        .get(key)
        .and_then(serde_json::Value::as_f64)
        .filter(|value| value.is_finite())
        .unwrap_or(default)
}

fn read_bool(payload: &serde_json::Value, key: &str, default: bool) -> bool {
    match payload.get(key) {
        Some(serde_json::Value::Bool(value)) => *value,
        Some(serde_json::Value::String(value)) if value.eq_ignore_ascii_case("true") => true,
        Some(serde_json::Value::String(value)) if value.eq_ignore_ascii_case("false") => false,
        _ => default,
    }
}

fn parse_xy(value: Option<&serde_json::Value>) -> Option<Point> {
    let value = value?;
    if let Some(object) = value.as_object() {
        let x = object.get("x")?.as_f64()?;
        let y = object.get("y")?.as_f64()?;
        return (x.is_finite() && y.is_finite()).then_some(Point::new(x, y));
    }
    if let Some(array) = value.as_array()
        && array.len() >= 2
    {
        let x = array[0].as_f64()?;
        let y = array[1].as_f64()?;
        return (x.is_finite() && y.is_finite()).then_some(Point::new(x, y));
    }
    None
}

fn parse_xyz(value: Option<&serde_json::Value>, default: [f64; 3]) -> [f64; 3] {
    let Some(value) = value else {
        return default;
    };
    if let Some(object) = value.as_object() {
        let x = object
            .get("x")
            .and_then(serde_json::Value::as_f64)
            .filter(|value| value.is_finite())
            .unwrap_or(default[0]);
        let y = object
            .get("y")
            .and_then(serde_json::Value::as_f64)
            .filter(|value| value.is_finite())
            .unwrap_or(default[1]);
        let z = object
            .get("z")
            .and_then(serde_json::Value::as_f64)
            .filter(|value| value.is_finite())
            .unwrap_or(default[2]);
        return [x, y, z];
    }
    if let Some(array) = value.as_array()
        && array.len() >= 3
    {
        let x = array[0]
            .as_f64()
            .filter(|value| value.is_finite())
            .unwrap_or(default[0]);
        let y = array[1]
            .as_f64()
            .filter(|value| value.is_finite())
            .unwrap_or(default[1]);
        let z = array[2]
            .as_f64()
            .filter(|value| value.is_finite())
            .unwrap_or(default[2]);
        return [x, y, z];
    }
    default
}

fn parse_points_value(payload: &serde_json::Value) -> Vec<ControlPoint> {
    let Some(points) = payload
        .get("drag_points")
        .and_then(serde_json::Value::as_array)
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for point in points.iter().take(MAX_POINTS_PER_ITEM) {
        let Some(parsed) = parse_xy(Some(point)) else {
            continue;
        };
        let smooth = read_bool(point, "smooth", false);
        out.push(ControlPoint {
            point: parsed,
            smooth,
        });
    }
    out
}

fn point_distance_to_segment(point: Point, a: Point, b: Point) -> f64 {
    point_segment_projection(point, a, b).0
}

fn point_segment_projection(point: Point, a: Point, b: Point) -> (f64, f64) {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let length_squared = dx * dx + dy * dy;
    if length_squared < 1e-18 {
        return (point.distance(a), 0.0);
    }
    let t = (((point.x - a.x) * dx + (point.y - a.y) * dy) / length_squared).clamp(0.0, 1.0);
    let projected = Point::new(a.x + t * dx, a.y + t * dy);
    (point.distance(projected), t)
}

fn orientation(a: Point, b: Point, c: Point) -> f64 {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
}

fn point_on_segment(point: Point, a: Point, b: Point, epsilon: f64) -> bool {
    point.x >= a.x.min(b.x) - epsilon
        && point.x <= a.x.max(b.x) + epsilon
        && point.y >= a.y.min(b.y) - epsilon
        && point.y <= a.y.max(b.y) + epsilon
}

fn segments_intersect(a1: Point, a2: Point, b1: Point, b2: Point) -> bool {
    let d1 = orientation(a1, a2, b1);
    let d2 = orientation(a1, a2, b2);
    let d3 = orientation(b1, b2, a1);
    let d4 = orientation(b1, b2, a2);
    let eps = 1e-9;
    if ((d1 > eps && d2 < -eps) || (d1 < -eps && d2 > eps))
        && ((d3 > eps && d4 < -eps) || (d3 < -eps && d4 > eps))
    {
        return true;
    }
    (d1.abs() <= eps && point_on_segment(b1, a1, a2, 1e-6))
        || (d2.abs() <= eps && point_on_segment(b2, a1, a2, 1e-6))
        || (d3.abs() <= eps && point_on_segment(a1, b1, b2, 1e-6))
        || (d4.abs() <= eps && point_on_segment(a2, b1, b2, 1e-6))
}

#[derive(Debug, Clone, Copy)]
struct SegmentCandidate {
    distance: f64,
    ta_lo: f64,
    ta_hi: f64,
    tb_lo: f64,
    tb_hi: f64,
}

/// Closest point candidates between two 2D segments. Parallel/collinear
/// segments can have a whole interval of equally close points; the interval is
/// returned so Z overlap can be solved analytically over it.
fn segment_closest_candidates(a1: Point, a2: Point, b1: Point, b2: Point) -> Vec<SegmentCandidate> {
    let mut raw = Vec::new();
    if segments_intersect(a1, a2, b1, b2) {
        let rx = a2.x - a1.x;
        let ry = a2.y - a1.y;
        let sx = b2.x - b1.x;
        let sy = b2.y - b1.y;
        let denominator = rx * sy - ry * sx;
        if denominator.abs() > 1e-12 {
            let qpx = b1.x - a1.x;
            let qpy = b1.y - a1.y;
            let t = ((qpx * sy - qpy * sx) / denominator).clamp(0.0, 1.0);
            let u = ((qpx * ry - qpy * rx) / denominator).clamp(0.0, 1.0);
            raw.push(SegmentCandidate {
                distance: 0.0,
                ta_lo: t,
                ta_hi: t,
                tb_lo: u,
                tb_hi: u,
            });
        }
    }
    let add_point = |raw: &mut Vec<SegmentCandidate>, distance: f64, ta: f64, tb: f64| {
        raw.push(SegmentCandidate {
            distance,
            ta_lo: ta,
            ta_hi: ta,
            tb_lo: tb,
            tb_hi: tb,
        });
    };
    let (d0, t0) = point_segment_projection(a1, b1, b2);
    let (d1, t1) = point_segment_projection(a2, b1, b2);
    let (d2, u2) = point_segment_projection(b1, a1, a2);
    let (d3, u3) = point_segment_projection(b2, a1, a2);
    add_point(&mut raw, d0, 0.0, t0);
    add_point(&mut raw, d1, 1.0, t1);
    add_point(&mut raw, d2, u2, 0.0);
    add_point(&mut raw, d3, u3, 1.0);
    let ax = a2.x - a1.x;
    let ay = a2.y - a1.y;
    let bx = b2.x - b1.x;
    let by = b2.y - b1.y;
    let a_len = (ax * ax + ay * ay).sqrt();
    let b_len = (bx * bx + by * by).sqrt();
    if a_len > POINT_EPSILON
        && b_len > POINT_EPSILON
        && (ax * by - ay * bx).abs() <= 1e-9 * a_len * b_len
    {
        let len2 = ax * ax + ay * ay;
        let tb1 = ((b1.x - a1.x) * ax + (b1.y - a1.y) * ay) / len2;
        let tb2 = ((b2.x - a1.x) * ax + (b2.y - a1.y) * ay) / len2;
        let lo = tb1.min(tb2).max(0.0);
        let hi = tb1.max(tb2).min(1.0);
        if hi >= lo - 1e-9 {
            let lo = lo.clamp(0.0, 1.0);
            let hi = hi.clamp(0.0, 1.0);
            let point_lo = Point::new(a1.x + ax * lo, a1.y + ay * lo);
            let point_hi = Point::new(a1.x + ax * hi, a1.y + ay * hi);
            let (distance_lo, tb_lo) = point_segment_projection(point_lo, b1, b2);
            let (distance_hi, tb_hi) = point_segment_projection(point_hi, b1, b2);
            raw.push(SegmentCandidate {
                distance: distance_lo.min(distance_hi),
                ta_lo: lo,
                ta_hi: hi,
                tb_lo,
                tb_hi,
            });
        }
    }
    let Some(min_distance) = raw
        .iter()
        .map(|candidate| candidate.distance)
        .reduce(f64::min)
    else {
        return Vec::new();
    };
    raw.into_iter()
        .filter(|candidate| candidate.distance <= min_distance + 1e-7)
        .collect()
}

fn affine_less_zero_interval(value_at_zero: f64, value_at_one: f64) -> Option<(f64, f64)> {
    let slope = value_at_one - value_at_zero;
    if slope.abs() <= 1e-12 {
        return (value_at_zero < 0.0).then_some((0.0, 1.0));
    }
    let root = -value_at_zero / slope;
    if slope > 0.0 {
        let hi = root.min(1.0);
        if hi <= 0.0 { None } else { Some((0.0, hi)) }
    } else {
        let lo = root.max(0.0);
        if lo >= 1.0 { None } else { Some((lo, 1.0)) }
    }
}

fn segment_candidate_z_overlaps(
    first: &Segment,
    second: &Segment,
    candidate: &SegmentCandidate,
) -> bool {
    let first_lo = first.local_z_range(candidate.ta_lo);
    let first_hi = first.local_z_range(candidate.ta_hi);
    let second_lo = second.local_z_range(candidate.tb_lo);
    let second_hi = second.local_z_range(candidate.tb_hi);
    let Some(first_interval) =
        affine_less_zero_interval(first_lo.0 - second_lo.1, first_hi.0 - second_hi.1)
    else {
        return false;
    };
    let Some(second_interval) =
        affine_less_zero_interval(second_lo.0 - first_lo.1, second_hi.0 - first_hi.1)
    else {
        return false;
    };
    let lo = first_interval.0.max(second_interval.0);
    let hi = first_interval.1.min(second_interval.1);
    hi > lo + 1e-12
}

#[derive(Debug, Clone, Copy)]
struct GapContact {
    gap: f64,
    first_z: (f64, f64),
    second_z: (f64, f64),
}

fn segment_z_span(segment: &Segment, t_lo: f64, t_hi: f64) -> (f64, f64) {
    let first = segment.local_z_range(t_lo);
    let second = segment.local_z_range(t_hi);
    (first.0.min(second.0), first.1.max(second.1))
}

fn closest_candidates_z_overlap(
    first: &Segment,
    second: &Segment,
    candidates: &[SegmentCandidate],
) -> Option<GapContact> {
    let mut best: Option<GapContact> = None;
    for candidate in candidates {
        if !segment_candidate_z_overlaps(first, second, candidate) {
            continue;
        }
        let gap = candidate.distance - first.radius - second.radius;
        if best.as_ref().is_none_or(|current| gap < current.gap) {
            best = Some(GapContact {
                gap,
                first_z: segment_z_span(first, candidate.ta_lo, candidate.ta_hi),
                second_z: segment_z_span(second, candidate.tb_lo, candidate.tb_hi),
            });
        }
    }
    best
}

fn segment_intersection_fractions(a: Point, b: Point, c: Point, d: Point) -> Vec<f64> {
    if !segments_intersect(a, b, c, d) {
        return Vec::new();
    }
    let rx = b.x - a.x;
    let ry = b.y - a.y;
    let sx = d.x - c.x;
    let sy = d.y - c.y;
    let denominator = rx * sy - ry * sx;
    if denominator.abs() > 1e-12 {
        let qpx = c.x - a.x;
        let qpy = c.y - a.y;
        let t = ((qpx * sy - qpy * sx) / denominator).clamp(0.0, 1.0);
        return vec![t];
    }
    let len2 = rx * rx + ry * ry;
    if len2 <= 1e-18 {
        return vec![0.0];
    }
    let tc = ((c.x - a.x) * rx + (c.y - a.y) * ry) / len2;
    let td = ((d.x - a.x) * rx + (d.y - a.y) * ry) / len2;
    let lo = tc.min(td).max(0.0);
    let hi = tc.max(td).min(1.0);
    if hi < lo - 1e-9 {
        return Vec::new();
    }
    let lo = lo.clamp(0.0, 1.0);
    let hi = hi.clamp(0.0, 1.0);
    let mut fractions = vec![lo, hi];
    let mid = (lo + hi) * 0.5;
    if mid > lo + 1e-9 && mid < hi - 1e-9 {
        fractions.push(mid);
    }
    fractions
}

fn circle_segment_overlap_intervals(
    a: Point,
    b: Point,
    center: Point,
    footprint_radius: f64,
    half_width_start: f64,
    half_width_end: f64,
    ball_radius: f64,
) -> Vec<(f64, f64)> {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let vx = a.x - center.x;
    let vy = a.y - center.y;
    let c = footprint_radius + half_width_start + ball_radius + TOUCH_EPSILON;
    let k = half_width_end - half_width_start;
    let qa = dx * dx + dy * dy - k * k;
    let qb = 2.0 * (vx * dx + vy * dy - c * k);
    let qc = vx * vx + vy * vy - c * c;
    let mut intervals = Vec::new();
    let add_clipped = |lo: f64, hi: f64, intervals: &mut Vec<(f64, f64)>| {
        let lo = lo.max(0.0);
        let hi = hi.min(1.0);
        if hi >= lo - 1e-12 {
            intervals.push((lo.clamp(0.0, 1.0), hi.clamp(0.0, 1.0)));
        }
    };
    if qa.abs() <= 1e-12 {
        if qb.abs() <= 1e-12 {
            if qc <= 0.0 {
                intervals.push((0.0, 1.0));
            }
        } else {
            let root = -qc / qb;
            if qb > 0.0 {
                add_clipped(f64::NEG_INFINITY, root, &mut intervals);
            } else {
                add_clipped(root, f64::INFINITY, &mut intervals);
            }
        }
        return intervals;
    }
    let discriminant = qb * qb - 4.0 * qa * qc;
    if discriminant < -1e-12 {
        if qa < 0.0 {
            intervals.push((0.0, 1.0));
        }
        return intervals;
    }
    let discriminant = discriminant.max(0.0);
    let root = discriminant.sqrt();
    let r1 = (-qb - root) / (2.0 * qa);
    let r2 = (-qb + root) / (2.0 * qa);
    let (lo, hi) = if r1 <= r2 { (r1, r2) } else { (r2, r1) };
    if qa > 0.0 {
        add_clipped(lo, hi, &mut intervals);
    } else {
        add_clipped(f64::NEG_INFINITY, lo, &mut intervals);
        add_clipped(hi, f64::INFINITY, &mut intervals);
    }
    intervals
}

fn point_on_segment_fraction(segment: &Segment, fraction: f64) -> Point {
    Point::new(
        segment.a.x + (segment.b.x - segment.a.x) * fraction,
        segment.a.y + (segment.b.y - segment.a.y) * fraction,
    )
}

fn point_in_polygon(point: Point, polygon: &[Point]) -> bool {
    if polygon.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = polygon.len() - 1;
    for index in 0..polygon.len() {
        let a = polygon[index];
        let b = polygon[j];
        if (a.y > point.y) != (b.y > point.y) {
            let x = (b.x - a.x) * (point.y - a.y) / (b.y - a.y) + a.x;
            if point.x < x {
                inside = !inside;
            }
        }
        j = index;
    }
    inside
}

fn all_collinear(points: &[Point]) -> bool {
    if points.len() < 3 {
        return true;
    }
    let mut line: Option<(Point, Point)> = None;
    for i in 0..points.len() {
        for j in (i + 1)..points.len() {
            if points[i].distance(points[j]) > POINT_EPSILON {
                line = Some((points[i], points[j]));
                break;
            }
        }
        if line.is_some() {
            break;
        }
    }
    let Some((a, b)) = line else {
        return true;
    };
    let length = a.distance(b);
    for point in points {
        let distance =
            ((b.x - a.x) * (point.y - a.y) - (b.y - a.y) * (point.x - a.x)).abs() / length;
        if distance > TOUCH_EPSILON {
            return false;
        }
    }
    true
}

fn has_consecutive_duplicate(points: &[ControlPoint], closed: bool) -> bool {
    if points.len() < 2 {
        return false;
    }
    for pair in points.windows(2) {
        if pair[0].point.distance(pair[1].point) <= POINT_EPSILON {
            return true;
        }
    }
    closed && points[0].point.distance(points[points.len() - 1].point) <= POINT_EPSILON
}

fn collapse_consecutive_duplicates(points: &[Point], closed: bool) -> Vec<Point> {
    let mut out: Vec<Point> = Vec::with_capacity(points.len());
    for point in points {
        if out
            .last()
            .is_none_or(|last| last.distance(*point) > POINT_EPSILON)
        {
            out.push(*point);
        }
    }
    if closed && out.len() > 1 {
        if let (Some(first), Some(last)) = (out.first(), out.last())
            && first.distance(*last) <= POINT_EPSILON
        {
            out.pop();
        }
    }
    out
}

fn polyline_self_intersects(points: &[Point], closed: bool) -> bool {
    let n = points.len();
    let segment_count = if closed { n } else { n.saturating_sub(1) };
    if segment_count < 3 {
        return false;
    }
    for i in 0..segment_count {
        let a1 = points[i];
        let a2 = points[(i + 1) % n];
        if a1.distance(a2) <= POINT_EPSILON {
            continue;
        }
        for j in (i + 1)..segment_count {
            if j == i + 1 || (closed && i == 0 && j == segment_count - 1) {
                continue;
            }
            let b1 = points[j];
            let b2 = points[(j + 1) % n];
            if b1.distance(b2) <= POINT_EPSILON {
                continue;
            }
            if segments_intersect(a1, a2, b1, b2) {
                return true;
            }
        }
    }
    false
}

fn catmull_rom(p0: Point, p1: Point, p2: Point, p3: Point, t: f64) -> Point {
    let t2 = t * t;
    let t3 = t2 * t;
    let x = 0.5
        * ((2.0 * p1.x)
            + (-p0.x + p2.x) * t
            + (2.0 * p0.x - 5.0 * p1.x + 4.0 * p2.x - p3.x) * t2
            + (-p0.x + 3.0 * p1.x - 3.0 * p2.x + p3.x) * t3);
    let y = 0.5
        * ((2.0 * p1.y)
            + (-p0.y + p2.y) * t
            + (2.0 * p0.y - 5.0 * p1.y + 4.0 * p2.y - p3.y) * t2
            + (-p0.y + 3.0 * p1.y - 3.0 * p2.y + p3.y) * t3);
    Point::new(x, y)
}

fn sampled_smooth_polyline(points: &[ControlPoint], closed: bool) -> Vec<Point> {
    if points.len() < 2 || !points.iter().any(|point| point.smooth) {
        return points.iter().map(|point| point.point).collect();
    }
    let n = points.len();
    let segment_count = if closed { n } else { n - 1 };
    let mut output = Vec::new();
    for index in 0..segment_count {
        let p1 = points[index];
        let p2 = points[(index + 1) % n];
        let curve = p1.smooth || p2.smooth;
        let p0 = if index == 0 {
            if closed { points[n - 1] } else { p1 }
        } else {
            points[index - 1]
        };
        let p3 = if index + 2 < n {
            points[index + 2]
        } else if closed {
            points[(index + 2) % n]
        } else {
            p2
        };
        if curve && p1.point.distance(p2.point) > POINT_EPSILON {
            const SAMPLES: usize = 6;
            for step in 0..SAMPLES {
                let t = step as f64 / SAMPLES as f64;
                output.push(catmull_rom(p0.point, p1.point, p2.point, p3.point, t));
            }
        } else {
            output.push(p1.point);
        }
    }
    if !closed && let Some(last) = points.last() {
        output.push(last.point);
    }
    output
}

fn spline_exceeds_deviation(points: &[ControlPoint], closed: bool) -> Option<f64> {
    if points.len() < 2 || !points.iter().any(|point| point.smooth) {
        return None;
    }
    let n = points.len();
    let segment_count = if closed { n } else { n - 1 };
    let mut worst: Option<f64> = None;
    for index in 0..segment_count {
        let p1 = points[index];
        let p2 = points[(index + 1) % n];
        if !(p1.smooth || p2.smooth) {
            continue;
        }
        let chord = p1.point.distance(p2.point);
        if chord <= POINT_EPSILON {
            continue;
        }
        let p0 = if index == 0 {
            if closed { points[n - 1] } else { p1 }
        } else {
            points[index - 1]
        };
        let p3 = if index + 2 < n {
            points[index + 2]
        } else if closed {
            points[(index + 2) % n]
        } else {
            p2
        };
        let mut deviation = 0.0_f64;
        for step in 1..8 {
            let t = step as f64 / 8.0;
            let sample = catmull_rom(p0.point, p1.point, p2.point, p3.point, t);
            deviation = deviation.max(point_distance_to_segment(sample, p1.point, p2.point));
        }
        let limit = SPLINE_MIN_DEVIATION.max(SPLINE_DEVIATION_RATIO * chord);
        if deviation > limit {
            worst = Some(worst.map_or(deviation, |current| current.max(deviation)));
        }
    }
    worst
}

fn build_shape(
    segments: Vec<Segment>,
    polygon: Option<Vec<Point>>,
    z_bottom: f64,
    z_top: f64,
    fallback_points: &[Point],
) -> Option<Shape> {
    if segments.is_empty() && polygon.is_none() {
        return None;
    }
    let mut x_min = f64::INFINITY;
    let mut x_max = f64::NEG_INFINITY;
    let mut y_min = f64::INFINITY;
    let mut y_max = f64::NEG_INFINITY;
    for segment in &segments {
        x_min = x_min.min(segment.a.x.min(segment.b.x) - segment.radius);
        x_max = x_max.max(segment.a.x.max(segment.b.x) + segment.radius);
        y_min = y_min.min(segment.a.y.min(segment.b.y) - segment.radius);
        y_max = y_max.max(segment.a.y.max(segment.b.y) + segment.radius);
    }
    if segments.is_empty() {
        for point in fallback_points {
            x_min = x_min.min(point.x);
            x_max = x_max.max(point.x);
            y_min = y_min.min(point.y);
            y_max = y_max.max(point.y);
        }
    }
    if !(x_min.is_finite() && x_max.is_finite() && y_min.is_finite() && y_max.is_finite()) {
        return None;
    }
    Some(Shape {
        segments,
        polygon,
        z_bottom,
        z_top,
        x_min,
        x_max,
        y_min,
        y_max,
    })
}

fn polygon_boundary_segments(
    points: &[Point],
    closed: bool,
    radius: f64,
    z_bottom: f64,
    z_top: f64,
) -> Vec<Segment> {
    let mut segments = Vec::new();
    if points.len() < 2 {
        return segments;
    }
    let segment_count = if closed {
        points.len()
    } else {
        points.len() - 1
    };
    for index in 0..segment_count {
        let a = points[index];
        let b = points[(index + 1) % points.len()];
        if a.distance(b) <= POINT_EPSILON {
            continue;
        }
        segments.push(Segment {
            a,
            b,
            radius,
            z_bottom,
            z_top,
            ramp_z: None,
            ramp_clearance: 0.0,
        });
    }
    segments
}

fn wall_height_range(payload: &serde_json::Value) -> (f64, f64) {
    let bottom = read_f64(payload, "height_bottom", 0.0);
    let top = read_f64(payload, "height_top", 50.0);
    if bottom <= top {
        (bottom, top)
    } else {
        (top, bottom)
    }
}

fn wall_is_slingshot(payload: &serde_json::Value) -> bool {
    if payload
        .get("slingshot_material")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|material| !material.is_empty())
    {
        return true;
    }
    payload
        .get("drag_points")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|points| {
            points.iter().any(|point| {
                point
                    .get("is_slingshot")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false)
            })
        })
}

fn two_point_wall_fix(a: Point, b: Point) -> String {
    let length = a.distance(b);
    if length <= POINT_EPSILON {
        return "Move the two drag points apart or remove the wall; for a straight wall use distinct points such as [{x: 0.0, y: 0.0}, {x: 100.0, y: 0.0}].".to_string();
    }
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let offset = 50.0 / length;
    let third = Point::new(
        (a.x + b.x) * 0.5 - dy * offset,
        (a.y + b.y) * 0.5 + dx * offset,
    );
    let fourth = Point::new(
        (a.x + b.x) * 0.5 + dy * offset,
        (a.y + b.y) * 0.5 - dx * offset,
    );
    format!(
        "Keep it if a straight line barrier is intended; to enclose a polygon add points such as ({:.1}, {:.1}) and ({:.1}, {:.1}).",
        third.x, third.y, fourth.x, fourth.y
    )
}
fn ramp_widths(payload: &serde_json::Value) -> (f64, f64) {
    let ramp_type = match payload.get("ramp_type") {
        Some(serde_json::Value::String(value)) => value.to_ascii_lowercase(),
        Some(serde_json::Value::Number(value)) => match value.as_u64() {
            Some(0) => "flat".to_string(),
            Some(1) => "four_wire".to_string(),
            Some(2) => "two_wire".to_string(),
            Some(3) => "three_wire_left".to_string(),
            Some(4) => "three_wire_right".to_string(),
            Some(5) => "one_wire".to_string(),
            _ => "flat".to_string(),
        },
        _ => "flat".to_string(),
    };
    match ramp_type.as_str() {
        "one_wire" => {
            // A one-wire ramp's full width is the wire diameter.
            let width = read_f64(payload, "wire_diameter", 8.0).max(0.0);
            (width, width)
        }
        "four_wire" | "two_wire" | "three_wire_left" | "three_wire_right" => {
            // Multi-wire ramps use the horizontal wire spacing.
            let width = read_f64(payload, "wire_distance_x", 38.0).max(0.0);
            (width, width)
        }
        _ => {
            let bottom = read_f64(payload, "width_bottom", 75.0);
            let top = read_f64(payload, "width_top", 60.0);
            (bottom.max(0.0), top.max(0.0))
        }
    }
}

fn build_ramp_info(
    points: &[Point],
    width_bottom: f64,
    width_top: f64,
    height_bottom: f64,
    height_top: f64,
) -> RampInfo {
    let mut cumulative = Vec::with_capacity(points.len());
    let mut total = 0.0;
    if !points.is_empty() {
        cumulative.push(0.0);
        for pair in points.windows(2) {
            total += pair[0].distance(pair[1]);
            cumulative.push(total);
        }
    }
    RampInfo {
        points: points.to_vec(),
        cumulative,
        total_length: total,
        width_bottom,
        width_top,
        height_bottom,
        height_top,
    }
}

fn build_ramp_collider(
    info: &RampInfo,
    ball_size: f64,
    name: &str,
    file: &str,
) -> Option<Collider> {
    if info.points.len() < 2 {
        return None;
    }
    let mut segments = Vec::new();
    for index in 0..info.points.len() - 1 {
        let a = info.points[index];
        let b = info.points[index + 1];
        if a.distance(b) <= POINT_EPSILON {
            continue;
        }
        let t0 = info.normalized_t(info.cumulative[index]);
        let t1 = info.normalized_t(info.cumulative[index + 1]);
        let za = info.height_bottom + (info.height_top - info.height_bottom) * t0;
        let zb = info.height_bottom + (info.height_top - info.height_bottom) * t1;
        let half_width = (info.half_width_at(info.cumulative[index])
            + info.half_width_at(info.cumulative[index + 1]))
            * 0.5;
        segments.push(Segment {
            a,
            b,
            radius: half_width.max(0.0),
            z_bottom: za.min(zb),
            z_top: za.max(zb) + ball_size,
            ramp_z: Some((za, zb)),
            ramp_clearance: ball_size,
        });
    }
    let z_bottom = segments
        .iter()
        .map(|segment| segment.z_bottom)
        .fold(f64::INFINITY, f64::min);
    let z_top = segments
        .iter()
        .map(|segment| segment.z_top)
        .fold(f64::NEG_INFINITY, f64::max);
    let shape = build_shape(segments, None, z_bottom, z_top, &info.points)?;
    Some(Collider {
        name: name.to_string(),
        file: file.to_string(),
        kind: ColliderKind::Ramp,
        shape,
        gap_check: true,
        ramp: Some(info.clone()),
    })
}

fn build_wall_collider(
    points: &[Point],
    payload: &serde_json::Value,
    name: &str,
    file: &str,
) -> Option<Collider> {
    if points.len() < 2 {
        return None;
    }
    let (z_bottom, z_top) = wall_height_range(payload);
    let closed = points.len() >= 3;
    let segments = polygon_boundary_segments(points, closed, 0.0, z_bottom, z_top);
    let polygon = closed.then(|| points.to_vec());
    let shape = build_shape(segments, polygon, z_bottom, z_top, points)?;
    let gap_check = points.len() >= 3;
    Some(Collider {
        name: name.to_string(),
        file: file.to_string(),
        kind: ColliderKind::Wall,
        shape,
        gap_check,
        ramp: None,
    })
}

fn build_bumper_collider(
    payload: &serde_json::Value,
    name: &str,
    file: &str,
    surfaces: &[SurfaceInfo],
) -> Option<Collider> {
    if !read_bool(payload, "is_collidable", true) {
        return None;
    }
    let center = parse_xy(payload.get("center"))?;
    let radius = read_f64(payload, "radius", 45.0).max(0.0);
    let height = read_f64(payload, "height_scale", 90.0).max(1.0);
    let surface = payload
        .get("surface")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let base = surface_height_at(surface, center, surfaces);
    let z_bottom = base;
    let z_top = base + height;
    let segment = Segment {
        a: center,
        b: center,
        radius,
        z_bottom,
        z_top,
        ramp_z: None,
        ramp_clearance: 0.0,
    };
    let shape = build_shape(vec![segment], None, z_bottom, z_top, &[center])?;
    Some(Collider {
        name: name.to_string(),
        file: file.to_string(),
        kind: ColliderKind::Bumper,
        shape,
        gap_check: true,
        ramp: None,
    })
}

fn build_flipper_collider(
    payload: &serde_json::Value,
    name: &str,
    file: &str,
    surfaces: &[SurfaceInfo],
) -> Option<Collider> {
    if !read_bool(payload, "is_enabled", true) {
        return None;
    }
    let center = parse_xy(payload.get("center"))?;
    let base_radius = read_f64(payload, "base_radius", 21.5).max(0.0);
    let end_radius = read_f64(payload, "end_radius", 13.0).max(0.0);
    let length = read_f64(payload, "flipper_radius_max", 130.0).max(0.0);
    let start_angle = read_f64(payload, "start_angle", 121.0);
    let radians = start_angle.to_radians();
    // vpin builds the flipper along +X, rotates it by 180 degrees and then
    // applies the start angle, so the tip runs opposite to (cos, sin).
    let tip = Point::new(
        center.x - length * radians.cos(),
        center.y - length * radians.sin(),
    );
    let radius = (base_radius.max(end_radius)).max(0.0);
    let height = read_f64(payload, "height", 50.0).max(1.0);
    let surface = payload
        .get("surface")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let base = surface_height_at(surface, center, surfaces);
    let z_bottom = base;
    let z_top = base + height;
    let segment = Segment {
        a: center,
        b: tip,
        radius,
        z_bottom,
        z_top,
        ramp_z: None,
        ramp_clearance: 0.0,
    };
    let shape = build_shape(vec![segment], None, z_bottom, z_top, &[center, tip])?;
    Some(Collider {
        name: name.to_string(),
        file: file.to_string(),
        kind: ColliderKind::Flipper,
        shape,
        gap_check: true,
        ramp: None,
    })
}

fn build_target_collider(payload: &serde_json::Value, name: &str, file: &str) -> Option<Collider> {
    if !read_bool(payload, "is_collidable", true) || read_bool(payload, "is_dropped", false) {
        return None;
    }
    let position = parse_xyz(payload.get("position"), [0.0, 0.0, 0.0]);
    let size = parse_xyz(payload.get("size"), [32.0, 32.0, 32.0]);
    let rotation = read_f64(payload, "rot_z", 0.0).to_radians();
    let half_x = size[0].abs() * 0.5;
    let half_y = size[1].abs() * 0.5;
    let center = Point::new(position[0], position[1]);
    let (sin_r, cos_r) = rotation.sin_cos();
    let corners = [
        (-half_x, -half_y),
        (half_x, -half_y),
        (half_x, half_y),
        (-half_x, half_y),
    ]
    .into_iter()
    .map(|(x, y)| {
        Point::new(
            center.x + x * cos_r - y * sin_r,
            center.y + x * sin_r + y * cos_r,
        )
    })
    .collect::<Vec<_>>();
    let z_bottom = position[2];
    let z_top = position[2] + size[2].abs().max(1.0);
    let segments = polygon_boundary_segments(&corners, true, 0.0, z_bottom, z_top);
    let shape = build_shape(segments, Some(corners.clone()), z_bottom, z_top, &corners)?;
    Some(Collider {
        name: name.to_string(),
        file: file.to_string(),
        kind: ColliderKind::Target,
        shape,
        gap_check: true,
        ramp: None,
    })
}

fn build_rubber_collider(
    points: &[Point],
    payload: &serde_json::Value,
    name: &str,
    file: &str,
) -> Option<Collider> {
    if !read_bool(payload, "is_collidable", true) || points.len() < 2 {
        return None;
    }
    let thickness = read_f64(payload, "thickness", 8.0).abs();
    let radius = (thickness * 0.5).max(0.0);
    let height = payload
        .get("hit_height")
        .and_then(serde_json::Value::as_f64)
        .filter(|value| value.is_finite())
        .unwrap_or_else(|| read_f64(payload, "height", 25.0))
        .max(1.0);
    let closed = points.len() >= 3;
    let segments = polygon_boundary_segments(points, closed, radius, 0.0, height);
    let polygon = closed.then(|| points.to_vec());
    let shape = build_shape(segments, polygon, 0.0, height, points)?;
    Some(Collider {
        name: name.to_string(),
        file: file.to_string(),
        kind: ColliderKind::Rubber,
        shape,
        gap_check: false,
        ramp: None,
    })
}

fn parse_trigger_footprint(payload: &serde_json::Value) -> TriggerFootprint {
    let shape = payload
        .get("shape")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("wire_a")
        .to_ascii_lowercase();
    let circle = shape == "star" || shape == "button";
    let radius = read_f64(payload, "radius", 25.0).max(1.0);
    let center = parse_xy(payload.get("center")).unwrap_or(Point::new(0.0, 0.0));
    if circle {
        return TriggerFootprint::Circle { center, radius };
    }
    let points: Vec<Point> = parse_points_value(payload)
        .into_iter()
        .map(|point| point.point)
        .collect();
    if points.len() >= 2 {
        TriggerFootprint::Polygon(points)
    } else {
        TriggerFootprint::Circle { center, radius }
    }
}

fn z_overlap(a_bottom: f64, a_top: f64, b_bottom: f64, b_top: f64) -> bool {
    a_bottom < b_top && b_bottom < a_top
}

fn pair_surface_gap(
    a: &Collider,
    b: &Collider,
    max_gap: f64,
    budget: &mut usize,
) -> Option<GapContact> {
    let bbox_gap_x = (a.shape.x_min - b.shape.x_max)
        .max(b.shape.x_min - a.shape.x_max)
        .max(0.0);
    let bbox_gap_y = (a.shape.y_min - b.shape.y_max)
        .max(b.shape.y_min - a.shape.y_max)
        .max(0.0);
    if bbox_gap_x * bbox_gap_x + bbox_gap_y * bbox_gap_y > (max_gap + TOUCH_EPSILON).powi(2) {
        return None;
    }
    let mut best: Option<GapContact> = None;
    for first in &a.shape.segments {
        for second in &b.shape.segments {
            if *budget == 0 {
                return best;
            }
            *budget -= 1;
            let candidates = segment_closest_candidates(first.a, first.b, second.a, second.b);
            let Some(contact) = closest_candidates_z_overlap(first, second, &candidates) else {
                continue;
            };
            if best
                .as_ref()
                .is_none_or(|current| contact.gap < current.gap)
            {
                best = Some(contact);
            }
        }
    }
    if let Some(polygon) = &a.shape.polygon {
        for segment in &b.shape.segments {
            for fraction in [0.0, 0.5, 1.0] {
                let point = point_on_segment_fraction(segment, fraction);
                if !point_in_polygon(point, polygon) {
                    continue;
                }
                let segment_z = segment.local_z_range(fraction);
                if z_overlap(a.shape.z_bottom, a.shape.z_top, segment_z.0, segment_z.1) {
                    let contact = GapContact {
                        gap: -segment.radius,
                        first_z: (a.shape.z_bottom, a.shape.z_top),
                        second_z: segment_z,
                    };
                    if best
                        .as_ref()
                        .is_none_or(|current| contact.gap < current.gap)
                    {
                        best = Some(contact);
                    }
                    break;
                }
            }
        }
    }
    if let Some(polygon) = &b.shape.polygon {
        for segment in &a.shape.segments {
            for fraction in [0.0, 0.5, 1.0] {
                let point = point_on_segment_fraction(segment, fraction);
                if !point_in_polygon(point, polygon) {
                    continue;
                }
                let segment_z = segment.local_z_range(fraction);
                if z_overlap(segment_z.0, segment_z.1, b.shape.z_bottom, b.shape.z_top) {
                    let contact = GapContact {
                        gap: -segment.radius,
                        first_z: segment_z,
                        second_z: (b.shape.z_bottom, b.shape.z_top),
                    };
                    if best
                        .as_ref()
                        .is_none_or(|current| contact.gap < current.gap)
                    {
                        best = Some(contact);
                    }
                    break;
                }
            }
        }
    }
    best
}

fn ramp_interference_gap(
    ramp: &Collider,
    other: &Collider,
    ball_radius: f64,
    budget: &mut usize,
) -> Option<GapContact> {
    let bbox_gap_x = (ramp.shape.x_min - other.shape.x_max)
        .max(other.shape.x_min - ramp.shape.x_max)
        .max(0.0);
    let bbox_gap_y = (ramp.shape.y_min - other.shape.y_max)
        .max(other.shape.y_min - ramp.shape.y_max)
        .max(0.0);
    if bbox_gap_x * bbox_gap_x + bbox_gap_y * bbox_gap_y > (ball_radius + TOUCH_EPSILON).powi(2) {
        return None;
    }
    let mut best: Option<GapContact> = None;
    for ramp_segment in &ramp.shape.segments {
        for other_segment in &other.shape.segments {
            if *budget == 0 {
                return best;
            }
            *budget -= 1;
            let candidates = segment_closest_candidates(
                ramp_segment.a,
                ramp_segment.b,
                other_segment.a,
                other_segment.b,
            );
            let Some(contact) =
                closest_candidates_z_overlap(ramp_segment, other_segment, &candidates)
            else {
                continue;
            };
            if best
                .as_ref()
                .is_none_or(|current| contact.gap < current.gap)
            {
                best = Some(contact);
            }
        }
        if let Some(polygon) = &other.shape.polygon {
            for fraction in [0.0, 0.5, 1.0] {
                let point = point_on_segment_fraction(ramp_segment, fraction);
                if !point_in_polygon(point, polygon) {
                    continue;
                }
                let ramp_z = ramp_segment.local_z_range(fraction);
                if z_overlap(ramp_z.0, ramp_z.1, other.shape.z_bottom, other.shape.z_top) {
                    let contact = GapContact {
                        gap: -ramp_segment.radius,
                        first_z: ramp_z,
                        second_z: (other.shape.z_bottom, other.shape.z_top),
                    };
                    if best
                        .as_ref()
                        .is_none_or(|current| contact.gap < current.gap)
                    {
                        best = Some(contact);
                    }
                    break;
                }
            }
        }
    }
    best
}

fn wall_points_match(first: &[Point], second: &[Point], epsilon: f64) -> bool {
    if first.len() != second.len() {
        return false;
    }
    if first.is_empty() {
        return true;
    }
    let matches_in_order = |offset: usize, reverse: bool| {
        (0..first.len()).all(|index| {
            let other_index = if reverse {
                (offset + first.len() - 1 - index) % first.len()
            } else {
                (offset + index) % first.len()
            };
            first[index].distance(second[other_index]) <= epsilon
        })
    };
    for offset in 0..first.len() {
        if matches_in_order(offset, false) || matches_in_order(offset, true) {
            return true;
        }
    }
    false
}

fn surface_height_at(surface_name: &str, point: Point, surfaces: &[SurfaceInfo]) -> f64 {
    if surface_name.trim().is_empty() {
        return 0.0;
    }
    let needle = surface_name.to_ascii_lowercase();
    for surface in surfaces {
        if surface.name().to_ascii_lowercase() != needle {
            continue;
        }
        // Prefer the first matching surface in deterministic item order.
        return match surface {
            SurfaceInfo::Wall { height_top, .. } => *height_top,
            SurfaceInfo::Ramp { ramp, .. } => {
                if ramp.points.is_empty() {
                    ramp.height_bottom
                } else {
                    ramp.nearest_to_point(point).1
                }
            }
        };
    }
    0.0
}

fn trigger_ramp_proximity(
    footprint: &TriggerFootprint,
    ramp: &RampInfo,
    ball_radius: f64,
) -> Option<(f64, f64, f64)> {
    if ramp.points.len() < 2 {
        return None;
    }
    let mut best: Option<(f64, f64, f64)> = None;
    let mut consider = |distance: f64, ramp_z: f64, half_width: f64| {
        if distance <= half_width + ball_radius + TOUCH_EPSILON
            && best.as_ref().is_none_or(|(best_distance, best_z, _)| {
                ramp_z > *best_z + HEIGHT_EPSILON
                    || ((ramp_z - *best_z).abs() <= HEIGHT_EPSILON && distance < *best_distance)
            })
        {
            best = Some((distance, ramp_z, half_width));
        }
    };
    let ramp_sample = |index: usize, fraction: f64| -> (Point, f64, f64) {
        let segment_start = ramp.points[index];
        let segment_end = ramp.points[index + 1];
        let point = Point::new(
            segment_start.x + (segment_end.x - segment_start.x) * fraction,
            segment_start.y + (segment_end.y - segment_start.y) * fraction,
        );
        let z = ramp.point_z_at_segment_fraction(index, fraction);
        let half_width = ramp.half_width_at(
            ramp.cumulative[index]
                + (ramp.cumulative[index + 1] - ramp.cumulative[index]) * fraction,
        );
        (point, z, half_width)
    };
    match footprint {
        TriggerFootprint::Circle { center, radius } => {
            for index in 0..ramp.points.len().saturating_sub(1) {
                let start = ramp.points[index];
                let end = ramp.points[index + 1];
                let half_width_start = ramp.half_width_at(ramp.cumulative[index]);
                let half_width_end = ramp.half_width_at(ramp.cumulative[index + 1]);
                let intervals = circle_segment_overlap_intervals(
                    start,
                    end,
                    *center,
                    *radius,
                    half_width_start,
                    half_width_end,
                    ball_radius,
                );
                for (lo, hi) in intervals {
                    for fraction in [lo, hi] {
                        let (point, z, half_width) = ramp_sample(index, fraction);
                        let distance = point.distance(*center);
                        consider((distance - radius).max(0.0), z, half_width);
                    }
                }
            }
        }
        TriggerFootprint::Polygon(points) => {
            let samples = footprint.representative_points();
            for sample in &samples {
                let (distance, z, half_width) = ramp.nearest_to_point(*sample);
                consider(distance, z, half_width);
            }
            for index in 0..ramp.points.len().saturating_sub(1) {
                let a = ramp.points[index];
                let b = ramp.points[index + 1];
                for step in 0..=4 {
                    let fraction = step as f64 / 4.0;
                    let (ramp_point, z, half_width) = ramp_sample(index, fraction);
                    let distance = if points.len() >= 3 && point_in_polygon(ramp_point, points) {
                        0.0
                    } else if points.len() >= 2 {
                        let mut min = f64::INFINITY;
                        let segment_count = if points.len() >= 3 {
                            points.len()
                        } else {
                            points.len() - 1
                        };
                        for edge in 0..segment_count {
                            let p1 = points[edge];
                            let p2 = points[(edge + 1) % points.len()];
                            min = min.min(point_distance_to_segment(ramp_point, p1, p2));
                        }
                        min
                    } else {
                        f64::INFINITY
                    };
                    consider(distance, z, half_width);
                }
                if points.len() >= 2 {
                    let segment_count = if points.len() >= 3 {
                        points.len()
                    } else {
                        points.len() - 1
                    };
                    for edge in 0..segment_count {
                        let p1 = points[edge];
                        let p2 = points[(edge + 1) % points.len()];
                        for fraction in segment_intersection_fractions(a, b, p1, p2) {
                            let (_, z, half_width) = ramp_sample(index, fraction);
                            consider(0.0, z, half_width);
                        }
                    }
                }
            }
        }
    }
    best
}

fn kicker_aim_wall_hit(
    kicker: &KickerInfo,
    kicker_z: (f64, f64),
    colliders: &[Collider],
    ball_size: f64,
    budget: &mut usize,
) -> Option<(String, f64, (f64, f64), (f64, f64))> {
    let radians = kicker.orientation.to_radians();
    let direction = Point::new(radians.cos(), radians.sin());
    if !direction.x.is_finite() || !direction.y.is_finite() {
        return None;
    }
    let probe = (kicker.radius.max(1.0) + ball_size).min(KICKER_AIM_MAX_PROBE);
    let start = kicker.center;
    let end = Point::new(start.x + direction.x * probe, start.y + direction.y * probe);
    let mut best: Option<(String, f64, (f64, f64), (f64, f64))> = None;
    for collider in colliders {
        if collider.kind != ColliderKind::Wall {
            continue;
        }
        for segment in &collider.shape.segments {
            if *budget == 0 {
                return best;
            }
            *budget -= 1;
            for fraction in segment_intersection_fractions(start, end, segment.a, segment.b) {
                if fraction <= 0.0 {
                    continue;
                }
                let aim_point = Point::new(
                    start.x + (end.x - start.x) * fraction,
                    start.y + (end.y - start.y) * fraction,
                );
                let (_, wall_t) = point_segment_projection(aim_point, segment.a, segment.b);
                let wall_z = segment.local_z_range(wall_t);
                if !z_overlap(kicker_z.0, kicker_z.1, wall_z.0, wall_z.1) {
                    continue;
                }
                let distance = aim_point.distance(kicker.center);
                if best.as_ref().is_none_or(|current| distance < current.1) {
                    best = Some((collider.name.clone(), distance, wall_z, kicker_z));
                }
            }
        }
    }
    best
}

/// Validates a `.vpx` table by expanding only its game items and script into
/// a private temporary directory, then running [`validate_directory`].
pub fn validate_vpx(table_path: &Path) -> Result<Report> {
    let table = vpin::vpx::read(table_path)
        .map_err(|error| anyhow::anyhow!("Cannot read table geometry: {error}"))?;
    let staging = tempfile::tempdir().context("Cannot create geometry staging directory")?;
    let options = vpin::vpx::expanded::ExpandOptions::new().filter(|path: &Path| {
        let text = path.to_string_lossy().replace('\\', "/");
        text == "gameitems.json" || text.starts_with("gameitems/") || text == "script.vbs"
    });
    vpin::vpx::expanded::write(&table, &staging.path().to_path_buf(), &options)
        .map_err(|error| anyhow::anyhow!("Cannot expand table geometry: {error}"))?;
    validate_directory(staging.path())
}

fn collect_surfaces(items: &[LoadedItem]) -> Vec<SurfaceInfo> {
    let mut surfaces = Vec::new();
    for item in items {
        match item.kind.as_str() {
            "Wall" => {
                let (_, height_top) = wall_height_range(&item.payload);
                surfaces.push(SurfaceInfo::Wall {
                    name: item.name.clone(),
                    height_top,
                });
            }
            "Ramp" => {
                let points = parse_points_value(&item.payload);
                let control_points: Vec<Point> = points.iter().map(|point| point.point).collect();
                let (width_bottom, width_top) = ramp_widths(&item.payload);
                let height_bottom = read_f64(&item.payload, "height_bottom", 0.0);
                let height_top = read_f64(&item.payload, "height_top", 50.0);
                let info = build_ramp_info(
                    &control_points,
                    width_bottom,
                    width_top,
                    height_bottom,
                    height_top,
                );
                surfaces.push(SurfaceInfo::Ramp {
                    name: item.name.clone(),
                    ramp: info,
                });
            }
            _ => {}
        }
    }
    surfaces
}

/// Validates an extracted table directory and returns a bounded static
/// geometry preflight report.
pub fn validate_directory(directory: &Path) -> Result<Report> {
    validate_directory_with_options(directory, Options::default())
}

/// Validates an extracted table directory with optional opt-in checks.
///
/// The default [`Options::default`] preserves the bounded static preflight
/// report; `kicker_aim` adds the advisory `kicker.aim-blocked` check.
pub fn validate_directory_with_options(directory: &Path, options: Options) -> Result<Report> {
    let root = dunce::canonicalize(directory)
        .with_context(|| format!("Cannot resolve {}", directory.display()))?;
    let metadata = fs::metadata(&root).context("Cannot inspect extracted directory")?;
    if !metadata.is_dir() {
        bail!("{} is not a directory", directory.display());
    }
    let mut notes = Vec::new();
    let script = load_script(&root, &mut notes);
    let script_present = script.is_some();
    let ball_size = script
        .as_deref()
        .and_then(ball_size_from_script)
        .unwrap_or(DEFAULT_BALL_SIZE);
    if !script_present {
        notes.push(format!(
            "script.vbs absent; BallSize defaults to {DEFAULT_BALL_SIZE:.1} VPU"
        ));
    } else if ball_size_from_script(script.as_deref().unwrap_or_default()).is_none() {
        notes.push(format!(
            "script.vbs has no literal Const BallSize; BallSize defaults to {DEFAULT_BALL_SIZE:.1} VPU"
        ));
    }
    let ball_radius = ball_size * 0.5;

    let (items, item_files) = load_items(&root, &mut notes);
    notes.push(
        "static geometry analysis only; this is not a physics simulation and VPX was not launched"
            .to_string(),
    );
    notes.push(
        "geometry is approximated from stored control points, widths and heights; generated VPX collision meshes may differ"
            .to_string(),
    );

    let mut counts = Counts::default();
    counts.files_scanned = item_files + usize::from(script_present);
    counts.items = items.len();

    let mut collector = Collector::new();
    let mut colliders: Vec<Collider> = Vec::new();
    let mut triggers: Vec<TriggerInfo> = Vec::new();
    let mut walls_for_duplicates: Vec<WallRecord> = Vec::new();

    let mut kickers: Vec<KickerInfo> = Vec::new();
    let surfaces = collect_surfaces(&items);

    for item in &items {
        let payload = &item.payload;
        match item.kind.as_str() {
            "Wall" => {
                counts.walls += 1;
                let mut points = parse_points_value(payload);
                let mut control_points: Vec<Point> =
                    points.iter().map(|point| point.point).collect();
                if control_points.len() >= 3
                    && control_points[0]
                        .distance(*control_points.last().unwrap_or(&control_points[0]))
                        <= POINT_EPSILON
                {
                    control_points.pop();
                    points.pop();
                }
                let (height_bottom, height_top) = wall_height_range(payload);
                if control_points.len() >= 2 {
                    walls_for_duplicates.push(WallRecord {
                        name: item.name.clone(),
                        file: item.file.clone(),
                        points: control_points.clone(),
                        z_bottom: height_bottom,
                        z_top: height_top,
                    });
                }
                if control_points.len() == 2 {
                    let slingshot = wall_is_slingshot(payload);
                    let distinct = control_points[0].distance(control_points[1]) > POINT_EPSILON;
                    if slingshot {
                        collector.push(
                            "error",
                            codes::WALL_DEGENERATE_TWO_POINT,
                            Some(&item.file),
                            Some(&item.name),
                            Vec::new(),
                            format!(
                                "slingshot wall '{}' has only two drag points; a slingshot needs at least three non-collinear points",
                                item.name
                            ),
                            &two_point_wall_fix(control_points[0], control_points[1]),
                        );
                    } else if !distinct {
                        collector.push(
                            "error",
                            codes::WALL_DEGENERATE_TWO_POINT,
                            Some(&item.file),
                            Some(&item.name),
                            Vec::new(),
                            format!(
                                "wall '{}' has two coincident drag points and no linear extent",
                                item.name
                            ),
                            &two_point_wall_fix(control_points[0], control_points[1]),
                        );
                    } else {
                        let collidable = read_bool(payload, "is_collidable", true);
                        let severity = if collidable { "warning" } else { "info" };
                        collector.push(
                            severity,
                            codes::WALL_DEGENERATE_TWO_POINT,
                            Some(&item.file),
                            Some(&item.name),
                            Vec::new(),
                            format!(
                                "wall '{}' has two drag points; VPX accepts it as a straight zero-thickness wall segment rather than an enclosing polygon",
                                item.name
                            ),
                            &two_point_wall_fix(control_points[0], control_points[1]),
                        );
                    }
                } else if control_points.len() < 2 {
                    collector.push(
                        "error",
                        codes::WALL_DEGENERATE_POINTS,
                        Some(&item.file),
                        Some(&item.name),
                        Vec::new(),
                        format!(
                            "wall '{}' has {} drag point(s); a closed wall needs at least three",
                            item.name,
                            control_points.len()
                        ),
                        "Add drag points so the wall forms a closed polygon, for example [{x: 0.0, y: 0.0}, {x: 100.0, y: 0.0}, {x: 50.0, y: 60.0}].",
                    );
                } else {
                    if has_consecutive_duplicate(&points, true) {
                        collector.push(
                            "warning",
                            codes::WALL_DUPLICATE_POINTS,
                            Some(&item.file),
                            Some(&item.name),
                            Vec::new(),
                            format!("wall '{}' has adjacent duplicate drag points", item.name),
                            "Remove duplicate drag points or merge the shared vertex.",
                        );
                    }
                    if all_collinear(&control_points) {
                        collector.push(
                            "error",
                            codes::WALL_COLLINEAR_ZERO_THICKNESS,
                            Some(&item.file),
                            Some(&item.name),
                            Vec::new(),
                            format!(
                                "wall '{}' is lane-collinear with zero enclosed area (zero-thickness collider)",
                                item.name
                            ),
                            "Give the wall a non-collinear outline with real width, or remove the redundant segment.",
                        );
                    }
                }

                // Spline / endpoint checks for walls.
                if control_points.len() >= 2 {
                    if points.first().is_some_and(|point| point.smooth)
                        || points.last().is_some_and(|point| point.smooth)
                    {
                        let which = match (
                            points.first().is_some_and(|point| point.smooth),
                            points.last().is_some_and(|point| point.smooth),
                        ) {
                            (true, true) => "first and last",
                            (true, false) => "first",
                            _ => "last",
                        };
                        collector.push(
                            "warning",
                            codes::WALL_ENDPOINT_SMOOTH,
                            Some(&item.file),
                            Some(&item.name),
                            Vec::new(),
                            format!(
                                "wall '{}' has smooth=true on its {} drag point; endpoint smoothing can overshoot the stored outline",
                                item.name, which
                            ),
                            "Set smooth=false on the first and last drag points unless the overshoot is intentional and reviewed.",
                        );
                    }
                    let closed = control_points.len() >= 3;
                    let cleaned = collapse_consecutive_duplicates(&control_points, closed);
                    let control_self = polyline_self_intersects(&cleaned, closed);
                    let sampled = collapse_consecutive_duplicates(
                        &sampled_smooth_polyline(&points, closed),
                        closed,
                    );
                    let sampled_self = polyline_self_intersects(&sampled, closed);
                    if control_self || sampled_self {
                        collector.push(
                            "error",
                            codes::WALL_SELF_INTERSECTION,
                            Some(&item.file),
                            Some(&item.name),
                            Vec::new(),
                            format!(
                                "wall '{}' polyline self-intersects{}",
                                item.name,
                                if sampled_self && !control_self {
                                    " after spline smoothing"
                                } else {
                                    ""
                                }
                            ),
                            "Reorder or separate the drag points so the outline is a simple polygon.",
                        );
                    }
                    if let Some(deviation) = spline_exceeds_deviation(&points, closed) {
                        collector.push(
                            "warning",
                            codes::WALL_SPLINE_DEVIATION,
                            Some(&item.file),
                            Some(&item.name),
                            Vec::new(),
                            format!(
                                "wall '{}' smoothed spline deviates {:.1} VPU from its control polygon",
                                item.name, deviation
                            ),
                            "Reduce smoothing or move the control points so the spline stays near the intended wall outline.",
                        );
                    }
                }

                if read_bool(payload, "is_collidable", true)
                    && let Some(collider) =
                        build_wall_collider(&control_points, payload, &item.name, &item.file)
                {
                    colliders.push(collider);
                }
            }
            "Ramp" => {
                counts.ramps += 1;
                let points = parse_points_value(payload);
                let control_points: Vec<Point> = points.iter().map(|point| point.point).collect();
                let (width_bottom, width_top) = ramp_widths(payload);
                let height_bottom = read_f64(payload, "height_bottom", 0.0);
                let height_top = read_f64(payload, "height_top", 50.0);
                let info = build_ramp_info(
                    &control_points,
                    width_bottom,
                    width_top,
                    height_bottom,
                    height_top,
                );

                if control_points.len() >= 2 {
                    if points.first().is_some_and(|point| point.smooth)
                        || points.last().is_some_and(|point| point.smooth)
                    {
                        let which = match (
                            points.first().is_some_and(|point| point.smooth),
                            points.last().is_some_and(|point| point.smooth),
                        ) {
                            (true, true) => "first and last",
                            (true, false) => "first",
                            _ => "last",
                        };
                        collector.push(
                            "warning",
                            codes::RAMP_ENDPOINT_SMOOTH,
                            Some(&item.file),
                            Some(&item.name),
                            Vec::new(),
                            format!(
                                "ramp '{}' has smooth=true on its {} drag point; endpoint smoothing can overshoot the entry or exit",
                                item.name, which
                            ),
                            "Set smooth=false on the first and last ramp drag points so the entry and exit stay on the stored line.",
                        );
                    }
                    let cleaned = collapse_consecutive_duplicates(&control_points, false);
                    let control_self = polyline_self_intersects(&cleaned, false);
                    let sampled = collapse_consecutive_duplicates(
                        &sampled_smooth_polyline(&points, false),
                        false,
                    );
                    let sampled_self = polyline_self_intersects(&sampled, false);
                    if control_self || sampled_self {
                        collector.push(
                            "error",
                            codes::RAMP_SELF_INTERSECTION,
                            Some(&item.file),
                            Some(&item.name),
                            Vec::new(),
                            format!(
                                "ramp '{}' centerline self-intersects{}",
                                item.name,
                                if sampled_self && !control_self {
                                    " after spline smoothing"
                                } else {
                                    ""
                                }
                            ),
                            "Reorder or separate the ramp drag points so the path does not cross itself.",
                        );
                    }
                    if let Some(deviation) = spline_exceeds_deviation(&points, false) {
                        collector.push(
                            "warning",
                            codes::RAMP_SPLINE_DEVIATION,
                            Some(&item.file),
                            Some(&item.name),
                            Vec::new(),
                            format!(
                                "ramp '{}' smoothed spline deviates {:.1} VPU from its control polyline",
                                item.name, deviation
                            ),
                            "Reduce smoothing or move the ramp control points so the spline does not overshoot.",
                        );
                    }
                }

                if read_bool(payload, "is_collidable", true)
                    && let Some(collider) =
                        build_ramp_collider(&info, ball_size, &item.name, &item.file)
                {
                    colliders.push(collider);
                }
            }
            "Bumper" => {
                counts.bumpers += 1;
                if let Some(collider) =
                    build_bumper_collider(payload, &item.name, &item.file, &surfaces)
                {
                    colliders.push(collider);
                }
            }
            "Flipper" => {
                counts.flippers += 1;
                if let Some(collider) =
                    build_flipper_collider(payload, &item.name, &item.file, &surfaces)
                {
                    colliders.push(collider);
                }
            }
            "HitTarget" => {
                counts.targets += 1;
                if let Some(collider) = build_target_collider(payload, &item.name, &item.file) {
                    colliders.push(collider);
                }
            }
            "Trigger" => {
                counts.triggers += 1;
                triggers.push(TriggerInfo {
                    name: item.name.clone(),
                    file: item.file.clone(),
                    hit_height: read_f64(payload, "hit_height", 50.0),
                    surface: payload
                        .get("surface")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    enabled: read_bool(payload, "is_enabled", true),
                    footprint: parse_trigger_footprint(payload),
                });
            }
            "Rubber" => {
                counts.rubbers += 1;
                let control_points: Vec<Point> = parse_points_value(payload)
                    .into_iter()
                    .map(|point| point.point)
                    .collect();
                if let Some(collider) =
                    build_rubber_collider(&control_points, payload, &item.name, &item.file)
                {
                    colliders.push(collider);
                }
            }

            "Kicker" => {
                if let Some(center) = parse_xy(payload.get("center")) {
                    kickers.push(KickerInfo {
                        name: item.name.clone(),
                        file: item.file.clone(),
                        center,
                        radius: read_f64(payload, "radius", 25.0).max(0.0),
                        orientation: read_f64(payload, "orientation", 0.0),
                        hit_height: read_f64(payload, "hit_height", 35.0).max(1.0),
                        surface: payload
                            .get("surface")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        enabled: read_bool(payload, "is_enabled", true),
                    });
                }
            }
            _ => {}
        }
    }

    // Duplicate wall geometry (forward, reversed or cyclically shifted).
    let mut duplicate_reported: BTreeSet<(usize, usize)> = BTreeSet::new();
    for first in 0..walls_for_duplicates.len() {
        for second in (first + 1)..walls_for_duplicates.len() {
            if walls_for_duplicates[first]
                .name
                .eq_ignore_ascii_case(&walls_for_duplicates[second].name)
                || (walls_for_duplicates[first].z_bottom - walls_for_duplicates[second].z_bottom)
                    .abs()
                    > TOUCH_EPSILON
                || (walls_for_duplicates[first].z_top - walls_for_duplicates[second].z_top).abs()
                    > TOUCH_EPSILON
            {
                continue;
            }
            if wall_points_match(
                &walls_for_duplicates[first].points,
                &walls_for_duplicates[second].points,
                DUPLICATE_WALL_EPSILON,
            ) && duplicate_reported.insert((first, second))
            {
                let first_wall = &walls_for_duplicates[first];
                let second_wall = &walls_for_duplicates[second];
                collector.push(
                    "warning",
                    codes::WALL_DUPLICATE_GEOMETRY,
                    Some(&second_wall.file),
                    Some(&second_wall.name),
                    vec![first_wall.name.clone()],
                    format!(
                        "wall '{}' duplicates the geometry of wall '{}'",
                        second_wall.name, first_wall.name
                    ),
                    "Remove the duplicate wall or make its geometry distinct.",
                );
            }
        }
    }

    if colliders.len() > MAX_COLLIDERS {
        notes.push(format!(
            "collider analysis limited to the first {MAX_COLLIDERS} of {} colliders",
            colliders.len()
        ));
        colliders.truncate(MAX_COLLIDERS);
    }
    counts.colliders = colliders.len();

    // Pairwise interference and clearance checks.
    let mut segment_budget = MAX_SEGMENT_PAIR_CHECKS;
    let mut pair_checks_truncated = false;
    'outer_pairs: for first_index in 0..colliders.len() {
        for second_index in (first_index + 1)..colliders.len() {
            if segment_budget == 0 {
                pair_checks_truncated = true;
                break 'outer_pairs;
            }
            let first = &colliders[first_index];
            let second = &colliders[second_index];
            let mut interfered = false;
            if first.kind == ColliderKind::Ramp || second.kind == ColliderKind::Ramp {
                let (ramp, other) = if first.kind == ColliderKind::Ramp {
                    (first, second)
                } else {
                    (second, first)
                };
                if let Some(contact) =
                    ramp_interference_gap(ramp, other, ball_radius, &mut segment_budget)
                    && contact.gap <= ball_radius + 1e-6
                {
                    interfered = true;
                    let detail = if contact.gap <= 0.0 {
                        format!("overlaps by {:.1} VPU", (-contact.gap).max(0.0))
                    } else {
                        format!(
                            "has only {:.1} VPU surface clearance (ball radius {:.1})",
                            contact.gap, ball_radius
                        )
                    };
                    collector.push(
                        "error",
                        codes::RAMP_COLLIDER_INTERFERENCE,
                        Some(&ramp.file),
                        Some(&ramp.name),
                        vec![other.name.clone()],
                        format!(
                            "ramp '{}' collider interferes with {} '{}' ({}): Z ramp {:.1}..{:.1} VPU vs {} {:.1}..{:.1} VPU; inflated centerline (half-width plus ball radius) meets the other collider",
                            ramp.name,
                            other.kind.label(),
                            other.name,
                            detail,
                            contact.first_z.0,
                            contact.first_z.1,
                            other.kind.label(),
                            contact.second_z.0,
                            contact.second_z.1
                        ),
                        "Move or reshape the ramp or the other collider so the ball path has clear separation.",
                    );
                }
            }
            if interfered {
                continue;
            }
            if !(first.gap_check && second.gap_check) {
                continue;
            }
            if let Some(contact) = pair_surface_gap(first, second, ball_size, &mut segment_budget)
                && contact.gap > TOUCH_EPSILON
                && contact.gap < ball_size - 1e-6
            {
                collector.push(
                    "warning",
                    codes::COLLIDER_NARROW_GAP,
                    Some(&first.file),
                    Some(&first.name),
                    vec![second.name.clone()],
                    format!(
                        "free gap between {} '{}' and {} '{}' is {:.1} VPU (Z {} {:.1}..{:.1} VPU vs {} {:.1}..{:.1} VPU); BallSize is {:.1} VPU",
                        first.kind.label(),
                        first.name,
                        second.kind.label(),
                        second.name,
                        contact.gap,
                        first.kind.label(),
                        contact.first_z.0,
                        contact.first_z.1,
                        second.kind.label(),
                        contact.second_z.0,
                        contact.second_z.1,
                        ball_size
                    ),
                    "Widen the gap to at least BallSize or remove/reshape one of the colliders.",
                );
            }
        }
    }

    if pair_checks_truncated {
        notes.push(format!(
            "collider pair analysis stopped after {MAX_SEGMENT_PAIR_CHECKS} segment pair checks; remaining pairs were not analysed"
        ));
    }

    // Trigger hit height versus nearby elevated ramps.
    let ramps: Vec<&Collider> = colliders
        .iter()
        .filter(|collider| collider.kind == ColliderKind::Ramp && collider.ramp.is_some())
        .collect();
    for trigger in &triggers {
        if !trigger.enabled {
            continue;
        }
        let trigger_center = trigger.footprint.center();
        let base_height = surface_height_at(&trigger.surface, trigger_center, &surfaces);
        let trigger_top = base_height + trigger.hit_height;
        let mut worst: Option<(f64, &str, f64)> = None;
        for ramp_collider in &ramps {
            let Some(ramp) = &ramp_collider.ramp else {
                continue;
            };
            let Some((_, ramp_z, _)) =
                trigger_ramp_proximity(&trigger.footprint, ramp, ball_radius)
            else {
                continue;
            };
            let required = ramp_z + ball_radius;
            if required > trigger_top + HEIGHT_EPSILON {
                let deficit = required - trigger_top;
                if worst.as_ref().is_none_or(|(best, _, _)| deficit > *best) {
                    worst = Some((deficit, ramp_collider.name.as_str(), required));
                }
            }
        }
        if let Some((_, ramp_name, required)) = worst {
            collector.push(
                "error",
                codes::TRIGGER_HIT_HEIGHT_BELOW_RAMP,
                Some(&trigger.file),
                Some(&trigger.name),
                vec![ramp_name.to_string()],
                format!(
                    "trigger '{}' hit height reaches {:.1} VPU, below nearby ramp '{}' surface plus ball radius ({:.1} VPU)",
                    trigger.name,
                    trigger_top,
                    ramp_name,
                    required
                ),
                "Raise the trigger hit_height above the ramp surface plus the ball radius, move the trigger off the elevated ramp, or set its surface to the ramp.",
            );
        }
    }

    if options.kicker_aim && !kickers.is_empty() {
        let mut aim_budget = MAX_KICKER_AIM_SEGMENT_CHECKS;
        for kicker in &kickers {
            if !kicker.enabled {
                continue;
            }
            let base_height = surface_height_at(&kicker.surface, kicker.center, &surfaces);
            let kicker_z = (base_height, base_height + kicker.hit_height);
            if let Some((wall_name, distance, wall_z, kicker_z)) =
                kicker_aim_wall_hit(kicker, kicker_z, &colliders, ball_size, &mut aim_budget)
            {
                collector.push(
                    "info",
                    codes::KICKER_AIM_BLOCKED,
                    Some(&kicker.file),
                    Some(&kicker.name),
                    vec![wall_name.clone()],
                    format!(
                        "kicker '{}' aim at {:.1} degrees meets wall '{}' after {:.1} VPU; Z kicker {:.1}..{:.1} VPU vs wall {:.1}..{:.1} VPU",
                        kicker.name,
                        kicker.orientation,
                        wall_name,
                        distance,
                        kicker_z.0,
                        kicker_z.1,
                        wall_z.0,
                        wall_z.1
                    ),
                    "Rotate the kicker orientation/aim away from the wall or move the kicker; orientation is a static heuristic because script Kick/KickXYZ supplies the actual ejection vector.",
                );
            }
        }
    }
    counts.findings = collector.findings.len() + collector.truncated;
    counts.findings_truncated = collector.truncated;
    if collector.truncated > 0 {
        notes.push(format!(
            "findings truncated at {MAX_FINDINGS}; {} additional finding(s) were not recorded",
            collector.truncated
        ));
    }

    if items.is_empty() {
        notes.push(
            "gameitems.json and gameitems/ absent or empty; no geometry was analysed".to_string(),
        );
    }
    let rules_not_run = if items.is_empty() {
        vec![NotRun {
            rule: "geometry".to_string(),
            reason: "no game items were found in the tree".to_string(),
        }]
    } else {
        Vec::new()
    };
    let mut rules_run = if items.is_empty() {
        Vec::new()
    } else {
        RULES_RUN.iter().map(|rule| (*rule).to_string()).collect()
    };
    if options.kicker_aim && !items.is_empty() {
        rules_run.push(KICKER_RULE_RUN.to_string());
    }
    let status = if counts.findings == 0 {
        "clean"
    } else {
        "findings"
    };
    Ok(Report {
        schema_version: SCHEMA_VERSION,
        status,
        ball_size,
        ball_radius,
        counts,
        findings: collector.findings,
        rules_run,
        rules_not_run,
        notes,
        runtime_tested: false,
    })
}
