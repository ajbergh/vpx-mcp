//! Phase 07: layout clearance, elevation awareness, shot graph and SVG overlay.
//!
//! One design is analysed without compiling a table: walls, rubbers, posts,
//! targets, flippers, the plunger and the gates become collision shapes with
//! their elevation range. Every pair is measured surface to surface; a gap
//! smaller than the ball diameter is a narrow lane, a penetration is an
//! overlapping collider, and a crossing at separate elevations is reported
//! separately instead of being counted as a collision. The same shapes are
//! written to an SVG overlay for review.
use crate::{
    design::{Machine, parse},
    strip::{Device, Direction},
};
use anyhow::{Context, Result, bail};
use serde::Serialize;
use std::{fs, path::Path};

/// A ball is 1-1/16 inch: 50 VPU across, 25 VPU in radius.
pub const BALL_DIAMETER_VPU: f64 = 50.0;
pub const BALL_RADIUS_VPU: f64 = 25.0;
const FLIPPER_BASE_RADIUS: f64 = 21.5;
const PLUNGER_RADIUS: f64 = 12.5;
const TOUCH_EPSILON: f64 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ShapeKind {
    Polygon,
    Circle,
    Capsule,
    Segment,
}

#[derive(Debug, Clone, Copy)]
struct Segment {
    from: [f64; 2],
    to: [f64; 2],
    radius: f64,
}

#[derive(Debug, Clone)]
struct Obstacle {
    id: String,
    kind: &'static str,
    shape: ShapeKind,
    outline: Vec<[f64; 2]>,
    radius: f64,
    segments: Vec<Segment>,
    z_bottom: f64,
    z_top: f64,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub schema_version: u32,
    /// `pass` when no issue was found, otherwise `needs_evidence`.
    pub status: &'static str,
    pub ball_diameter_vpu: f64,
    pub min_gap_vpu: Option<f64>,
    pub min_gap_pair: Option<[String; 2]>,
    pub issues: Vec<Issue>,
    pub clearances: Vec<Clearance>,
    pub flipper_sweeps: Vec<Sweep>,
    pub shot_graph: ShotGraph,
    pub svg_bytes: usize,
    pub note: &'static str,
}

#[derive(Debug, Serialize)]
pub struct Issue {
    pub code: &'static str,
    pub message: String,
    pub ids: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct Clearance {
    pub a: String,
    pub b: String,
    pub gap_vpu: f64,
    /// `same_plane`, `separate_elevations` or `overlapping`.
    pub relation: &'static str,
}

#[derive(Debug, Serialize)]
pub struct Sweep {
    pub id: String,
    pub rest_tip: [f64; 2],
    pub end_tip: [f64; 2],
    pub envelope: [f64; 4],
}

#[derive(Debug, Serialize)]
pub struct ShotGraph {
    pub steps: Vec<String>,
    pub cycle: bool,
    pub complete: bool,
}

fn point_distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// Shortest distance from a point to a closed segment.
fn point_segment_distance(point: [f64; 2], from: [f64; 2], to: [f64; 2]) -> f64 {
    let direction = subtract(to, from);
    let length_squared = direction[0] * direction[0] + direction[1] * direction[1];
    if length_squared < 1e-18 {
        return point_distance(point, from);
    }
    let offset = subtract(point, from);
    let t =
        ((offset[0] * direction[0] + offset[1] * direction[1]) / length_squared).clamp(0.0, 1.0);
    let projection = [from[0] + t * direction[0], from[1] + t * direction[1]];
    point_distance(point, projection)
}

fn orientation(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

/// True when two segments share at least one point, including touching ends.
fn segments_intersect(a1: [f64; 2], a2: [f64; 2], b1: [f64; 2], b2: [f64; 2]) -> bool {
    let d1 = orientation(a1, a2, b1);
    let d2 = orientation(a1, a2, b2);
    let d3 = orientation(b1, b2, a1);
    let d4 = orientation(b1, b2, a2);
    if ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0))
        && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0))
    {
        return true;
    }
    let on_segment = |p: [f64; 2], q: [f64; 2], r: [f64; 2]| {
        q[0] <= p[0].max(r[0])
            && q[0] >= p[0].min(r[0])
            && q[1] <= p[1].max(r[1])
            && q[1] >= p[1].min(r[1])
    };
    (d1.abs() < 1e-9 && on_segment(a1, b1, a2))
        || (d2.abs() < 1e-9 && on_segment(a1, b2, a2))
        || (d3.abs() < 1e-9 && on_segment(b1, a1, b2))
        || (d4.abs() < 1e-9 && on_segment(b1, a2, b2))
}

/// Shortest distance between two segments: zero when they intersect or touch,
/// otherwise the closest endpoint-to-segment distance.
fn segment_distance(a: Segment, b: Segment) -> f64 {
    let (p1, q1, p2, q2) = (a.from, a.to, b.from, b.to);
    if segments_intersect(p1, q1, p2, q2) {
        return 0.0;
    }
    point_segment_distance(p1, p2, q2)
        .min(point_segment_distance(q1, p2, q2))
        .min(point_segment_distance(p2, p1, q1))
        .min(point_segment_distance(q2, p1, q1))
}

