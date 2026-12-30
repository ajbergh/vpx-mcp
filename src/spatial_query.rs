//! Read-only 2D spatial/collider inspection (WF-06).
//!
//! This module provides coordinate-distance and ball-size clearance queries
//! over stored table geometry. It deliberately reports static stored geometry
//! and stored flags; it is not a physics simulation and does not claim runtime
//! collision behavior. Supported shapes are walls, ramps, flippers, hit
//! targets, bumpers, triggers, kickers, spinners and rubbers.
use crate::change_plan;
use crate::gamedata_resilience::{self, GamedataWarning};
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use vpin::vpx::gameitem::{
    GameItemEnum, dragpoint::DragPoint, ramp::RampType, trigger::TriggerShape,
};
use vpin::vpx::{self};

pub const SCHEMA_VERSION: u32 = 1;
pub const DEFAULT_LIMIT: usize = 200;
pub const MAX_LIMIT: usize = 1000;
pub const DEFAULT_BALL_SIZE: f32 = 50.0;
pub const MAX_COORD: f32 = 100_000.0;
pub const MAX_RADIUS: f32 = 10_000.0;
pub const MAX_BALL_SIZE: f32 = 10_000.0;
const MAX_OBJECTS: usize = 20_000;
const MAX_COLLIDER_OBJECTS: usize = 1_000;
const MAX_POINTS_PER_ITEM: usize = 512;
const EPS: f64 = 1e-9;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TableIdentity {
    pub path: String,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct HeightInfo {
    /// Stored base/bottom elevation in VP units when the type stores one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom: Option<f32>,
    /// Stored top/height elevation in VP units when the type stores one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top: Option<f32>,
    /// Stored hit_height in VP units when the type stores one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hit_height: Option<f32>,
    /// Stored surface reference, when the type stores one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ClosestSegment {
    /// Zero-based vertex index of the segment start.
    pub start_index: usize,
    /// Zero-based vertex index of the segment end.
    pub end_index: usize,
    pub start: [f32; 2],
    pub end: [f32; 2],
    /// Closest point on the source segment centerline.
    pub projection: [f32; 2],
    /// Distance from the query point (or opposite collider point) to the projection.
    pub centerline_distance: f32,
    /// Collider radius around the segment at the projection (0 for plain edges).
    pub radius: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ClosestVertex {
    /// Zero-based vertex index in the stored shape.
    pub index: usize,
    pub point: [f32; 2],
    /// Euclidean distance from the query point (or opposite collider point) to the vertex.
    pub distance: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct NearbyObject {
    /// Zero-based stored game item index.
    pub index: usize,
    #[serde(rename = "type")]
    pub item_type: String,
    pub name: String,
    /// Non-negative 2D clearance in VP units to the stored collider footprint;
    /// 0 when the query point is on or inside the footprint.
    pub distance: f32,
    /// True when the query point (or opposite footprint) is inside a closed
    /// footprint or circle/tube.
    pub inside: bool,
    /// Closest feature kind: `segment`, `vertex` or `circle`.
    pub closest_kind: String,
    /// Closest point on the collider surface or source geometry.
    pub closest_point: [f32; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closest_segment: Option<ClosestSegment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closest_vertex: Option<ClosestVertex>,
    /// Stored collidability/active flag; `null` only when the type has no stored flag.
    pub collidable: Option<bool>,
    /// Where `collidable` came from: `is_collidable`, `is_enabled`, `default_true` or `implicit_true`.
    pub collidable_source: String,
    /// Stored enabled flag for types that have one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    pub height: HeightInfo,
    /// Shape model used for this query: `polygon`, `polyline`, `capped_path`,
    /// `capsule`, `circle` or `spinner_segment`.
    pub geometry_kind: String,
    /// Stored/derived radius when the shape has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f32>,
    /// Number of stored/derived vertices used (bounded per item).
    pub vertex_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct NearbyQueryEcho {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub types: Vec<String>,
    pub collidable_only: bool,
    pub limit: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct NearbyCounts {
    pub total_items: usize,
    pub supported_items: usize,
    pub skipped_invalid_geometry: usize,
    pub matched_items: usize,
    pub returned_items: usize,
    pub truncated: bool,
    pub items_truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct NearbyReport {
    pub schema_version: u32,
    pub table: TableIdentity,
    pub query: NearbyQueryEcho,
    pub counts: NearbyCounts,
    pub objects: Vec<NearbyObject>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<GamedataWarning>,
    pub runtime_tested: bool,
    pub note: String,
}

#[derive(Debug, Clone, Default)]
pub struct NearbyQuery {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub types: Vec<String>,
    pub collidable_only: bool,
    pub limit: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CollisionQueryEcho {
    pub ball_size: f32,
    pub ball_radius: f32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub types: Vec<String>,
    pub collidable_only: bool,
    pub limit: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CollisionCounts {
    pub total_items: usize,
    pub supported_items: usize,
    pub skipped_invalid_geometry: usize,
    pub objects_considered: usize,
    pub pairs_checked: usize,
    pub matched_pairs: usize,
    pub returned_pairs: usize,
    pub truncated: bool,
    pub objects_truncated: bool,
    pub items_truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CollisionFinding {
    /// `overlap` when the footprints touch or intersect, otherwise `narrow_gap`.
    pub code: String,
    /// Surface-to-surface 2D clearance in VP units (0 when overlapping/touching).
    pub gap: f32,
    pub ball_size: f32,
    /// True when both stored collidability flags are not false.
    pub both_collidable: bool,
    pub a: NearbyObject,
    pub b: NearbyObject,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CollisionReport {
    pub schema_version: u32,
    pub table: TableIdentity,
    pub query: CollisionQueryEcho,
    pub counts: CollisionCounts,
    pub collisions: Vec<CollisionFinding>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<GamedataWarning>,
    pub runtime_tested: bool,
    pub note: String,
}

#[derive(Debug, Clone, Default)]
pub struct CollisionQuery {
    pub ball_size: f32,
    pub types: Vec<String>,
    pub collidable_only: bool,
    pub limit: usize,
}

#[derive(Debug, Clone)]
enum Primitive {
    Circle {
        center: [f64; 2],
        radius: f64,
    },
    Capsule {
        from: [f64; 2],
        to: [f64; 2],
        radius_from: f64,
        radius_to: f64,
        start_index: usize,
        end_index: usize,
    },
}

#[derive(Debug, Clone)]
struct Shape {
    primitives: Vec<Primitive>,
    filled_polygon: Option<Vec<[f64; 2]>>,
    vertices: Vec<[f64; 2]>,
    geometry_kind: &'static str,
    radius: Option<f32>,
}

#[derive(Debug, Clone)]
struct Collider {
    index: usize,
    item_type: String,
    name: String,
    shape: Shape,
    collidable: Option<bool>,
    collidable_source: &'static str,
    enabled: Option<bool>,
    height: HeightInfo,
}

#[derive(Debug, Clone)]
struct PointHit {
    clearance: f64,
    inside: bool,
    surface_point: [f64; 2],
    kind: &'static str,
    centerline_distance: f64,
    primitive_index: usize,
}

#[derive(Debug, Clone)]
struct PrimitivePairHit {
    gap: f64,
    a_point: [f64; 2],
    b_point: [f64; 2],
    a_side: SideFeature,
    b_side: SideFeature,
    centerline_distance: f64,
}

#[derive(Debug, Clone)]
enum SideFeature {
    Circle {
        point: [f64; 2],
    },
    Capsule {
        from: [f64; 2],
        to: [f64; 2],
        radius: f64,
        start_index: usize,
        end_index: usize,
        projection: [f64; 2],
        centerline_distance: f64,
        t: f64,
        point: [f64; 2],
    },
}

#[derive(Debug, Clone)]
struct PairHit {
    gap: f64,
    a_point: [f64; 2],
    b_point: [f64; 2],
    a_side: SideFeature,
    b_side: SideFeature,
    /// True when the opposite footprint (b) is inside a's closed footprint.
    a_contains_b: bool,
    /// True when the opposite footprint (a) is inside b's closed footprint.
    b_contains_a: bool,
}

impl SideFeature {
    fn point(&self) -> [f64; 2] {
        match self {
            SideFeature::Circle { point } | SideFeature::Capsule { point, .. } => *point,
        }
    }
}

fn shape_representative_point(shape: &Shape) -> [f64; 2] {
    if !shape.vertices.is_empty() {
        let mut sum = [0.0, 0.0];
        for vertex in &shape.vertices {
            sum[0] += vertex[0];
            sum[1] += vertex[1];
        }
        let count = shape.vertices.len() as f64;
        return [sum[0] / count, sum[1] / count];
    }
    match shape.primitives.first() {
        Some(Primitive::Circle { center, .. }) => *center,
        Some(Primitive::Capsule { from, to, .. }) => {
            [(from[0] + to[0]) * 0.5, (from[1] + to[1]) * 0.5]
        }
        None => [0.0, 0.0],
    }
}

fn point_to_segment_distance(point: [f64; 2], from: [f64; 2], to: [f64; 2]) -> f64 {
    segment_projection(point, from, to).0
}

fn point_to_polygon_boundary_distance(point: [f64; 2], polygon: &[[f64; 2]]) -> f64 {
    let mut best = f64::INFINITY;
    for index in 0..polygon.len() {
        let from = polygon[index];
        let to = polygon[(index + 1) % polygon.len()];
        best = best.min(point_to_segment_distance(point, from, to));
    }
    best
}

fn point_inside_or_on_polygon(point: [f64; 2], polygon: &[[f64; 2]]) -> bool {
    point_in_polygon(point, polygon) || point_to_polygon_boundary_distance(point, polygon) <= EPS
}

fn segment_polygon_intersection_fractions(
    from: [f64; 2],
    to: [f64; 2],
    polygon: &[[f64; 2]],
) -> Vec<f64> {
    let mut fractions = vec![0.0, 1.0];
    let rx = to[0] - from[0];
    let ry = to[1] - from[1];
    let segment_len2 = rx * rx + ry * ry;
    for index in 0..polygon.len() {
        let edge_from = polygon[index];
        let edge_to = polygon[(index + 1) % polygon.len()];
        if !segments_intersect(from, to, edge_from, edge_to) {
            continue;
        }
        let sx = edge_to[0] - edge_from[0];
        let sy = edge_to[1] - edge_from[1];
        let denominator = rx * sy - ry * sx;
        if denominator.abs() > 1e-12 {
            let qpx = edge_from[0] - from[0];
            let qpy = edge_from[1] - from[1];
            let t = ((qpx * sy - qpy * sx) / denominator).clamp(0.0, 1.0);
            fractions.push(t);
        } else if segment_len2 > 1e-18 {
            for corner in [edge_from, edge_to] {
                let t = ((corner[0] - from[0]) * rx + (corner[1] - from[1]) * ry) / segment_len2;
                if (-1e-9..=1.0 + 1e-9).contains(&t) {
                    fractions.push(t.clamp(0.0, 1.0));
                }
            }
        }
    }
    fractions.sort_by(f64::total_cmp);
    fractions.dedup_by(|a, b| (*a - *b).abs() <= 1e-9);
    fractions
}

fn segment_inside_or_on_polygon(from: [f64; 2], to: [f64; 2], polygon: &[[f64; 2]]) -> bool {
    let fractions = segment_polygon_intersection_fractions(from, to, polygon);
    for fraction in &fractions {
        let point = [
            from[0] + (to[0] - from[0]) * fraction,
            from[1] + (to[1] - from[1]) * fraction,
        ];
        if !point_inside_or_on_polygon(point, polygon) {
            return false;
        }
    }
    for pair in fractions.windows(2) {
        let mid = (pair[0] + pair[1]) * 0.5;
        let point = [
            from[0] + (to[0] - from[0]) * mid,
            from[1] + (to[1] - from[1]) * mid,
        ];
        if !point_inside_or_on_polygon(point, polygon) {
            return false;
        }
    }
    true
}

fn quadratic_roots(a: f64, b: f64, c: f64) -> Vec<f64> {
    if a.abs() <= 1e-12 {
        if b.abs() <= 1e-12 {
            return Vec::new();
        }
        return vec![-c / b];
    }
    let discriminant = b * b - 4.0 * a * c;
    if discriminant < -1e-12 {
        return Vec::new();
    }
    let root = discriminant.max(0.0).sqrt();
    let r1 = (-b - root) / (2.0 * a);
    let r2 = (-b + root) / (2.0 * a);
    if (r1 - r2).abs() <= 1e-12 {
        vec![r1]
    } else {
        vec![r1, r2]
    }
}

fn min_capsule_to_point_clearance(
    from: [f64; 2],
    to: [f64; 2],
    radius_from: f64,
    radius_to: f64,
    point: [f64; 2],
    lo: f64,
    hi: f64,
) -> f64 {
    let dx = to[0] - from[0];
    let dy = to[1] - from[1];
    let vx = from[0] - point[0];
    let vy = from[1] - point[1];
    let qa = dx * dx + dy * dy;
    let qb = 2.0 * (vx * dx + vy * dy);
    let qc = vx * vx + vy * vy;
    let k = radius_to - radius_from;
    let eval = |t: f64| {
        let ddx = vx + t * dx;
        let ddy = vy + t * dy;
        let distance = (ddx * ddx + ddy * ddy).sqrt();
        distance - (radius_from + k * t)
    };
    let mut candidates = vec![lo, hi];
    if qa > 1e-12 {
        let factor = qa - k * k;
        let roots = quadratic_roots(
            4.0 * qa * factor,
            4.0 * qb * factor,
            qb * qb - 4.0 * k * k * qc,
        );
        for root in roots {
            if root > lo - 1e-9 && root < hi + 1e-9 {
                candidates.push(root.clamp(lo, hi));
            }
        }
    }
    candidates
        .into_iter()
        .map(eval)
        .reduce(f64::min)
        .unwrap_or(f64::INFINITY)
}

fn min_capsule_edge_clearance(
    from: [f64; 2],
    to: [f64; 2],
    radius_from: f64,
    radius_to: f64,
    edge_from: [f64; 2],
    edge_to: [f64; 2],
) -> f64 {
    let edge_dx = edge_to[0] - edge_from[0];
    let edge_dy = edge_to[1] - edge_from[1];
    let edge_len2 = edge_dx * edge_dx + edge_dy * edge_dy;
    if edge_len2 <= 1e-12 {
        return min_capsule_to_point_clearance(
            from,
            to,
            radius_from,
            radius_to,
            edge_from,
            0.0,
            1.0,
        );
    }
    let edge_len = edge_len2.sqrt();
    let dx = to[0] - from[0];
    let dy = to[1] - from[1];
    let u_at = |t: f64| {
        let px = from[0] + dx * t - edge_from[0];
        let py = from[1] + dy * t - edge_from[1];
        (px * edge_dx + py * edge_dy) / edge_len2
    };
    let u0 = u_at(0.0);
    let u1 = u_at(1.0);
    let mut breakpoints = vec![0.0, 1.0];
    if (u1 - u0).abs() > 1e-12 {
        for target in [0.0, 1.0] {
            let t = (target - u0) / (u1 - u0);
            if t > 0.0 && t < 1.0 {
                breakpoints.push(t);
            }
        }
    }
    breakpoints.sort_by(f64::total_cmp);
    breakpoints.dedup_by(|a, b| (*a - *b).abs() <= 1e-12);
    let k = radius_to - radius_from;
    let eval_line = |t: f64| {
        let px = from[0] + dx * t - edge_from[0];
        let py = from[1] + dy * t - edge_from[1];
        let cross = px * edge_dy - py * edge_dx;
        cross.abs() / edge_len - (radius_from + k * t)
    };
    let mut best = f64::INFINITY;
    for interval in breakpoints.windows(2) {
        let lo = interval[0];
        let hi = interval[1];
        let mid = (lo + hi) * 0.5;
        let u_mid = u_at(mid);
        let candidate = if u_mid <= 0.0 {
            min_capsule_to_point_clearance(from, to, radius_from, radius_to, edge_from, lo, hi)
        } else if u_mid >= 1.0 {
            min_capsule_to_point_clearance(from, to, radius_from, radius_to, edge_to, lo, hi)
        } else {
            let vx = from[0] - edge_from[0];
            let vy = from[1] - edge_from[1];
            let c0 = vx * edge_dy - vy * edge_dx;
            let c1 = dx * edge_dy - dy * edge_dx;
            let mut values = vec![eval_line(lo), eval_line(hi)];
            if c1.abs() > 1e-12 {
                let root = -c0 / c1;
                if root > lo && root < hi {
                    values.push(eval_line(root));
                }
            }
            values.into_iter().reduce(f64::min).unwrap_or(f64::INFINITY)
        };
        best = best.min(candidate);
    }
    best
}

fn shape_contains_in_polygon(polygon: &[[f64; 2]], contained: &Shape) -> bool {
    if contained
        .vertices
        .iter()
        .any(|point| !point_inside_or_on_polygon(*point, polygon))
    {
        return false;
    }
    for primitive in &contained.primitives {
        match primitive {
            Primitive::Circle { center, radius } => {
                if !point_inside_or_on_polygon(*center, polygon)
                    || point_to_polygon_boundary_distance(*center, polygon) < *radius - EPS
                {
                    return false;
                }
            }
            Primitive::Capsule {
                from,
                to,
                radius_from,
                radius_to,
                ..
            } => {
                if !segment_inside_or_on_polygon(*from, *to, polygon) {
                    return false;
                }
                for index in 0..polygon.len() {
                    let edge_from = polygon[index];
                    let edge_to = polygon[(index + 1) % polygon.len()];
                    if min_capsule_edge_clearance(
                        *from,
                        *to,
                        *radius_from,
                        *radius_to,
                        edge_from,
                        edge_to,
                    ) < -EPS
                    {
                        return false;
                    }
                }
            }
        }
    }
    true
}

fn shape_contains_in_circle(center: [f64; 2], radius: f64, contained: &Shape) -> bool {
    if contained
        .vertices
        .iter()
        .any(|point| point_distance(*point, center) > radius + EPS)
    {
        return false;
    }
    for primitive in &contained.primitives {
        match primitive {
            Primitive::Circle {
                center: inner_center,
                radius: inner_radius,
            } => {
                if point_distance(*inner_center, center) + *inner_radius > radius + EPS {
                    return false;
                }
            }
            Primitive::Capsule {
                from,
                to,
                radius_from,
                radius_to,
                ..
            } => {
                let midpoint = [(from[0] + to[0]) * 0.5, (from[1] + to[1]) * 0.5];
                let mid_radius = lerp(*radius_from, *radius_to, 0.5);
                for (point, point_radius) in [
                    (*from, *radius_from),
                    (midpoint, mid_radius),
                    (*to, *radius_to),
                ] {
                    if point_distance(point, center) + point_radius > radius + EPS {
                        return false;
                    }
                }
            }
        }
    }
    true
}

fn point_inside_capsule_with_margin(
    point: [f64; 2],
    from: [f64; 2],
    to: [f64; 2],
    radius_from: f64,
    radius_to: f64,
    margin: f64,
) -> bool {
    let (distance, t, _) = segment_projection(point, from, to);
    distance + margin <= lerp(radius_from, radius_to, t) + EPS
}

fn shape_contains_in_capsule(
    from: [f64; 2],
    to: [f64; 2],
    radius_from: f64,
    radius_to: f64,
    contained: &Shape,
) -> bool {
    if contained.vertices.iter().any(|point| {
        !point_inside_capsule_with_margin(*point, from, to, radius_from, radius_to, 0.0)
    }) {
        return false;
    }
    for primitive in &contained.primitives {
        match primitive {
            Primitive::Circle {
                center,
                radius: inner_radius,
            } => {
                if !point_inside_capsule_with_margin(
                    *center,
                    from,
                    to,
                    radius_from,
                    radius_to,
                    *inner_radius,
                ) {
                    return false;
                }
            }
            Primitive::Capsule {
                from: inner_from,
                to: inner_to,
                radius_from: inner_rf,
                radius_to: inner_rt,
                ..
            } => {
                let midpoint = [
                    (inner_from[0] + inner_to[0]) * 0.5,
                    (inner_from[1] + inner_to[1]) * 0.5,
                ];
                let mid_radius = lerp(*inner_rf, *inner_rt, 0.5);
                for (point, margin) in [
                    (*inner_from, *inner_rf),
                    (midpoint, mid_radius),
                    (*inner_to, *inner_rt),
                ] {
                    if !point_inside_capsule_with_margin(
                        point,
                        from,
                        to,
                        radius_from,
                        radius_to,
                        margin,
                    ) {
                        return false;
                    }
                }
            }
        }
    }
    true
}

fn primitive_contains_shape(container: &Primitive, contained: &Shape) -> bool {
    match container {
        Primitive::Circle { center, radius } => {
            shape_contains_in_circle(*center, *radius, contained)
        }
        Primitive::Capsule {
            from,
            to,
            radius_from,
            radius_to,
            ..
        } => shape_contains_in_capsule(*from, *to, *radius_from, *radius_to, contained),
    }
}

fn shape_contains_shape(container: &Shape, contained: &Shape) -> bool {
    if let Some(polygon) = &container.filled_polygon {
        return shape_contains_in_polygon(polygon, contained);
    }
    if container.primitives.len() == 1 {
        return primitive_contains_shape(&container.primitives[0], contained);
    }
    if container.primitives.is_empty() || contained.vertices.is_empty() {
        return false;
    }
    let vertices_inside = contained.vertices.iter().all(|point| {
        container
            .primitives
            .iter()
            .any(|primitive| match primitive {
                Primitive::Circle { center, radius } => {
                    point_distance(*point, *center) <= *radius + EPS
                }
                Primitive::Capsule {
                    from,
                    to,
                    radius_from,
                    radius_to,
                    ..
                } => point_inside_capsule_with_margin(
                    *point,
                    *from,
                    *to,
                    *radius_from,
                    *radius_to,
                    0.0,
                ),
            })
    });
    vertices_inside
        && contained.primitives.iter().all(|primitive| {
            container
                .primitives
                .iter()
                .any(|candidate| match (candidate, primitive) {
                    (
                        Primitive::Circle { center, radius },
                        Primitive::Circle {
                            center: inner_center,
                            radius: inner_radius,
                        },
                    ) => point_distance(*inner_center, *center) + *inner_radius <= *radius + EPS,
                    (
                        Primitive::Capsule {
                            from,
                            to,
                            radius_from,
                            radius_to,
                            ..
                        },
                        Primitive::Circle {
                            center: inner_center,
                            radius: inner_radius,
                        },
                    ) => point_inside_capsule_with_margin(
                        *inner_center,
                        *from,
                        *to,
                        *radius_from,
                        *radius_to,
                        *inner_radius,
                    ),
                    _ => false,
                })
        })
}

/// Closest boundary side on `shape` toward `point`.
fn side_nearest_to(shape: &Shape, point: [f64; 2]) -> Option<SideFeature> {
    let (_, _, hit, _) = shape.nearest_to_point(point);
    match shape.primitives.get(hit.primitive_index)? {
        Primitive::Circle { .. } => Some(SideFeature::Circle {
            point: hit.surface_point,
        }),
        Primitive::Capsule {
            from,
            to,
            radius_from,
            radius_to,
            start_index,
            end_index,
        } => {
            let (distance, t, projection) = segment_projection(point, *from, *to);
            let radius = lerp(*radius_from, *radius_to, t);
            Some(SideFeature::Capsule {
                from: *from,
                to: *to,
                radius,
                start_index: *start_index,
                end_index: *end_index,
                projection,
                centerline_distance: distance,
                t,
                point: hit.surface_point,
            })
        }
    }
}

fn ensure_finite(value: f64) -> Result<f64> {
    if value.is_finite() {
        Ok(value)
    } else {
        bail!("stored geometry contains a non-finite number")
    }
}

fn out_f32(value: f64) -> f32 {
    value as f32
}

fn out_point(point: [f64; 2]) -> [f32; 2] {
    [out_f32(point[0]), out_f32(point[1])]
}

fn point_distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

fn segment_projection(point: [f64; 2], from: [f64; 2], to: [f64; 2]) -> (f64, f64, [f64; 2]) {
    let dx = to[0] - from[0];
    let dy = to[1] - from[1];
    let length_squared = dx * dx + dy * dy;
    if length_squared <= 1e-18 {
        return (point_distance(point, from), 0.0, from);
    }
    let t =
        (((point[0] - from[0]) * dx + (point[1] - from[1]) * dy) / length_squared).clamp(0.0, 1.0);
    let projection = [from[0] + t * dx, from[1] + t * dy];
    (point_distance(point, projection), t, projection)
}

fn cross(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn subtract(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn orientation(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

fn segments_intersect(a1: [f64; 2], a2: [f64; 2], b1: [f64; 2], b2: [f64; 2]) -> bool {
    let d1 = orientation(a1, a2, b1);
    let d2 = orientation(a1, a2, b2);
    let d3 = orientation(b1, b2, a1);
    let d4 = orientation(b1, b2, a2);
    if ((d1 > EPS && d2 < -EPS) || (d1 < -EPS && d2 > EPS))
        && ((d3 > EPS && d4 < -EPS) || (d3 < -EPS && d4 > EPS))
    {
        return true;
    }
    let on_segment = |p: [f64; 2], q: [f64; 2], r: [f64; 2]| {
        q[0] <= p[0].max(r[0]) + EPS
            && q[0] >= p[0].min(r[0]) - EPS
            && q[1] <= p[1].max(r[1]) + EPS
            && q[1] >= p[1].min(r[1]) - EPS
    };
    (d1.abs() <= EPS && on_segment(a1, b1, a2))
        || (d2.abs() <= EPS && on_segment(a1, b2, a2))
        || (d3.abs() <= EPS && on_segment(b1, a1, b2))
        || (d4.abs() <= EPS && on_segment(b1, a2, b2))
}

fn segment_closest(
    a1: [f64; 2],
    a2: [f64; 2],
    b1: [f64; 2],
    b2: [f64; 2],
) -> (f64, f64, f64, [f64; 2], [f64; 2]) {
    if segments_intersect(a1, a2, b1, b2) {
        let r = subtract(a2, a1);
        let s = subtract(b2, b1);
        let denominator = cross(r, s);
        if denominator.abs() > EPS {
            let t = (cross(subtract(b1, a1), s) / denominator).clamp(0.0, 1.0);
            let u = (cross(subtract(b1, a1), r) / denominator).clamp(0.0, 1.0);
            let pa = [a1[0] + t * r[0], a1[1] + t * r[1]];
            let pb = [b1[0] + u * s[0], b1[1] + u * s[1]];
            return (0.0, t, u, pa, pb);
        }
    }
    let candidates = [
        {
            let (d, t, p) = segment_projection(a1, b1, b2);
            (d, 0.0, t, a1, p)
        },
        {
            let (d, t, p) = segment_projection(a2, b1, b2);
            (d, 1.0, t, a2, p)
        },
        {
            let (d, t, p) = segment_projection(b1, a1, a2);
            (d, t, 0.0, p, b1)
        },
        {
            let (d, t, p) = segment_projection(b2, a1, a2);
            (d, t, 1.0, p, b2)
        },
    ];
    let mut best = candidates[0];
    for candidate in candidates.into_iter().skip(1) {
        if candidate.0 < best.0 {
            best = candidate;
        }
    }
    best
}

fn point_in_polygon(point: [f64; 2], polygon: &[[f64; 2]]) -> bool {
    if polygon.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = polygon.len() - 1;
    for i in 0..polygon.len() {
        let (xi, yi) = (polygon[i][0], polygon[i][1]);
        let (xj, yj) = (polygon[j][0], polygon[j][1]);
        if (yi > point[1]) != (yj > point[1]) {
            let x = (xj - xi) * (point[1] - yi) / (yj - yi) + xi;
            if point[0] < x {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

fn lerp(from: f64, to: f64, t: f64) -> f64 {
    from + (to - from) * t
}

impl Primitive {
    fn point_hit(&self, point: [f64; 2], primitive_index: usize) -> PointHit {
        match self {
            Primitive::Circle { center, radius } => {
                let distance = point_distance(point, *center);
                let clearance = (distance - radius).max(0.0);
                let inside = distance < *radius - EPS;
                let surface_point = if distance > EPS {
                    let scale = radius / distance;
                    [
                        center[0] + (point[0] - center[0]) * scale,
                        center[1] + (point[1] - center[1]) * scale,
                    ]
                } else if *radius > 0.0 {
                    [center[0] + radius, center[1]]
                } else {
                    *center
                };
                PointHit {
                    clearance,
                    inside,
                    surface_point,
                    kind: "circle",
                    centerline_distance: distance,
                    primitive_index,
                }
            }
            Primitive::Capsule {
                from,
                to,
                radius_from,
                radius_to,
                ..
            } => {
                let (distance, t, projection) = segment_projection(point, *from, *to);
                let radius_at = lerp(*radius_from, *radius_to, t);
                let clearance = (distance - radius_at).max(0.0);
                let inside = distance < radius_at - EPS;
                let surface_point = if distance > EPS {
                    let scale = radius_at / distance;
                    [
                        projection[0] + (point[0] - projection[0]) * scale,
                        projection[1] + (point[1] - projection[1]) * scale,
                    ]
                } else if radius_at > 0.0 {
                    [projection[0] + radius_at, projection[1]]
                } else {
                    projection
                };
                PointHit {
                    clearance,
                    inside,
                    surface_point,
                    kind: if t <= 1e-6 || t >= 1.0 - 1e-6 {
                        "vertex"
                    } else {
                        "segment"
                    },
                    centerline_distance: distance,
                    primitive_index,
                }
            }
        }
    }

    fn segment_parts(&self) -> Option<(usize, usize, [f64; 2], [f64; 2])> {
        match self {
            Primitive::Circle { .. } => None,
            Primitive::Capsule {
                from,
                to,
                start_index,
                end_index,
                ..
            } => Some((*start_index, *end_index, *from, *to)),
        }
    }
}

impl Shape {
    fn bounds(&self) -> Option<[f64; 4]> {
        let mut bounds = [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ];
        let mut expand = |x: f64, y: f64, radius: f64| {
            bounds[0] = bounds[0].min(x - radius);
            bounds[1] = bounds[1].min(y - radius);
            bounds[2] = bounds[2].max(x + radius);
            bounds[3] = bounds[3].max(y + radius);
        };
        for primitive in &self.primitives {
            match primitive {
                Primitive::Circle { center, radius } => expand(center[0], center[1], *radius),
                Primitive::Capsule {
                    from,
                    to,
                    radius_from,
                    radius_to,
                    ..
                } => {
                    expand(from[0], from[1], *radius_from);
                    expand(to[0], to[1], *radius_to);
                }
            }
        }
        bounds[0].is_finite().then_some(bounds)
    }

    fn nearest_to_point(&self, point: [f64; 2]) -> (f64, bool, PointHit, Option<ClosestVertex>) {
        let mut best: Option<PointHit> = None;
        for (index, primitive) in self.primitives.iter().enumerate() {
            let hit = primitive.point_hit(point, index);
            let replace = match &best {
                None => true,
                Some(current) => {
                    hit.clearance < current.clearance - EPS
                        || ((hit.clearance - current.clearance).abs() <= EPS
                            && hit.centerline_distance < current.centerline_distance - EPS)
                }
            };
            if replace {
                best = Some(hit);
            }
        }
        let hit = best.unwrap_or(PointHit {
            clearance: f64::INFINITY,
            inside: false,
            surface_point: point,
            kind: "vertex",
            centerline_distance: f64::INFINITY,
            primitive_index: 0,
        });
        let inside_polygon = self
            .filled_polygon
            .as_ref()
            .is_some_and(|polygon| point_in_polygon(point, polygon));
        let inside = inside_polygon || hit.inside;
        let distance = if inside_polygon { 0.0 } else { hit.clearance };
        let vertex = self.nearest_vertex(point);
        (distance, inside, hit, vertex)
    }

    fn nearest_vertex(&self, point: [f64; 2]) -> Option<ClosestVertex> {
        let mut best: Option<(usize, f64, [f64; 2])> = None;
        for (index, vertex) in self.vertices.iter().enumerate() {
            let distance = point_distance(point, *vertex);
            let replace = match best {
                None => true,
                Some((_, current, _)) => distance < current - EPS,
            };
            if replace {
                best = Some((index, distance, *vertex));
            }
        }
        best.map(|(index, distance, vertex)| ClosestVertex {
            index,
            point: out_point(vertex),
            distance: out_f32(distance),
        })
    }

    fn closest_pair(&self, other: &Shape) -> Option<PairHit> {
        if self.primitives.is_empty() || other.primitives.is_empty() {
            return None;
        }
        let mut best: Option<PrimitivePairHit> = None;
        for (a_index, a) in self.primitives.iter().enumerate() {
            for (b_index, b) in other.primitives.iter().enumerate() {
                let hit = primitive_pair(a, a_index, b, b_index);
                let replace = match &best {
                    None => true,
                    Some(current) => {
                        hit.gap < current.gap - EPS
                            || ((hit.gap - current.gap).abs() <= EPS
                                && hit.centerline_distance < current.centerline_distance - EPS)
                    }
                };
                if replace {
                    best = Some(hit);
                }
            }
        }
        let mut best = best?;
        let a_contains_b = shape_contains_shape(self, other);
        let b_contains_a = shape_contains_shape(other, self);
        if a_contains_b || b_contains_a {
            best.gap = 0.0;
            if a_contains_b {
                let rep = shape_representative_point(other);
                if let Some(a_side) = side_nearest_to(self, rep) {
                    let a_point = a_side.point();
                    if let Some(b_side) = side_nearest_to(other, a_point) {
                        let b_point = b_side.point();
                        let final_a_side = side_nearest_to(self, b_point).unwrap_or(a_side);
                        best.a_point = final_a_side.point();
                        best.b_point = b_point;
                        best.a_side = final_a_side;
                        best.b_side = b_side;
                    } else {
                        best.a_point = a_point;
                        best.a_side = a_side;
                    }
                }
            } else {
                let rep = shape_representative_point(self);
                if let Some(b_side) = side_nearest_to(other, rep) {
                    let b_point = b_side.point();
                    if let Some(a_side) = side_nearest_to(self, b_point) {
                        let a_point = a_side.point();
                        let final_b_side = side_nearest_to(other, a_point).unwrap_or(b_side);
                        best.a_point = a_point;
                        best.b_point = final_b_side.point();
                        best.a_side = a_side;
                        best.b_side = final_b_side;
                    } else {
                        best.b_point = b_point;
                        best.b_side = b_side;
                    }
                }
            }
        }
        Some(PairHit {
            gap: best.gap,
            a_point: best.a_point,
            b_point: best.b_point,
            a_side: best.a_side,
            b_side: best.b_side,
            a_contains_b,
            b_contains_a,
        })
    }
}

fn primitive_pair(
    a: &Primitive,
    a_index: usize,
    b: &Primitive,
    b_index: usize,
) -> PrimitivePairHit {
    match (a, b) {
        (
            Primitive::Circle {
                center: ac,
                radius: ar,
            },
            Primitive::Circle {
                center: bc,
                radius: br,
            },
        ) => {
            let distance = point_distance(*ac, *bc);
            let gap = (distance - ar - br).max(0.0);
            let direction = if distance > EPS {
                [(bc[0] - ac[0]) / distance, (bc[1] - ac[1]) / distance]
            } else {
                [1.0, 0.0]
            };
            let a_point = [ac[0] + direction[0] * ar, ac[1] + direction[1] * ar];
            let b_point = [bc[0] - direction[0] * br, bc[1] - direction[1] * br];
            PrimitivePairHit {
                gap,
                a_point,
                b_point,
                a_side: SideFeature::Circle { point: a_point },
                b_side: SideFeature::Circle { point: b_point },
                centerline_distance: distance,
            }
        }
        (
            Primitive::Circle {
                center,
                radius: circle_radius,
            },
            Primitive::Capsule {
                from,
                to,
                radius_from,
                radius_to,
                start_index,
                end_index,
            },
        ) => {
            let (distance, t, projection) = segment_projection(*center, *from, *to);
            let radius_at = lerp(*radius_from, *radius_to, t);
            let clearance = (distance - radius_at).max(0.0);
            let gap = (clearance - circle_radius).max(0.0);
            let capsule_point = if distance > EPS {
                let scale = radius_at / distance;
                [
                    projection[0] + (center[0] - projection[0]) * scale,
                    projection[1] + (center[1] - projection[1]) * scale,
                ]
            } else if radius_at > 0.0 {
                [projection[0] + radius_at, projection[1]]
            } else {
                projection
            };
            let dir = if distance > EPS {
                [
                    (projection[0] - center[0]) / distance,
                    (projection[1] - center[1]) / distance,
                ]
            } else {
                [1.0, 0.0]
            };
            let circle_point = [
                center[0] + dir[0] * circle_radius,
                center[1] + dir[1] * circle_radius,
            ];
            PrimitivePairHit {
                gap,
                a_point: circle_point,
                b_point: capsule_point,
                a_side: SideFeature::Circle {
                    point: circle_point,
                },
                b_side: SideFeature::Capsule {
                    from: *from,
                    to: *to,
                    radius: radius_at,
                    start_index: *start_index,
                    end_index: *end_index,
                    projection,
                    centerline_distance: distance,
                    t,
                    point: capsule_point,
                },
                centerline_distance: distance,
            }
        }
        (
            Primitive::Capsule {
                from,
                to,
                radius_from,
                radius_to,
                start_index,
                end_index,
            },
            Primitive::Circle {
                center,
                radius: circle_radius,
            },
        ) => {
            let mut hit = primitive_pair(
                &Primitive::Circle {
                    center: *center,
                    radius: *circle_radius,
                },
                0,
                &Primitive::Capsule {
                    from: *from,
                    to: *to,
                    radius_from: *radius_from,
                    radius_to: *radius_to,
                    start_index: *start_index,
                    end_index: *end_index,
                },
                0,
            );
            std::mem::swap(&mut hit.a_point, &mut hit.b_point);
            std::mem::swap(&mut hit.a_side, &mut hit.b_side);
            hit
        }
        (
            Primitive::Capsule {
                from: af,
                to: at,
                radius_from: afr,
                radius_to: atr,
                start_index: asi,
                end_index: aei,
            },
            Primitive::Capsule {
                from: bf,
                to: bt,
                radius_from: bfr,
                radius_to: btr,
                start_index: bsi,
                end_index: bei,
            },
        ) => {
            let (distance, ta, tb, pa, pb) = segment_closest(*af, *at, *bf, *bt);
            let a_radius = lerp(*afr, *atr, ta);
            let b_radius = lerp(*bfr, *btr, tb);
            let gap = (distance - a_radius - b_radius).max(0.0);
            let a_point = if distance > EPS {
                let scale = a_radius / distance;
                [
                    pa[0] + (pb[0] - pa[0]) * scale,
                    pa[1] + (pb[1] - pa[1]) * scale,
                ]
            } else {
                pa
            };
            let b_point = if distance > EPS {
                let scale = b_radius / distance;
                [
                    pb[0] + (pa[0] - pb[0]) * scale,
                    pb[1] + (pa[1] - pb[1]) * scale,
                ]
            } else {
                pb
            };
            let _ = (a_index, b_index);
            PrimitivePairHit {
                gap,
                a_point,
                b_point,
                a_side: SideFeature::Capsule {
                    from: *af,
                    to: *at,
                    radius: a_radius,
                    start_index: *asi,
                    end_index: *aei,
                    projection: pa,
                    centerline_distance: distance,
                    t: ta,
                    point: a_point,
                },
                b_side: SideFeature::Capsule {
                    from: *bf,
                    to: *bt,
                    radius: b_radius,
                    start_index: *bsi,
                    end_index: *bei,
                    projection: pb,
                    centerline_distance: distance,
                    t: tb,
                    point: b_point,
                },
                centerline_distance: distance,
            }
        }
    }
}

fn polygon_segments(points: &[[f64; 2]], closed: bool, start_base: usize) -> Vec<Primitive> {
    if points.is_empty() {
        return Vec::new();
    }
    if points.len() == 1 {
        return vec![Primitive::Capsule {
            from: points[0],
            to: points[0],
            radius_from: 0.0,
            radius_to: 0.0,
            start_index: start_base,
            end_index: start_base,
        }];
    }
    let count = if closed && points.len() > 2 {
        points.len()
    } else {
        points.len() - 1
    };
    let mut segments = Vec::with_capacity(count);
    for index in 0..count {
        let next = (index + 1) % points.len();
        segments.push(Primitive::Capsule {
            from: points[index],
            to: points[next],
            radius_from: 0.0,
            radius_to: 0.0,
            start_index: start_base + index,
            end_index: start_base + next,
        });
    }
    segments
}

fn path_segments(points: &[[f64; 2]], radii: &[f64], start_base: usize) -> Vec<Primitive> {
    if points.is_empty() {
        return Vec::new();
    }
    if points.len() == 1 {
        let radius = radii.first().copied().unwrap_or(0.0);
        return vec![Primitive::Capsule {
            from: points[0],
            to: points[0],
            radius_from: radius,
            radius_to: radius,
            start_index: start_base,
            end_index: start_base,
        }];
    }
    let mut segments = Vec::with_capacity(points.len() - 1);
    for index in 0..points.len() - 1 {
        segments.push(Primitive::Capsule {
            from: points[index],
            to: points[index + 1],
            radius_from: radii.get(index).copied().unwrap_or(0.0),
            radius_to: radii.get(index + 1).copied().unwrap_or(0.0),
            start_index: start_base + index,
            end_index: start_base + index + 1,
        });
    }
    segments
}

fn finite_points(
    points: &[DragPoint],
    closed: bool,
    start_base: usize,
) -> Result<Option<(Vec<[f64; 2]>, Vec<Primitive>)>> {
    if points.is_empty() {
        return Ok(None);
    }
    let take = points.len().min(MAX_POINTS_PER_ITEM);
    let mut out = Vec::with_capacity(take);
    for point in &points[..take] {
        let x = ensure_finite(f64::from(point.x))?;
        let y = ensure_finite(f64::from(point.y))?;
        out.push([x, y]);
    }
    let primitives = polygon_segments(&out, closed, start_base);
    Ok(Some((out, primitives)))
}

fn nonempty_surface(surface: &str) -> Option<String> {
    (!surface.trim().is_empty()).then(|| surface.to_string())
}

fn optional_height(value: Option<f32>) -> Option<f32> {
    value.filter(|value| value.is_finite())
}

fn build_collider(index: usize, item: &GameItemEnum) -> Result<Option<Collider>> {
    let name = item.name().to_string();
    let item_type = item.type_name();
    let built = match item {
        GameItemEnum::Wall(v) => {
            let Some((points, primitives)) = finite_points(&v.drag_points, true, 0)? else {
                return Ok(None);
            };
            let closed = points.len() >= 3;
            let shape = Shape {
                primitives,
                filled_polygon: closed.then(|| points.clone()),
                vertices: points,
                geometry_kind: if closed { "polygon" } else { "polyline" },
                radius: None,
            };
            let height = HeightInfo {
                bottom: optional_height(Some(v.height_bottom)),
                top: optional_height(Some(v.height_top)),
                hit_height: None,
                surface: None,
            };
            Collider {
                index,
                item_type,
                name,
                shape,
                collidable: Some(v.is_collidable),
                collidable_source: "is_collidable",
                enabled: None,
                height,
            }
        }
        GameItemEnum::Ramp(v) => {
            let Some((points, _)) = finite_points(&v.drag_points, false, 0)? else {
                return Ok(None);
            };
            let (width_bottom, width_top) = match v.ramp_type {
                RampType::Flat | RampType::Other(_) => (
                    ensure_finite(f64::from(v.width_bottom))?.max(0.0),
                    ensure_finite(f64::from(v.width_top))?.max(0.0),
                ),
                RampType::OneWire => {
                    let width = ensure_finite(f64::from(v.wire_diameter))?.max(0.0);
                    (width, width)
                }
                RampType::FourWire
                | RampType::TwoWire
                | RampType::ThreeWireLeft
                | RampType::ThreeWireRight => {
                    let width = ensure_finite(f64::from(v.wire_distance_x))?.max(0.0);
                    (width, width)
                }
            };
            let mut cumulative = Vec::with_capacity(points.len());
            let mut total = 0.0;
            for (index, point) in points.iter().enumerate() {
                if index > 0 {
                    total += point_distance(points[index - 1], *point);
                }
                cumulative.push(total);
            }
            let total = total.max(EPS);
            let radii: Vec<f64> = cumulative
                .iter()
                .map(|distance| {
                    lerp(width_bottom, width_top, (*distance / total).clamp(0.0, 1.0)) / 2.0
                })
                .collect();
            let primitives = path_segments(&points, &radii, 0);
            let shape = Shape {
                primitives,
                filled_polygon: None,
                vertices: points,
                geometry_kind: "capped_path",
                radius: Some(out_f32(radii.iter().copied().fold(0.0_f64, f64::max))),
            };
            let height = HeightInfo {
                bottom: optional_height(Some(v.height_bottom)),
                top: optional_height(Some(v.height_top)),
                hit_height: None,
                surface: None,
            };
            Collider {
                index,
                item_type,
                name,
                shape,
                collidable: Some(v.is_collidable),
                collidable_source: "is_collidable",
                enabled: None,
                height,
            }
        }
        GameItemEnum::Rubber(v) => {
            let Some((points, _)) = finite_points(&v.drag_points, true, 0)? else {
                return Ok(None);
            };
            let thickness = f64::from(v.thickness).max(0.0);
            let radius = thickness / 2.0;
            let closed = points.len() >= 3;
            let count = if closed {
                points.len()
            } else if points.len() >= 2 {
                points.len() - 1
            } else {
                1
            };
            let mut primitives = Vec::with_capacity(count);
            if points.len() == 1 {
                primitives.push(Primitive::Capsule {
                    from: points[0],
                    to: points[0],
                    radius_from: radius,
                    radius_to: radius,
                    start_index: 0,
                    end_index: 0,
                });
            } else {
                for i in 0..count {
                    let next = (i + 1) % points.len();
                    primitives.push(Primitive::Capsule {
                        from: points[i],
                        to: points[next],
                        radius_from: radius,
                        radius_to: radius,
                        start_index: i,
                        end_index: next,
                    });
                }
            }
            let shape = Shape {
                primitives,
                filled_polygon: None,
                vertices: points,
                geometry_kind: "closed_path",
                radius: Some(out_f32(radius)),
            };
            let height = HeightInfo {
                bottom: None,
                top: optional_height(Some(v.height)),
                hit_height: optional_height(v.hit_height),
                surface: None,
            };
            Collider {
                index,
                item_type,
                name,
                shape,
                collidable: Some(v.is_collidable),
                collidable_source: "is_collidable",
                enabled: None,
                height,
            }
        }
        GameItemEnum::Flipper(v) => {
            let cx = ensure_finite(f64::from(v.center.x))?;
            let cy = ensure_finite(f64::from(v.center.y))?;
            let length = ensure_finite(f64::from(v.flipper_radius_max))?.abs();
            let angle = ensure_finite(f64::from(v.start_angle))?.to_radians();
            let base_radius = ensure_finite(f64::from(v.base_radius))?.abs();
            let end_radius = ensure_finite(f64::from(v.end_radius))?.abs();
            let pivot = [cx, cy];
            let tip = [cx - length * angle.cos(), cy - length * angle.sin()];
            let shape = Shape {
                primitives: vec![Primitive::Capsule {
                    from: pivot,
                    to: tip,
                    radius_from: base_radius,
                    radius_to: end_radius,
                    start_index: 0,
                    end_index: 1,
                }],
                filled_polygon: None,
                vertices: vec![pivot, tip],
                geometry_kind: "capsule",
                radius: Some(out_f32(base_radius.max(end_radius))),
            };
            let height = HeightInfo {
                bottom: None,
                top: optional_height(Some(v.height)),
                hit_height: None,
                surface: nonempty_surface(&v.surface),
            };
            Collider {
                index,
                item_type,
                name,
                shape,
                collidable: Some(v.is_enabled),
                collidable_source: "is_enabled",
                enabled: Some(v.is_enabled),
                height,
            }
        }
        GameItemEnum::HitTarget(v) => {
            if v.is_dropped {
                return Ok(None);
            }
            let cx = ensure_finite(f64::from(v.position.x))?;
            let cy = ensure_finite(f64::from(v.position.y))?;
            let cz = ensure_finite(f64::from(v.position.z))?;
            let width = ensure_finite(f64::from(v.size.x))?.abs();
            let depth = ensure_finite(f64::from(v.size.y))?.abs();
            let height_value = ensure_finite(f64::from(v.size.z))?;
            let rotation = ensure_finite(f64::from(v.rot_z))?.to_radians();
            let hx = width / 2.0;
            let hy = depth / 2.0;
            let (sin, cos) = rotation.sin_cos();
            let local = [(-hx, -hy), (hx, -hy), (hx, hy), (-hx, hy)];
            let corners: Vec<[f64; 2]> = local
                .iter()
                .map(|(lx, ly)| [cx + lx * cos - ly * sin, cy + lx * sin + ly * cos])
                .collect();
            let primitives = polygon_segments(&corners, true, 0);
            let shape = Shape {
                primitives,
                filled_polygon: Some(corners.clone()),
                vertices: corners,
                geometry_kind: "polygon",
                radius: None,
            };
            let height = HeightInfo {
                bottom: Some(out_f32(cz)),
                top: optional_height(Some(out_f32(cz + height_value))),
                hit_height: None,
                surface: None,
            };
            Collider {
                index,
                item_type,
                name,
                shape,
                collidable: Some(v.is_collidable),
                collidable_source: "is_collidable",
                enabled: None,
                height,
            }
        }
        GameItemEnum::Bumper(v) => {
            let cx = ensure_finite(f64::from(v.center.x))?;
            let cy = ensure_finite(f64::from(v.center.y))?;
            let radius = ensure_finite(f64::from(v.radius))?.abs();
            let height_scale = ensure_finite(f64::from(v.height_scale))?;
            let shape = Shape {
                primitives: vec![Primitive::Circle {
                    center: [cx, cy],
                    radius,
                }],
                filled_polygon: None,
                vertices: vec![[cx, cy]],
                geometry_kind: "circle",
                radius: Some(out_f32(radius)),
            };
            let height = HeightInfo {
                bottom: None,
                top: Some(out_f32(height_scale)),
                hit_height: None,
                surface: nonempty_surface(&v.surface),
            };
            let collidable = v.is_collidable.unwrap_or(true);
            Collider {
                index,
                item_type,
                name,
                shape,
                collidable: Some(collidable),
                collidable_source: if v.is_collidable.is_some() {
                    "is_collidable"
                } else {
                    "default_true"
                },
                enabled: None,
                height,
            }
        }
        GameItemEnum::Trigger(v) => {
            let cx = ensure_finite(f64::from(v.center.x))?;
            let cy = ensure_finite(f64::from(v.center.y))?;
            let radius = ensure_finite(f64::from(v.radius))?.abs();
            let hit_height = optional_height(Some(v.hit_height));
            let circle_shape = || Shape {
                primitives: vec![Primitive::Circle {
                    center: [cx, cy],
                    radius,
                }],
                filled_polygon: None,
                vertices: vec![[cx, cy]],
                geometry_kind: "circle",
                radius: Some(out_f32(radius)),
            };
            let use_circle = matches!(v.shape, TriggerShape::Star | TriggerShape::Button)
                || v.drag_points.len() < 2;
            let shape = if use_circle {
                circle_shape()
            } else {
                match finite_points(&v.drag_points, true, 0)? {
                    Some((points, primitives)) => Shape {
                        primitives,
                        filled_polygon: (points.len() >= 3).then(|| points.clone()),
                        vertices: points,
                        geometry_kind: if v.drag_points.len() >= 3 {
                            "polygon"
                        } else {
                            "polyline"
                        },
                        radius: None,
                    },
                    None => circle_shape(),
                }
            };
            let height = HeightInfo {
                bottom: None,
                top: None,
                hit_height,
                surface: nonempty_surface(&v.surface),
            };
            Collider {
                index,
                item_type,
                name,
                shape,
                collidable: Some(v.is_enabled),
                collidable_source: "is_enabled",
                enabled: Some(v.is_enabled),
                height,
            }
        }
        GameItemEnum::Kicker(v) => {
            let cx = ensure_finite(f64::from(v.center.x))?;
            let cy = ensure_finite(f64::from(v.center.y))?;
            let radius = ensure_finite(f64::from(v.radius))?.abs();
            let shape = Shape {
                primitives: vec![Primitive::Circle {
                    center: [cx, cy],
                    radius,
                }],
                filled_polygon: None,
                vertices: vec![[cx, cy]],
                geometry_kind: "circle",
                radius: Some(out_f32(radius)),
            };
            let height = HeightInfo {
                bottom: None,
                top: None,
                hit_height: optional_height(v.hit_height),
                surface: nonempty_surface(&v.surface),
            };
            Collider {
                index,
                item_type,
                name,
                shape,
                collidable: Some(v.is_enabled),
                collidable_source: "is_enabled",
                enabled: Some(v.is_enabled),
                height,
            }
        }
        GameItemEnum::Spinner(v) => {
            let cx = ensure_finite(f64::from(v.center.x))?;
            let cy = ensure_finite(f64::from(v.center.y))?;
            let rotation = ensure_finite(f64::from(v.rotation))?.to_radians();
            let length = ensure_finite(f64::from(v.length))?.abs();
            let height = ensure_finite(f64::from(v.height))?;
            let half = length / 2.0;
            let from = [cx - half * rotation.cos(), cy - half * rotation.sin()];
            let to = [cx + half * rotation.cos(), cy + half * rotation.sin()];
            let plate_radius = 4.0;
            let shape = Shape {
                primitives: vec![Primitive::Capsule {
                    from,
                    to,
                    radius_from: plate_radius,
                    radius_to: plate_radius,
                    start_index: 0,
                    end_index: 1,
                }],
                filled_polygon: None,
                vertices: vec![from, to],
                geometry_kind: "spinner_segment",
                radius: Some(out_f32(plate_radius)),
            };
            let height = HeightInfo {
                bottom: None,
                top: Some(out_f32(height)),
                hit_height: None,
                surface: nonempty_surface(&v.surface),
            };
            Collider {
                index,
                item_type,
                name,
                shape,
                collidable: Some(true),
                collidable_source: "implicit_true",
                enabled: None,
                height,
            }
        }
        _ => return Ok(None),
    };
    Ok(Some(built))
}

struct LoadedTable {
    items: Vec<GameItemEnum>,
    identity: TableIdentity,
    warnings: Vec<GamedataWarning>,
}

fn load_table(path: &Path, display_path: &str) -> Result<LoadedTable> {
    let readable = gamedata_resilience::readable_table(path).context("Cannot open VPX")?;
    let warnings = gamedata_resilience::warnings(readable.warnings().to_vec());
    let source_path = readable.path().to_path_buf();
    let mut file = vpx::open(&source_path).context("Cannot open VPX")?;
    let gamedata = file.read_gamedata().context("Cannot read GameData")?;
    let items = file.read_gameitems().context("Cannot read game items")?;
    let fingerprint = change_plan::fingerprint(path)?;
    let width = gamedata.right - gamedata.left;
    let height = gamedata.bottom - gamedata.top;
    Ok(LoadedTable {
        items,
        identity: TableIdentity {
            path: display_path.to_string(),
            sha256: fingerprint.sha256,
            width: width.is_finite().then_some(width),
            height: height.is_finite().then_some(height),
        },
        warnings,
    })
}

fn build_colliders(items: &[GameItemEnum]) -> Result<(Vec<Collider>, usize, bool)> {
    let mut colliders = Vec::new();
    let mut invalid = 0usize;
    let limit = items.len().min(MAX_OBJECTS);
    for (index, item) in items.iter().take(limit).enumerate() {
        match build_collider(index, item) {
            Ok(Some(collider)) => colliders.push(collider),
            Ok(None) => {}
            Err(_) => invalid += 1,
        }
    }
    Ok((colliders, invalid, items.len() > MAX_OBJECTS))
}

fn validate_coordinate(name: &str, value: f32) -> Result<()> {
    if !value.is_finite() {
        bail!("{name} must be a finite number");
    }
    if value.abs() > MAX_COORD {
        bail!("{name} must be within ±{MAX_COORD} table units");
    }
    Ok(())
}

fn validate_positive(name: &str, value: f32, max: f32) -> Result<()> {
    if !value.is_finite() {
        bail!("{name} must be a finite number");
    }
    if value <= 0.0 {
        bail!("{name} must be greater than 0");
    }
    if value > max {
        bail!("{name} exceeds the maximum {max}");
    }
    Ok(())
}

fn validate_limit(limit: usize) -> Result<()> {
    if limit == 0 || limit > MAX_LIMIT {
        bail!("limit must be 1–{MAX_LIMIT}");
    }
    Ok(())
}

fn normalize_types(types: &[String]) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for item_type in types {
        let trimmed = item_type.trim();
        if trimmed.is_empty() {
            bail!("types must not contain empty names");
        }
        let normalized = trimmed.to_ascii_lowercase();
        if !out.contains(&normalized) {
            out.push(normalized);
        }
    }
    Ok(out)
}

fn collider_matches_type(collider: &Collider, types: &[String]) -> bool {
    types.is_empty()
        || types
            .iter()
            .any(|wanted| wanted == &collider.item_type.to_ascii_lowercase())
}

fn collider_active_flag(collider: &Collider) -> bool {
    if let Some(collidable) = collider.collidable {
        return collidable;
    }
    collider.enabled.unwrap_or(true)
}

fn closest_segment_from_side(side: &SideFeature) -> (Option<ClosestSegment>, String, [f64; 2]) {
    match side {
        SideFeature::Circle { point, .. } => (None, "circle".to_string(), *point),
        SideFeature::Capsule {
            from,
            to,
            radius,
            start_index,
            end_index,
            projection,
            centerline_distance,
            t,
            point,
        } => (
            Some(ClosestSegment {
                start_index: *start_index,
                end_index: *end_index,
                start: out_point(*from),
                end: out_point(*to),
                projection: out_point(*projection),
                centerline_distance: out_f32(*centerline_distance),
                radius: out_f32(*radius),
            }),
            if *t <= 1e-6 || *t >= 1.0 - 1e-6 {
                "vertex".to_string()
            } else {
                "segment".to_string()
            },
            *point,
        ),
    }
}

fn nearby_object_from_point(collider: &Collider, point: [f64; 2]) -> NearbyObject {
    let (distance, inside, hit, vertex) = collider.shape.nearest_to_point(point);
    let (segment, kind, closest_point) = match collider
        .shape
        .primitives
        .get(hit.primitive_index)
        .and_then(Primitive::segment_parts)
    {
        Some((start_index, end_index, from, to)) => {
            let (_, t, projection) = segment_projection(point, from, to);
            let radius = match &collider.shape.primitives[hit.primitive_index] {
                Primitive::Capsule {
                    radius_from,
                    radius_to,
                    ..
                } => lerp(*radius_from, *radius_to, t),
                Primitive::Circle { radius, .. } => *radius,
            };
            (
                Some(ClosestSegment {
                    start_index,
                    end_index,
                    start: out_point(from),
                    end: out_point(to),
                    projection: out_point(projection),
                    centerline_distance: out_f32(hit.centerline_distance),
                    radius: out_f32(radius),
                }),
                if hit.kind == "circle" {
                    "circle".to_string()
                } else if t <= 1e-6 || t >= 1.0 - 1e-6 {
                    "vertex".to_string()
                } else {
                    "segment".to_string()
                },
                hit.surface_point,
            )
        }
        None => (None, hit.kind.to_string(), hit.surface_point),
    };
    NearbyObject {
        index: collider.index,
        item_type: collider.item_type.clone(),
        name: collider.name.clone(),
        distance: out_f32(distance),
        inside,
        closest_kind: kind,
        closest_point: out_point(closest_point),
        closest_segment: segment,
        closest_vertex: vertex,
        collidable: collider.collidable,
        collidable_source: collider.collidable_source.to_string(),
        enabled: collider.enabled,
        height: collider.height.clone(),
        geometry_kind: collider.shape.geometry_kind.to_string(),
        radius: collider.shape.radius,
        vertex_count: collider.shape.vertices.len(),
    }
}

fn nearby_object_from_pair(
    collider: &Collider,
    side: &SideFeature,
    other_point: [f64; 2],
    gap: f64,
    inside: bool,
) -> NearbyObject {
    let (segment, kind, point) = closest_segment_from_side(side);
    let vertex = collider.shape.nearest_vertex(other_point);
    NearbyObject {
        index: collider.index,
        item_type: collider.item_type.clone(),
        name: collider.name.clone(),
        distance: out_f32(gap),
        inside,
        closest_kind: kind,
        closest_point: out_point(point),
        closest_segment: segment,
        closest_vertex: vertex,
        collidable: collider.collidable,
        collidable_source: collider.collidable_source.to_string(),
        enabled: collider.enabled,
        height: collider.height.clone(),
        geometry_kind: collider.shape.geometry_kind.to_string(),
        radius: collider.shape.radius,
        vertex_count: collider.shape.vertices.len(),
    }
}

/// Validates a nearby query before table access.
pub fn validate_nearby_query(query: &NearbyQuery) -> Result<()> {
    validate_coordinate("x", query.x)?;
    validate_coordinate("y", query.y)?;
    validate_positive("radius", query.radius, MAX_RADIUS)?;
    validate_limit(query.limit)?;
    normalize_types(&query.types)?;
    Ok(())
}

/// Validates a collision report query before table access.
pub fn validate_collision_query(query: &CollisionQuery) -> Result<()> {
    validate_positive("ball_size", query.ball_size, MAX_BALL_SIZE)?;
    validate_limit(query.limit)?;
    normalize_types(&query.types)?;
    Ok(())
}

/// Bounded coordinate-distance query over stored static collider geometry.
pub fn query_nearby(path: &Path, display_path: &str, query: &NearbyQuery) -> Result<NearbyReport> {
    validate_nearby_query(query)?;
    validate_limit(query.limit)?;
    let types = normalize_types(&query.types)?;
    let loaded = load_table(path, display_path)?;
    let (colliders, skipped_invalid, items_truncated) = build_colliders(&loaded.items)?;
    let supported_items = colliders.len();
    let point = [f64::from(query.x), f64::from(query.y)];
    let radius = f64::from(query.radius);
    let mut matches: Vec<NearbyObject> = Vec::new();
    for collider in &colliders {
        if !collider_matches_type(collider, &types) {
            continue;
        }
        if query.collidable_only && !collider_active_flag(collider) {
            continue;
        }
        let object = nearby_object_from_point(collider, point);
        if f64::from(object.distance) <= radius + EPS {
            matches.push(object);
        }
    }
    matches.sort_by(|a, b| {
        a.distance
            .total_cmp(&b.distance)
            .then_with(|| a.index.cmp(&b.index))
    });
    let matched_items = matches.len();
    let truncated = matched_items > query.limit;
    matches.truncate(query.limit);
    let returned_items = matches.len();
    Ok(NearbyReport {
        schema_version: SCHEMA_VERSION,
        table: loaded.identity,
        query: NearbyQueryEcho {
            x: query.x,
            y: query.y,
            radius: query.radius,
            types,
            collidable_only: query.collidable_only,
            limit: query.limit,
        },
        counts: NearbyCounts {
            total_items: loaded.items.len(),
            supported_items,
            skipped_invalid_geometry: skipped_invalid,
            matched_items,
            returned_items,
            truncated,
            items_truncated,
        },
        objects: matches,
        warnings: loaded.warnings,
        runtime_tested: false,
        note: "Static 2D stored geometry query only; distances are in VP units and do not simulate Visual Pinball physics, ball radius, or elevation blocking.".to_string(),
    })
}

fn bbox_distance(a: [f64; 4], b: [f64; 4]) -> f64 {
    let dx = if a[2] < b[0] {
        b[0] - a[2]
    } else if b[2] < a[0] {
        a[0] - b[2]
    } else {
        0.0
    };
    let dy = if a[3] < b[1] {
        b[1] - a[3]
    } else if b[3] < a[1] {
        a[1] - b[3]
    } else {
        0.0
    };
    (dx * dx + dy * dy).sqrt()
}

/// Bounded static collider-clearance report for a ball diameter.
pub fn report_collisions(
    path: &Path,
    display_path: &str,
    query: &CollisionQuery,
) -> Result<CollisionReport> {
    validate_collision_query(query)?;
    validate_limit(query.limit)?;
    let types = normalize_types(&query.types)?;
    let loaded = load_table(path, display_path)?;
    let (colliders, skipped_invalid, items_truncated) = build_colliders(&loaded.items)?;
    let supported_items = colliders.len();
    let mut candidates: Vec<&Collider> = colliders
        .iter()
        .filter(|collider| collider_matches_type(collider, &types))
        .filter(|collider| !query.collidable_only || collider_active_flag(collider))
        .collect();
    let objects_truncated = candidates.len() > MAX_COLLIDER_OBJECTS;
    candidates.truncate(MAX_COLLIDER_OBJECTS);
    let bounds: Vec<Option<[f64; 4]>> = candidates
        .iter()
        .map(|collider| collider.shape.bounds())
        .collect();
    let ball_size = f64::from(query.ball_size);
    let mut pairs_checked = 0usize;
    let mut matched_pairs = 0usize;
    let mut best: BTreeMap<(u64, usize, usize), CollisionFinding> = BTreeMap::new();
    for i in 0..candidates.len() {
        let Some(bounds_a) = bounds[i] else { continue };
        for j in (i + 1)..candidates.len() {
            let Some(bounds_b) = bounds[j] else { continue };
            if bbox_distance(bounds_a, bounds_b) >= ball_size {
                continue;
            }
            pairs_checked += 1;
            let a = candidates[i];
            let b = candidates[j];
            let Some(hit) = a.shape.closest_pair(&b.shape) else {
                continue;
            };
            if hit.gap >= ball_size {
                continue;
            }
            matched_pairs += 1;
            let key = (hit.gap.to_bits(), a.index, b.index);
            if best.len() >= query.limit
                && best.keys().next_back().is_some_and(|worst| *worst <= key)
            {
                continue;
            }
            let gap = out_f32(hit.gap);
            let finding = CollisionFinding {
                code: if hit.gap <= EPS {
                    "overlap".to_string()
                } else {
                    "narrow_gap".to_string()
                },
                gap,
                ball_size: query.ball_size,
                both_collidable: collider_active_flag(a) && collider_active_flag(b),
                a: nearby_object_from_pair(a, &hit.a_side, hit.b_point, hit.gap, hit.a_contains_b),
                b: nearby_object_from_pair(b, &hit.b_side, hit.a_point, hit.gap, hit.b_contains_a),
            };
            best.insert(key, finding);
            while best.len() > query.limit {
                best.pop_last();
            }
        }
    }
    let collisions: Vec<CollisionFinding> = best.into_values().collect();
    let returned_pairs = collisions.len();
    Ok(CollisionReport {
        schema_version: SCHEMA_VERSION,
        table: loaded.identity,
        query: CollisionQueryEcho {
            ball_size: query.ball_size,
            ball_radius: out_f32(ball_size / 2.0),
            types,
            collidable_only: query.collidable_only,
            limit: query.limit,
        },
        counts: CollisionCounts {
            total_items: loaded.items.len(),
            supported_items,
            skipped_invalid_geometry: skipped_invalid,
            objects_considered: candidates.len(),
            pairs_checked,
            matched_pairs,
            returned_pairs,
            truncated: matched_pairs > returned_pairs,
            objects_truncated,
            items_truncated,
        },
        collisions,
        warnings: loaded.warnings,
        runtime_tested: false,
        note: "Static 2D collider clearance report: pairs with surface gap below ball_size, sorted by gap. Stored heights and flags are reported but elevation blocking and runtime physics are not simulated.".to_string(),
    })
}

fn expand_args(args: Vec<OsString>) -> Result<Vec<String>> {
    let mut expanded = Vec::new();
    for arg in args {
        let text = arg
            .into_string()
            .map_err(|_| anyhow::anyhow!("arguments must be Unicode"))?;
        if let Some((key, value)) = text.split_once('=')
            && key.starts_with("--")
        {
            expanded.push(key.to_string());
            expanded.push(value.to_string());
        } else {
            expanded.push(text);
        }
    }
    Ok(expanded)
}

struct QueryCli {
    table: PathBuf,
    query: NearbyQuery,
    out: Option<PathBuf>,
}

fn parse_query_cli(args: Vec<OsString>) -> Result<QueryCli> {
    let mut iter = expand_args(args)?.into_iter();
    let mut positional = Vec::<String>::new();
    let mut x = None;
    let mut y = None;
    let mut radius = None;
    let mut types = Vec::new();
    let mut collidable_only = false;
    let mut limit = DEFAULT_LIMIT;
    let mut out = None;
    while let Some(text) = iter.next() {
        let mut next = |name: &str| -> Result<String> {
            iter.next()
                .ok_or_else(|| anyhow::anyhow!("{name} requires a value"))
        };
        match text.as_str() {
            "--x" => x = Some(next("--x")?.parse::<f32>()?),
            "--y" => y = Some(next("--y")?.parse::<f32>()?),
            "--radius" => radius = Some(next("--radius")?.parse::<f32>()?),
            "--types" => {
                types = next("--types")?
                    .split(',')
                    .map(|name| name.trim().to_string())
                    .filter(|name| !name.is_empty())
                    .collect();
            }
            "--collidable-only" | "--collidable_only" => collidable_only = true,
            "--limit" => limit = next("--limit")?.parse()?,
            "--out" => {
                if out.replace(PathBuf::from(next("--out")?)).is_some() {
                    anyhow::bail!("--out may be supplied once");
                }
            }
            other if other.starts_with("--") => anyhow::bail!("unknown option {other}"),
            other => positional.push(other.to_string()),
        }
    }
    let table = positional
        .first()
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("a table path is required"))?;
    let mut rest = positional.into_iter().skip(1);
    if x.is_none() {
        x = rest.next().map(|value| value.parse::<f32>()).transpose()?;
    }
    if y.is_none() {
        y = rest.next().map(|value| value.parse::<f32>()).transpose()?;
    }
    if radius.is_none() {
        radius = rest.next().map(|value| value.parse::<f32>()).transpose()?;
    }
    if rest.next().is_some() {
        anyhow::bail!("unexpected extra positional argument");
    }
    let query = NearbyQuery {
        x: x.ok_or_else(|| anyhow::anyhow!("--x or a positional x is required"))?,
        y: y.ok_or_else(|| anyhow::anyhow!("--y or a positional y is required"))?,
        radius: radius
            .ok_or_else(|| anyhow::anyhow!("--radius or a positional radius is required"))?,
        types,
        collidable_only,
        limit,
    };
    Ok(QueryCli {
        table: PathBuf::from(table),
        query,
        out,
    })
}

struct CollisionCli {
    table: PathBuf,
    query: CollisionQuery,
    out: Option<PathBuf>,
}

fn parse_collision_cli(args: Vec<OsString>) -> Result<CollisionCli> {
    let mut iter = expand_args(args)?.into_iter();
    let mut positional = Vec::<String>::new();
    let mut ball_size = None;
    let mut types = Vec::new();
    let mut collidable_only = false;
    let mut limit = DEFAULT_LIMIT;
    let mut out = None;
    while let Some(text) = iter.next() {
        let mut next = |name: &str| -> Result<String> {
            iter.next()
                .ok_or_else(|| anyhow::anyhow!("{name} requires a value"))
        };
        match text.as_str() {
            "--ball-size" | "--ball_size" => ball_size = Some(next("--ball-size")?.parse::<f32>()?),
            "--types" => {
                types = next("--types")?
                    .split(',')
                    .map(|name| name.trim().to_string())
                    .filter(|name| !name.is_empty())
                    .collect();
            }
            "--collidable-only" | "--collidable_only" => collidable_only = true,
            "--limit" => limit = next("--limit")?.parse()?,
            "--out" => {
                if out.replace(PathBuf::from(next("--out")?)).is_some() {
                    anyhow::bail!("--out may be supplied once");
                }
            }
            other if other.starts_with("--") => anyhow::bail!("unknown option {other}"),
            other => positional.push(other.to_string()),
        }
    }
    let table = positional
        .first()
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("a table path is required"))?;
    let mut rest = positional.into_iter().skip(1);
    if ball_size.is_none() {
        ball_size = rest.next().map(|value| value.parse::<f32>()).transpose()?;
    }
    if rest.next().is_some() {
        anyhow::bail!("unexpected extra positional argument");
    }
    let query = CollisionQuery {
        ball_size: ball_size.unwrap_or(DEFAULT_BALL_SIZE),
        types,
        collidable_only,
        limit,
    };
    Ok(CollisionCli {
        table: PathBuf::from(table),
        query,
        out,
    })
}

fn write_output(
    text: &str,
    out: Option<&Path>,
    output_prefix: &str,
) -> std::result::Result<(), String> {
    if let Some(path) = out {
        if path.exists() {
            return Err(format!("{} already exists", path.display()));
        }
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|error| {
                format!(
                    "cannot create fresh JSON output {}: {error}",
                    path.display()
                )
            })?;
        use std::io::Write;
        file.write_all(text.as_bytes())
            .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
    } else {
        print!("{text}");
    }
    let _ = output_prefix;
    Ok(())
}

/// Entry point for `--query-nearby-objects <table.vpx> --x <f32> --y <f32>
/// --radius <f32> [--types a,b] [--collidable-only] [--limit N] [--out <fresh.json>]`.
pub fn cli_query(args: Vec<OsString>) -> u8 {
    let options = match parse_query_cli(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_SPATIAL_QUERY_INVALID_INPUT: {error}");
            return 2;
        }
    };
    if let Err(error) = validate_nearby_query(&options.query) {
        eprintln!("VPX_SPATIAL_QUERY_INVALID_INPUT: {error:#}");
        return 2;
    }
    let table = match crate::cli_path::resolve_table_file(&options.table) {
        Ok(table) => table,
        Err(error) => {
            eprintln!("VPX_SPATIAL_QUERY_INVALID_INPUT: {error:#}");
            return 2;
        }
    };
    let display_path = options.table.to_string_lossy().into_owned();
    let report = match query_nearby(&table, &display_path, &options.query) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("VPX_SPATIAL_QUERY_EXECUTION_ERROR: {error:#}");
            return 4;
        }
    };
    let mut text = match serde_json::to_string_pretty(&report) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("VPX_SPATIAL_QUERY_OUTPUT_ERROR: {error}");
            return 4;
        }
    };
    text.push('\n');
    if let Err(error) = write_output(
        &text,
        options.out.as_deref(),
        "VPX_SPATIAL_QUERY_OUTPUT_ERROR",
    ) {
        eprintln!("VPX_SPATIAL_QUERY_OUTPUT_ERROR: {error}");
        return 4;
    }
    0
}

/// Entry point for `--report-collisions <table.vpx> [--ball-size <f32>]
/// [--types a,b] [--collidable-only] [--limit N] [--out <fresh.json>]`.
pub fn cli_collisions(args: Vec<OsString>) -> u8 {
    let options = match parse_collision_cli(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_COLLISION_REPORT_INVALID_INPUT: {error}");
            return 2;
        }
    };
    if let Err(error) = validate_collision_query(&options.query) {
        eprintln!("VPX_COLLISION_REPORT_INVALID_INPUT: {error:#}");
        return 2;
    }
    let table = match crate::cli_path::resolve_table_file(&options.table) {
        Ok(table) => table,
        Err(error) => {
            eprintln!("VPX_COLLISION_REPORT_INVALID_INPUT: {error:#}");
            return 2;
        }
    };
    let display_path = options.table.to_string_lossy().into_owned();
    let report = match report_collisions(&table, &display_path, &options.query) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("VPX_COLLISION_REPORT_EXECUTION_ERROR: {error:#}");
            return 4;
        }
    };
    let mut text = match serde_json::to_string_pretty(&report) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("VPX_COLLISION_REPORT_OUTPUT_ERROR: {error}");
            return 4;
        }
    };
    text.push('\n');
    if let Err(error) = write_output(
        &text,
        options.out.as_deref(),
        "VPX_COLLISION_REPORT_OUTPUT_ERROR",
    ) {
        eprintln!("VPX_COLLISION_REPORT_OUTPUT_ERROR: {error}");
        return 4;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coordinate_and_radius_validation_rejects_nonfinite_and_extreme_values() {
        for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, MAX_COORD + 1.0] {
            assert!(validate_coordinate("x", value).is_err(), "{value}");
        }
        for value in [0.0, -1.0, f32::NAN, f32::INFINITY, MAX_RADIUS + 1.0] {
            assert!(
                validate_positive("radius", value, MAX_RADIUS).is_err(),
                "{value}"
            );
        }
        assert!(validate_limit(0).is_err());
        assert!(validate_limit(MAX_LIMIT + 1).is_err());
        assert!(validate_positive("ball_size", 0.0, MAX_BALL_SIZE).is_err());
    }
}