fn cross(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn subtract(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

/// True when two segments cross strictly, ignoring shared endpoints.
fn segments_cross(a1: [f64; 2], a2: [f64; 2], b1: [f64; 2], b2: [f64; 2]) -> bool {
    let ab = subtract(a2, a1);
    let cd = subtract(b2, b1);
    let d1 = cross(ab, subtract(b1, a1));
    let d2 = cross(ab, subtract(b2, a1));
    let d3 = cross(cd, subtract(a1, b1));
    let d4 = cross(cd, subtract(a2, b1));
    d1 * d2 < 0.0 && d3 * d4 < 0.0
}

fn point_in_polygon(point: [f64; 2], polygon: &[[f64; 2]]) -> bool {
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

/// True when two closed polygons intersect or one contains any vertex of the other.
fn polygons_overlap(first: &[[f64; 2]], second: &[[f64; 2]]) -> bool {
    for i in 0..first.len() {
        let a1 = first[i];
        let a2 = first[(i + 1) % first.len()];
        for j in 0..second.len() {
            let b1 = second[j];
            let b2 = second[(j + 1) % second.len()];
            if segments_cross(a1, a2, b1, b2) {
                return true;
            }
        }
    }
    first.iter().any(|p| point_in_polygon(*p, second))
        || second.iter().any(|p| point_in_polygon(*p, first))
}

fn gap(a: &Obstacle, b: &Obstacle) -> f64 {
    if a.shape == ShapeKind::Polygon
        && b.shape == ShapeKind::Polygon
        && polygons_overlap(&a.outline, &b.outline)
    {
        return -1.0;
    }
    let mut best = f64::INFINITY;
    for first in &a.segments {
        for second in &b.segments {
            let distance = segment_distance(*first, *second) - first.radius - second.radius;
            if distance < best {
                best = distance;
            }
        }
    }
    best
}

fn polygon_segments(points: &[[f64; 2]]) -> Vec<Segment> {
    let mut segments = Vec::with_capacity(points.len());
    for index in 0..points.len() {
        let from = points[index];
        let to = points[(index + 1) % points.len()];
        segments.push(Segment {
            from,
            to,
            radius: 0.0,
        });
    }
    segments
}

fn flipper_tip(pivot: [f64; 2], length: f64, angle_degrees: f64) -> [f64; 2] {
    let radians = angle_degrees.to_radians();
    // vpin builds the flipper mesh along +X, rotates it by 180 degrees and
    // then applies the start angle, so the tip runs opposite to (cos, sin).
    [
        pivot[0] - length * radians.cos(),
        pivot[1] - length * radians.sin(),
    ]
}

fn flipper_angles(side: crate::strip::Side) -> (f64, f64) {
    match side {
        crate::strip::Side::Left => (121.0, 70.0),
        crate::strip::Side::Right => (59.0, 110.0),
    }
}

fn obstacle(device: &Device) -> Option<Obstacle> {
    let id = device.id().to_owned();
    let simple = |kind, shape, outline: Vec<[f64; 2]>, radius: f64, z_top| {
        let segments = if shape == ShapeKind::Polygon {
            polygon_segments(&outline)
        } else {
            vec![Segment {
                from: outline[0],
                to: outline[outline.len() - 1],
                radius,
            }]
        };
        Obstacle {
            id: id.clone(),
            kind,
            shape,
            outline,
            radius,
            segments,
            z_bottom: 0.0,
            z_top,
        }
    };
    Some(match device {
        Device::Wall {
            points,
            height,
            bottom,
            ..
        } => {
            let mut wall = simple(
                "wall",
                ShapeKind::Polygon,
                points.iter().map(|[x, y]| [*x as f64, *y as f64]).collect(),
                0.0,
                f64::from(*height),
            );
            wall.z_bottom = f64::from(bottom.unwrap_or(0.0));
            wall
        }
        Device::Slingshot {
            points,
            height,
            bottom,
            ..
        } => {
            let mut wall = simple(
                "slingshot",
                ShapeKind::Polygon,
                points.iter().map(|[x, y]| [*x as f64, *y as f64]).collect(),
                0.0,
                f64::from(*height),
            );
            wall.z_bottom = f64::from(bottom.unwrap_or(0.0));
            wall
        }
        Device::DropTarget {
            x,
            y,
            width,
            height,
            ..
        } => {
            let (x, y) = (f64::from(*x), f64::from(*y));
            let (width, height) = (f64::from(*width), f64::from(*height));
            simple(
                "drop_target",
                ShapeKind::Polygon,
                vec![
                    [x, y],
                    [x + width, y],
                    [x + width, y + height],
                    [x, y + height],
                ],
                0.0,
                BALL_DIAMETER_VPU,
            )
        }
        Device::Rollover { x, y, radius, .. } => simple(
            "rollover",
            ShapeKind::Circle,
            vec![[f64::from(*x), f64::from(*y)]],
            f64::from(*radius),
            BALL_DIAMETER_VPU,
        ),
        Device::TargetBank {
            x,
            y,
            width,
            height,
            count,
            spacing,
            ..
        } => {
            let (x, y) = (f64::from(*x), f64::from(*y));
            let width = f64::from(*width);
            let height = f64::from(*height);
            let total_width = width + (f64::from(*count) - 1.0).max(0.0) * f64::from(*spacing);
            simple(
                "target_bank",
                ShapeKind::Polygon,
                vec![
                    [x, y],
                    [x + total_width, y],
                    [x + total_width, y + height],
                    [x, y + height],
                ],
                0.0,
                BALL_DIAMETER_VPU,
            )
        }
        Device::Light { .. }
        | Device::LaneInsert { .. }
        | Device::Flasher { .. }
        | Device::GiGroup { .. } => return None,
        Device::Trough { x, y, radius, .. } => simple(
            "trough",
            ShapeKind::Circle,
            vec![[f64::from(*x), f64::from(*y)]],
            f64::from(*radius),
            BALL_DIAMETER_VPU,
        ),
        Device::Rubber {
            points,
            height,
            bottom,
            slingshot,
            ..
        } => {
            let mut rubber = simple(
                if *slingshot { "slingshot" } else { "rubber" },
                ShapeKind::Polygon,
                points.iter().map(|[x, y]| [*x as f64, *y as f64]).collect(),
                0.0,
                f64::from(*height),
            );
            rubber.z_bottom = f64::from(bottom.unwrap_or(0.0));
            rubber
        }
        Device::Kicker { x, y, radius, .. } => simple(
            "kicker",
            ShapeKind::Circle,
            vec![[f64::from(*x), f64::from(*y)]],
            f64::from(*radius),
            BALL_DIAMETER_VPU,
        ),
        Device::Trigger { x, y, radius, .. } => simple(
            "trigger",
            ShapeKind::Circle,
            vec![[f64::from(*x), f64::from(*y)]],
            f64::from(*radius),
            BALL_DIAMETER_VPU,
        ),
        Device::Flipper {
            side, x, y, length, ..
        } => {
            let pivot = [f64::from(*x), f64::from(*y)];
            let (start, _) = flipper_angles(*side);
            let tip = flipper_tip(pivot, f64::from(*length), start);
            Obstacle {
                id: id.clone(),
                kind: "flipper",
                shape: ShapeKind::Capsule,
                outline: vec![pivot, tip],
                radius: FLIPPER_BASE_RADIUS,
                segments: vec![Segment {
                    from: pivot,
                    to: tip,
                    radius: FLIPPER_BASE_RADIUS,
                }],
                z_bottom: 0.0,
                z_top: BALL_DIAMETER_VPU,
            }
        }
        Device::Plunger { x, y, stroke, .. } => {
            let from = [f64::from(*x), f64::from(*y)];
            let to = [from[0], from[1] + f64::from(*stroke)];
            Obstacle {
                id: id.clone(),
                kind: "plunger",
                shape: ShapeKind::Capsule,
                outline: vec![from, to],
                radius: PLUNGER_RADIUS,
                segments: vec![Segment {
                    from,
                    to,
                    radius: PLUNGER_RADIUS,
                }],
                z_bottom: 0.0,
                z_top: BALL_DIAMETER_VPU,
            }
        }
        Device::Target {
            x,
            y,
            width,
            height,
            ..
        } => {
            let (x, y) = (f64::from(*x), f64::from(*y));
            let (width, height) = (f64::from(*width), f64::from(*height));
            simple(
                "target",
                ShapeKind::Polygon,
                vec![
                    [x, y],
                    [x + width, y],
                    [x + width, y + height],
                    [x, y + height],
                ],
                0.0,
                BALL_DIAMETER_VPU,
            )
        }
        Device::Bumper { x, y, radius, .. } => simple(
            "bumper",
            ShapeKind::Circle,
            vec![[f64::from(*x), f64::from(*y)]],
            f64::from(*radius),
            90.0,
        ),
        Device::Spinner {
            x,
            y,
            length,
            height,
            rotation,
            ..
        } => {
            let centre = [f64::from(*x), f64::from(*y)];
            let radians = f64::from(*rotation).to_radians();
            // The spinner plate is symmetric about its center.
            let half = f64::from(*length) / 2.0;
            let from = [
                centre[0] - half * radians.cos(),
                centre[1] - half * radians.sin(),
            ];
            let to = [
                centre[0] + half * radians.cos(),
                centre[1] + half * radians.sin(),
            ];
            // vpin's spinner mesh vertical half-extent is about 0.28125 * length.
            let half_z = f64::from(*length) * 0.28125;
            Obstacle {
                id: id.clone(),
                kind: "spinner",
                shape: ShapeKind::Capsule,
                outline: vec![from, to],
                radius: 4.0,
                segments: vec![Segment {
                    from,
                    to,
                    radius: 4.0,
                }],
                z_bottom: f64::from(*height) - half_z,
                z_top: f64::from(*height) + half_z,
            }
        }
        Device::Ramp {
            points,
            width,
            height_bottom,
            height_top,
            wire,
            ..
        } => {
            // A 4-wire ramp gets fixed 62 VPU collision walls in vpin; a flat
            // ramp uses the generated 30 VPU side walls.
            let wall = if *wire { 62.0 } else { 30.0 };
            path_obstacle(
                id.clone(),
                "ramp",
                points,
                f64::from(*width) / 2.0,
                f64::from(*height_bottom),
                f64::from(*height_top) + wall,
            )
        }
        Device::Subway {
            points,
            width,
            height,
            ..
        } => {
            let mut obstacle = path_obstacle(
                id.clone(),
                "subway",
                points,
                f64::from(*width) / 2.0,
                0.0,
                f64::from(*height) + 30.0,
            );
            if let Some(exit) = obstacle.outline.last().copied() {
                obstacle.segments.push(Segment {
                    from: exit,
                    to: exit,
                    radius: 18.0,
                });
            }
            obstacle
        }
        Device::Gate {
            x,
            y,
            length,
            height,
            rotation,
            ..
        } => {
            let centre = [f64::from(*x), f64::from(*y)];
            let radians = f64::from(*rotation).to_radians();
            let tip = [
                centre[0] + f64::from(*length) * radians.cos(),
                centre[1] + f64::from(*length) * radians.sin(),
            ];
            simple(
                "gate",
                ShapeKind::Segment,
                vec![centre, tip],
                0.0,
                f64::from(*height),
            )
        }
    })
}

/// Open centerline collider for ramps and subways: capsule segments along the
/// path inflated by the lane half-width.
fn path_obstacle(
    id: String,
    kind: &'static str,
    points: &[[f32; 2]],
    radius: f64,
    z_bottom: f64,
    z_top: f64,
) -> Obstacle {
    let outline: Vec<[f64; 2]> = points
        .iter()
        .map(|[x, y]| [f64::from(*x), f64::from(*y)])
        .collect();
    let mut segments = Vec::with_capacity(outline.len().saturating_sub(1));
    for pair in outline.windows(2) {
        segments.push(Segment {
            from: pair[0],
            to: pair[1],
            radius,
        });
    }
    if outline.len() == 1 {
        segments.push(Segment {
            from: outline[0],
            to: outline[0],
            radius,
        });
    }
    Obstacle {
        id,
        kind,
        shape: ShapeKind::Capsule,
        outline,
        radius,
        segments,
        z_bottom,
        z_top,
    }
}

fn target_bank_obstacles(device: &Device) -> Vec<Obstacle> {
    let Device::TargetBank {
        id,
        x,
        y,
        width,
        height,
        count,
        spacing,
        ..
    } = device
    else {
        return Vec::new();
    };
    if !(1..=16).contains(count) {
        return Vec::new();
    }
    let (x, y) = (f64::from(*x), f64::from(*y));
    let (width, height) = (f64::from(*width), f64::from(*height));
    let spacing = f64::from(*spacing);
    (0..*count)
        .map(|index| {
            let left = x + spacing * f64::from(index);
            Obstacle {
                id: id.clone(),
                kind: "target_bank",
                shape: ShapeKind::Polygon,
                outline: vec![
                    [left, y],
                    [left + width, y],
                    [left + width, y + height],
                    [left, y + height],
                ],
                radius: 0.0,
                segments: polygon_segments(&[
                    [left, y],
                    [left + width, y],
                    [left + width, y + height],
                    [left, y + height],
                ]),
                z_bottom: 0.0,
                z_top: BALL_DIAMETER_VPU,
            }
        })
        .collect()
}

/// Splits a ramp or subway path into per-segment obstacles with elevation
/// interpolated along path length, plus the subway exit kicker collider.
fn path_obstacles(device: &Device) -> Vec<Obstacle> {
    let (id, points, radius, z_bottom, z_top, kind, kicker) = match device {
        Device::Ramp {
            id,
            points,
            width,
            height_bottom,
            height_top,
            wire,
            ..
        } => {
            let wall = if *wire { 62.0 } else { 30.0 };
            (
                id.clone(),
                points,
                f64::from(*width) / 2.0,
                f64::from(*height_bottom),
                f64::from(*height_top) + wall,
                "ramp",
                false,
            )
        }
        Device::Subway {
            id,
            points,
            width,
            height,
            ..
        } => (
            id.clone(),
            points,
            f64::from(*width) / 2.0,
            0.0,
            f64::from(*height) + 30.0,
            "subway",
            true,
        ),
        _ => return Vec::new(),
    };
    let outline: Vec<[f64; 2]> = points
        .iter()
        .map(|[x, y]| [f64::from(*x), f64::from(*y)])
        .collect();
    if outline.is_empty() {
        return Vec::new();
    }
    let mut cumulative = vec![0.0];
    for pair in outline.windows(2) {
        let length = point_distance(pair[0], pair[1]);
        cumulative.push(cumulative.last().copied().unwrap_or(0.0) + length);
    }
    let total = cumulative.last().copied().unwrap_or(0.0).max(f64::EPSILON);
    let mut result = Vec::new();
    if outline.len() == 1 {
        result.push(Obstacle {
            id: id.clone(),
            kind,
            shape: ShapeKind::Capsule,
            outline: outline.clone(),
            radius,
            segments: vec![Segment {
                from: outline[0],
                to: outline[0],
                radius,
            }],
            z_bottom,
            z_top,
        });
    }
    for index in 0..outline.len().saturating_sub(1) {
        let t0 = cumulative[index] / total;
        let t1 = cumulative[index + 1] / total;
        let za = z_bottom + (z_top - z_bottom) * t0;
        let zb = z_bottom + (z_top - z_bottom) * t1;
        result.push(Obstacle {
            id: id.clone(),
            kind,
            shape: ShapeKind::Capsule,
            outline: vec![outline[index], outline[index + 1]],
            radius,
            segments: vec![Segment {
                from: outline[index],
                to: outline[index + 1],
                radius,
            }],
            z_bottom: za.min(zb),
            z_top: za.max(zb),
        });
    }
    if kicker && let Some(exit) = outline.last().copied() {
        result.push(Obstacle {
            id: id.clone(),
            kind: "subway",
            shape: ShapeKind::Circle,
            outline: vec![exit],
            radius: 18.0,
            segments: vec![Segment {
                from: exit,
                to: exit,
                radius: 18.0,
            }],
            z_bottom: z_top - 30.0,
            z_top,
        });
    }
    result
}

/// Connected walls and mechanisms mounted inside a lane are structural
/// adjacency, not a narrow lane a ball must pass through.
fn narrow_pair_is_structural_adjacency(first: &Obstacle, second: &Obstacle, distance: f64) -> bool {
    let lane_devices = ["plunger", "gate"];
    let wall_first = first.kind == "wall";
    let wall_second = second.kind == "wall";
    if wall_first && wall_second && distance <= TOUCH_EPSILON {
        return true;
    }
    if wall_first && lane_devices.contains(&second.kind) {
        return true;
    }
    if wall_second && lane_devices.contains(&first.kind) {
        return true;
    }
    false
}

fn in_ball_plane(obstacle: &Obstacle) -> bool {
    obstacle.z_bottom < BALL_DIAMETER_VPU && obstacle.z_top > 0.0
}

fn shot_graph(devices: &[Device]) -> ShotGraph {
    let (mut release, mut trigger, mut gate, mut target) = (None, None, None, None);
    let mut kicker_drain = None;
    let mut trough_drain = None;
    for device in devices {
        match device {
            Device::Kicker {
                role: crate::strip::KickerRole::Release,
                id,
                ..
            } => release = Some(id.clone()),
            Device::Kicker {
                role: crate::strip::KickerRole::Drain,
                id,
                ..
            } => {
                if kicker_drain.is_none() {
                    kicker_drain = Some(id.clone());
                }
            }
            Device::Trough { id, .. } => {
                if trough_drain.is_none() {
                    trough_drain = Some(id.clone());
                }
            }
            Device::Trigger { id, .. } => trigger = Some(id.clone()),
            Device::Gate { id, .. } => gate = Some(id.clone()),
            Device::Target { id, .. } => target = Some(id.clone()),
            _ => {}
        }
    }
    let drain = kicker_drain.or(trough_drain);
    let mut steps = Vec::new();
    let mut complete = true;
    for candidate in [&release, &trigger, &gate, &target, &drain] {
        match candidate {
            Some(id) => steps.push((*id).clone()),
            None => complete = false,
        }
    }
    ShotGraph {
        steps,
        cycle: complete,
        complete,
    }
}

fn sweeps(devices: &[Device]) -> Vec<Sweep> {
    let mut sweeps = Vec::new();
    for device in devices {
        if let Device::Flipper {
            id,
            side,
            x,
            y,
            length,
            ..
        } = device
        {
            let pivot = [f64::from(*x), f64::from(*y)];
            let (start, end) = flipper_angles(*side);
            let rest_tip = flipper_tip(pivot, f64::from(*length), start);
            let end_tip = flipper_tip(pivot, f64::from(*length), end);
            let envelope = [
                pivot[0].min(rest_tip[0]).min(end_tip[0]) - FLIPPER_BASE_RADIUS,
                pivot[1].min(rest_tip[1]).min(end_tip[1]) - FLIPPER_BASE_RADIUS,
                pivot[0].max(rest_tip[0]).max(end_tip[0]) + FLIPPER_BASE_RADIUS,
                pivot[1].max(rest_tip[1]).max(end_tip[1]) + FLIPPER_BASE_RADIUS,
            ];
            sweeps.push(Sweep {
                id: id.clone(),
                rest_tip,
                end_tip,
                envelope,
            });
        }
    }
    sweeps
}

/// Evaluates one design. Read-only except for the optional SVG overlay.
pub fn analyse(machine: &Machine, svg_path: Option<&Path>) -> Result<Report> {
    if !(machine.bounds.right > machine.bounds.left && machine.bounds.bottom > machine.bounds.top) {
        bail!("design bounds cannot describe a playfield");
    }
    let obstacles: Vec<Obstacle> = machine
        .devices
        .iter()
        .flat_map(|device| match device {
            Device::Ramp { .. } | Device::Subway { .. } => path_obstacles(device),
            Device::TargetBank { .. } => target_bank_obstacles(device),
            _ => obstacle(device).into_iter().collect(),
        })
        .collect();
    let mut issues: Vec<Issue> = Vec::new();
    let mut clearances = Vec::new();
    let mut min_gap: Option<(f64, [String; 2])> = None;
    for (index, first) in obstacles.iter().enumerate() {
        for second in obstacles.iter().skip(index + 1) {
            if first.id == second.id {
                continue;
            }
            let distance = gap(first, second);
            let elevations_overlap = first.z_bottom < second.z_top && second.z_bottom < first.z_top;
            let relation = if !elevations_overlap {
                "separate_elevations"
            } else if distance < -TOUCH_EPSILON {
                "overlapping"
            } else {
                "same_plane"
            };
            clearances.push(Clearance {
                a: first.id.clone(),
                b: second.id.clone(),
                gap_vpu: distance,
                relation,
            });
            if elevations_overlap && in_ball_plane(first) && in_ball_plane(second) {
                if distance < -TOUCH_EPSILON {
                    issues.push(Issue {
                        code: "overlapping_colliders",
                        message: format!(
                            "colliders '{}' and '{}' overlap by {:.1} VPU; a ball would see two surfaces at once",
                            first.id,
                            second.id,
                            distance.abs()
                        ),
                        ids: vec![first.id.clone(), second.id.clone()],
                    });
                } else if distance < 2.0 * BALL_RADIUS_VPU
                    && !narrow_pair_is_structural_adjacency(first, second, distance)
                {
                    issues.push(Issue {
                        code: "narrow_lane",
                        message: format!(
                            "gap between '{}' and '{}' is {distance:.1} VPU; a {BALL_DIAMETER_VPU:.0} VPU ball needs clearance",
                            first.id, second.id
                        ),
                        ids: vec![first.id.clone(), second.id.clone()],
                    });
                }
                if min_gap.as_ref().is_none_or(|(best, _)| distance < *best) {
                    min_gap = Some((distance, [first.id.clone(), second.id.clone()]));
                }
            } else if !elevations_overlap && distance <= 0.0 {
                issues.push(Issue {
                    code: "crossing_at_separate_elevations",
                    message: format!(
                        "'{}' and '{}' cross in plan but are separated in elevation; no collision is counted",
                        first.id, second.id
                    ),
                    ids: vec![first.id.clone(), second.id.clone()],
                });
            }
        }
    }
    finish(machine, &obstacles, issues, clearances, min_gap, svg_path)
}

fn finish(
    machine: &Machine,
    obstacles: &[Obstacle],
    mut issues: Vec<Issue>,
    mut clearances: Vec<Clearance>,
    min_gap: Option<(f64, [String; 2])>,
    svg_path: Option<&Path>,
) -> Result<Report> {
    for device in &machine.devices {
        if let Device::Gate {
            id,
            rotation,
            exit_direction,
            ..
        } = device
        {
            let radians = f64::from(*rotation).to_radians();
            let flap = [radians.cos(), radians.sin()];
            let allowed = exit_direction.unwrap_or(Direction::Up).vector();
            if flap[0] * allowed[0] + flap[1] * allowed[1] < 0.0 {
                issues.push(Issue {
                    code: "reversed_gate",
                    message: format!(
                        "gate '{id}' opens against the declared exit direction; a ball would be blocked or trapped"
                    ),
                    ids: vec![id.clone()],
                });
            }
        }
        if let Device::GiGroup {
            id,
            x,
            y,
            count,
            spacing,
            radius,
            ..
        } = device
        {
            let bounds = &machine.bounds;
            let (cx, cy, radius, count, spacing) = (
                f64::from(*x),
                f64::from(*y),
                f64::from(*radius),
                f64::from(*count),
                f64::from(*spacing),
            );
            let last = cx + (count - 1.0).max(0.0) * spacing;
            let min_x = cx.min(last);
            let max_x = cx.max(last);
            let inside = min_x - radius >= f64::from(bounds.left)
                && max_x + radius <= f64::from(bounds.right)
                && cy - radius >= f64::from(bounds.top)
                && cy + radius <= f64::from(bounds.bottom);
            if !inside {
                issues.push(Issue {
                    code: "outside_bounds",
                    message: format!("device '{id}' extends outside the playfield bounds"),
                    ids: vec![id.clone()],
                });
            }
        }
        if let Device::Light {
            id, x, y, radius, ..
        }
        | Device::LaneInsert {
            id, x, y, radius, ..
        }
        | Device::Flasher {
            id, x, y, radius, ..
        }
        | Device::Trough {
            id, x, y, radius, ..
        } = device
        {
            let bounds = &machine.bounds;
            let (cx, cy, radius) = (f64::from(*x), f64::from(*y), f64::from(*radius));
            let inside = cx - radius >= f64::from(bounds.left)
                && cx + radius <= f64::from(bounds.right)
                && cy - radius >= f64::from(bounds.top)
                && cy + radius <= f64::from(bounds.bottom);
            if !inside {
                issues.push(Issue {
                    code: "outside_bounds",
                    message: format!(
                        "device '{id}' with radius {radius:.1} extends outside the playfield bounds"
                    ),
                    ids: vec![id.clone()],
                });
            }
        }
        if let Device::Flipper {
            id, x, y, length, ..
        } = device
        {
            let bounds = &machine.bounds;
            let inside = f64::from(*x) >= f64::from(bounds.left)
                && f64::from(*x) <= f64::from(bounds.right)
                && f64::from(*y) >= f64::from(bounds.top)
                && f64::from(*y) <= f64::from(bounds.bottom);
            if !inside || f64::from(*length) < 2.0 * FLIPPER_BASE_RADIUS {
                issues.push(Issue {
                    code: "invalid_pivot",
                    message: format!(
                        "flipper '{id}' has a pivot outside the playfield or a length shorter than its base"
                    ),
                    ids: vec![id.clone()],
                });
            }
        }
    }
    let graph = shot_graph(&machine.devices);
    if !graph.complete {
        issues.push(Issue {
            code: "disconnected_shot_path",
            message: "the ball path is missing a release, lane, gate, target or drain stage".into(),
            ids: graph.steps.clone(),
        });
    }
    clearances.sort_by(|a, b| {
        a.gap_vpu
            .partial_cmp(&b.gap_vpu)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    clearances.truncate(32);
    let svg = overlay(machine, obstacles, &issues);
    if let Some(path) = svg_path {
        if path.exists() {
            bail!("the SVG destination {} already exists", path.display());
        }
        fs::write(path, &svg).with_context(|| format!("Cannot write {}", path.display()))?;
    }
    Ok(Report {
        schema_version: 1,
        status: if issues.is_empty() {
            "pass"
        } else {
            "needs_evidence"
        },
        ball_diameter_vpu: BALL_DIAMETER_VPU,
        min_gap_vpu: min_gap.as_ref().map(|(gap, _)| *gap),
        min_gap_pair: min_gap.map(|(_, pair)| pair),
        issues,
        clearances,
        flipper_sweeps: sweeps(&machine.devices),
        shot_graph: graph,
        svg_bytes: svg.len(),
        note: "Clearance is computed from the design geometry only. It is not a physics trace, and a 2D offscreen comparison with Visual Pinball is still required.",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segment(from: [f64; 2], to: [f64; 2], radius: f64) -> Segment {
        Segment { from, to, radius }
    }

    #[test]
    fn segment_distance_measures_the_closest_point_not_only_the_endpoints() {
        // A long horizontal wall and a short obstacle hanging 10 VPU above its
        // middle: the closest pair is not an endpoint pair.
        let wall = segment([0.0, 0.0], [100.0, 0.0], 0.0);
        let obstacle = segment([50.0, 10.0], [50.0, 20.0], 0.0);
        assert!((segment_distance(wall, obstacle) - 10.0).abs() < 1e-9);
        assert!((segment_distance(obstacle, wall) - 10.0).abs() < 1e-9);

        // Parallel walls keep their perpendicular gap.
        let left = segment([0.0, 0.0], [100.0, 0.0], 0.0);
        let right = segment([0.0, 20.0], [100.0, 20.0], 0.0);
        assert!((segment_distance(left, right) - 20.0).abs() < 1e-9);

        // Crossing and touching segments are zero apart.
        let crossing = segment([50.0, -10.0], [50.0, 10.0], 0.0);
        assert_eq!(segment_distance(left, crossing), 0.0);
        let touching = segment([100.0, 0.0], [100.0, 30.0], 0.0);
        assert_eq!(segment_distance(left, touching), 0.0);

        // A degenerate segment behaves like a circle centre.
        let centre = segment([30.0, 25.0], [30.0, 25.0], 0.0);
        assert!((segment_distance(left, centre) - 25.0).abs() < 1e-9);

        // Radii are subtracted by the caller, not here.
        let capsule = segment([50.0, 30.0], [50.0, 40.0], 21.5);
        let gap = segment_distance(wall, capsule) - capsule.radius;
        assert!((gap - 8.5).abs() < 1e-9);
    }

    #[test]
    fn a_short_obstacle_near_a_long_wall_is_a_narrow_lane_not_a_pass() {
        let devices = vec![
            Device::Wall {
                id: "wall.long".into(),
                points: vec![[0.0, 500.0], [400.0, 500.0], [400.0, 520.0], [0.0, 520.0]],
                height: 50.0,
                bottom: None,
            },
            Device::Wall {
                id: "wall.stub".into(),
                points: vec![
                    [200.0, 470.0],
                    [240.0, 470.0],
                    [240.0, 492.0],
                    [200.0, 492.0],
                ],
                height: 50.0,
                bottom: None,
            },
        ];
        let machine = Machine {
            schema_version: 1,
            profile: crate::design::Profile::Blank,
            format_version: 1080,
            table: crate::design::TableInfo {
                name: "Stub check".into(),
                author: "VPX MCP".into(),
                version: None,
            },
            bounds: crate::design::Bounds {
                left: 0.0,
                top: 0.0,
                right: 953.0,
                bottom: 1976.0,
            },
            balls: 3,
            assumptions: Vec::new(),
            modules: Vec::new(),
            slope_degrees: None,
            glass_top_height: None,
            glass_bottom_height: None,
            devices,
        };
        let report = analyse(&machine, None).expect("analysis");
        let narrow = report
            .issues
            .iter()
            .find(|issue| {
                issue.code == "narrow_lane" && issue.ids.contains(&"wall.stub".to_owned())
            })
            .expect("the 8 VPU stub gap must be reported");
        assert!(narrow.ids.contains(&"wall.long".to_owned()), "{narrow:?}");
        assert!(
            report
                .min_gap_vpu
                .is_some_and(|gap| (gap - 8.0).abs() < 1e-6),
            "{:?}",
            report.min_gap_vpu
        );
    }
}

/// SVG overlay with the playfield, a ball-scale grid, the obstacles and the
/// offending IDs highlighted.
fn overlay(machine: &Machine, obstacles: &[Obstacle], issues: &[Issue]) -> String {
    let bounds = &machine.bounds;
    let (width, height) = (
        f64::from(bounds.right - bounds.left),
        f64::from(bounds.bottom - bounds.top),
    );
    let mut svg = String::new();
    svg.push_str(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{} {} {width} {height}\" width=\"{width}\" height=\"{height}\">\n",
        bounds.left, bounds.top
    ));
    svg.push_str("<rect x=\"0\" y=\"0\" width=\"100%\" height=\"100%\" fill=\"#101418\"/>\n");
    // Ball-scale grid: one cell is one ball diameter.
    svg.push_str("<g stroke=\"#1e2a33\" stroke-width=\"1\">\n");
    let mut x = f64::from(bounds.left);
    while x <= f64::from(bounds.right) {
        svg.push_str(&format!(
            "<line x1=\"{x}\" y1=\"{}\" x2=\"{x}\" y2=\"{}\"/>\n",
            bounds.top, bounds.bottom
        ));
        x += BALL_DIAMETER_VPU;
    }
    let mut y = f64::from(bounds.top);
    while y <= f64::from(bounds.bottom) {
        svg.push_str(&format!(
            "<line x1=\"{}\" y1=\"{y}\" x2=\"{}\" y2=\"{y}\"/>\n",
            bounds.left, bounds.right
        ));
        y += BALL_DIAMETER_VPU;
    }
    svg.push_str("</g>\n");
    let offending: Vec<&str> = issues
        .iter()
        .flat_map(|issue| issue.ids.iter().map(String::as_str))
        .collect();
    for shape in obstacles {
        let highlighted = offending.contains(&shape.id.as_str());
        let colour = if highlighted { "#ff5555" } else { "#7fd1ff" };
        match shape.shape {
            ShapeKind::Polygon => {
                let points: Vec<String> = shape
                    .outline
                    .iter()
                    .map(|[px, py]| format!("{px},{py}"))
                    .collect();
                svg.push_str(&format!(
                    "<polygon points=\"{}\" fill=\"none\" stroke=\"{colour}\" stroke-width=\"2\"/>\n",
                    points.join(" ")
                ));
            }
            ShapeKind::Circle => {
                let centre = shape.outline[0];
                svg.push_str(&format!(
                    "<circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"none\" stroke=\"{colour}\" stroke-width=\"2\"/>\n",
                    centre[0], centre[1], shape.radius
                ));
            }
            ShapeKind::Capsule | ShapeKind::Segment => {
                let width = if shape.shape == ShapeKind::Capsule {
                    shape.radius * 2.0
                } else {
                    4.0
                };
                let points: Vec<String> = shape
                    .outline
                    .iter()
                    .map(|[px, py]| format!("{px},{py}"))
                    .collect();
                svg.push_str(&format!(
                    "<polyline points=\"{}\" fill=\"none\" stroke=\"{colour}\" stroke-width=\"{width}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>\n",
                    points.join(" ")
                ));
            }
        }
        let anchor = shape.outline[0];
        svg.push_str(&format!(
            "<text x=\"{}\" y=\"{}\" fill=\"{colour}\" font-family=\"monospace\" font-size=\"18\">{} {}</text>\n",
            anchor[0] + 4.0,
            anchor[1] - 4.0,
            shape.id,
            shape.kind
        ));
    }
    for sweep in sweeps(&machine.devices) {
        svg.push_str(&format!(
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"none\" stroke=\"#ffb000\" stroke-dasharray=\"6 4\"/>\n",
            sweep.envelope[0],
            sweep.envelope[1],
            sweep.envelope[2] - sweep.envelope[0],
            sweep.envelope[3] - sweep.envelope[1]
        ));
    }
    svg.push_str("</svg>\n");
    svg
}

struct Options {
    design: std::path::PathBuf,
    svg: Option<std::path::PathBuf>,
}

fn parse_args(args: Vec<std::ffi::OsString>) -> Result<Options> {
    let mut args = args.into_iter();
    let mut design = None;
    let mut svg = None;
    while let Some(value) = args.next() {
        let text = value
            .into_string()
            .map_err(|_| anyhow::anyhow!("arguments must be Unicode"))?;
        let slot = match text.as_str() {
            "--design" => &mut design,
            "--svg" => &mut svg,
            other => bail!("unknown option {other}"),
        };
        let value = args
            .next()
            .and_then(|value| value.into_string().ok())
            .with_context(|| format!("{text} requires a value"))?;
        if slot.replace(std::path::PathBuf::from(value)).is_some() {
            bail!("{text} may be supplied once");
        }
    }
    Ok(Options {
        design: design.context("--design is required")?,
        svg,
    })
}

/// Entry point for `--layout-check`. Exit codes: `0` pass, `2` invalid input,
/// `3` needs evidence, `4` execution or output error.
pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    let options = match parse_args(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_LAYOUT_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let bytes = match fs::read(&options.design) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("VPX_LAYOUT_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let machine = match parse(&bytes) {
        Ok(machine) => machine,
        Err(error) => {
            eprintln!("VPX_LAYOUT_INVALID_INPUT: {error:#}");
            return 2;
        }
    };
    let report = match analyse(&machine, options.svg.as_deref()) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("VPX_LAYOUT_EXECUTION_ERROR: {error:#}");
            return 4;
        }
    };
    match serde_json::to_string_pretty(&report) {
        Ok(text) => {
            println!("{text}");
            if report.status == "pass" { 0 } else { 3 }
        }
        Err(error) => {
            eprintln!("VPX_LAYOUT_OUTPUT_ERROR: {error}");
            4
        }
    }
}
