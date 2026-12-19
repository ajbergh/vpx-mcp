//! Bounded native control-point authoring. Validation describes the control
//! polygon/polyline, not the swept VPX collision mesh or gameplay behavior.
use crate::item_create::Kind;
use anyhow::{Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use vpin::vpx::{
    self,
    gameitem::{
        GameItemEnum,
        dragpoint::DragPoint,
        flasher::{Flasher, RenderMode},
        light::Light,
        ramp::{Ramp, RampType},
        rubber::Rubber,
        trigger::{Trigger, TriggerShape},
        wall::Wall,
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Shape {
    Wall {
        points: Vec<Point>,
        height_bottom: f32,
        height_top: f32,
        collidable: bool,
    },
    Ramp {
        points: Vec<Point>,
        height_bottom: f32,
        height_top: f32,
        width_bottom: f32,
        width_top: f32,
        left_wall_height: f32,
        right_wall_height: f32,
        smooth: bool,
        collidable: bool,
    },
    Rubber {
        points: Vec<Point>,
        height: f32,
        thickness: i32,
        smooth: bool,
        collidable: bool,
    },
    Trigger {
        points: Vec<Point>,
        hit_height: f32,
        enabled: bool,
    },
    Flasher {
        points: Vec<Point>,
        height: f32,
        alpha: i32,
        visible: bool,
        smooth: bool,
    },
    ShapedLight {
        points: Vec<Point>,
        center: Point,
        intensity: f32,
        falloff_radius: f32,
        smooth: bool,
    },
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub expected_source_sha256: String,
    pub name: String,
    pub geometry: Shape,
}
impl Shape {
    pub(crate) fn kind(&self) -> Kind {
        match self {
            Self::Wall { .. } => Kind::Wall,
            Self::Ramp { .. } => Kind::Ramp,
            Self::Rubber { .. } => Kind::Rubber,
            Self::Trigger { .. } => Kind::Trigger,
            Self::Flasher { .. } => Kind::Flasher,
            Self::ShapedLight { .. } => Kind::Light,
        }
    }
    pub(crate) fn points(&self) -> &[Point] {
        match self {
            Self::Wall { points, .. }
            | Self::Ramp { points, .. }
            | Self::Rubber { points, .. }
            | Self::Trigger { points, .. }
            | Self::Flasher { points, .. }
            | Self::ShapedLight { points, .. } => points,
        }
    }
    pub(crate) fn anchor(&self) -> (f32, f32) {
        if let Self::ShapedLight { center, .. } = self {
            return (center.x, center.y);
        }
        let p = self.points();
        if matches!(self, Self::Trigger { .. }) {
            let n = p.len() as f64;
            (
                (p.iter().map(|v| v.x as f64).sum::<f64>() / n) as f32,
                (p.iter().map(|v| v.y as f64).sum::<f64>() / n) as f32,
            )
        } else {
            (p[0].x, p[0].y)
        }
    }
    fn closed(&self) -> bool {
        !matches!(self, Self::Ramp { .. })
    }
    fn smooth(&self) -> bool {
        match self {
            Self::Ramp { smooth, .. }
            | Self::Rubber { smooth, .. }
            | Self::Flasher { smooth, .. }
            | Self::ShapedLight { smooth, .. } => *smooth,
            _ => false,
        }
    }
    pub(crate) fn validate(&self) -> Result<()> {
        let p = self.points();
        validate_points(p, self.closed())?;
        let height = |v: f32| (-1000.0..=10000.0).contains(&v);
        let positive = |v: f32| (1.0..=1000.0).contains(&v);
        let wall = |v: f32| (0.0..=1000.0).contains(&v);
        let ok = match self {
            Self::Wall {
                height_bottom,
                height_top,
                ..
            } => height(*height_bottom) && height(*height_top) && height_top > height_bottom,
            Self::Ramp {
                height_bottom,
                height_top,
                width_bottom,
                width_top,
                left_wall_height,
                right_wall_height,
                ..
            } => {
                height(*height_bottom)
                    && height(*height_top)
                    && positive(*width_bottom)
                    && positive(*width_top)
                    && wall(*left_wall_height)
                    && wall(*right_wall_height)
            }
            Self::Rubber {
                height: h,
                thickness,
                ..
            } => height(*h) && (1..=100).contains(thickness),
            Self::Trigger { hit_height, .. } => positive(*hit_height),
            Self::Flasher {
                height: h, alpha, ..
            } => height(*h) && (0..=100).contains(alpha),
            Self::ShapedLight {
                center,
                intensity,
                falloff_radius,
                ..
            } => {
                center.x.is_finite()
                    && center.y.is_finite()
                    && center.x.abs() <= 100000.0
                    && center.y.abs() <= 100000.0
                    && (0.0..=1000.0).contains(intensity)
                    && positive(*falloff_radius)
            }
        };
        if !ok {
            bail!("Geometry dimensions outside conservative tool policy");
        }
        Ok(())
    }
    fn drag_points(&self) -> Vec<DragPoint> {
        self.points()
            .iter()
            .map(|p| DragPoint {
                x: p.x,
                y: p.y,
                z: 0.0,
                smooth: self.smooth(),
                has_auto_texture: true,
                ..Default::default()
            })
            .collect()
    }
    pub(crate) fn item(&self, name: &str) -> GameItemEnum {
        match self {
            Self::Wall {
                height_bottom,
                height_top,
                collidable,
                ..
            } => {
                let mut v = Wall::default();
                v.name = name.into();
                v.height_bottom = *height_bottom;
                v.height_top = *height_top;
                v.is_collidable = *collidable;
                v.drag_points = self.drag_points();
                GameItemEnum::Wall(v)
            }
            Self::Ramp {
                height_bottom,
                height_top,
                width_bottom,
                width_top,
                left_wall_height,
                right_wall_height,
                collidable,
                ..
            } => {
                let mut v = Ramp::default();
                v.name = name.into();
                v.ramp_type = RampType::Flat;
                v.height_bottom = *height_bottom;
                v.height_top = *height_top;
                v.width_bottom = *width_bottom;
                v.width_top = *width_top;
                v.left_wall_height = *left_wall_height;
                v.right_wall_height = *right_wall_height;
                v.left_wall_height_visible = *left_wall_height;
                v.right_wall_height_visible = *right_wall_height;
                v.is_collidable = *collidable;
                v.drag_points = self.drag_points();
                GameItemEnum::Ramp(v)
            }
            Self::Rubber {
                height,
                thickness,
                collidable,
                ..
            } => {
                let mut v = Rubber::default();
                v.name = name.into();
                v.height = *height;
                v.thickness = *thickness;
                v.is_collidable = *collidable;
                v.drag_points = self.drag_points();
                GameItemEnum::Rubber(v)
            }
            Self::Trigger {
                hit_height,
                enabled,
                ..
            } => {
                let mut v = Trigger::default();
                v.name = name.into();
                v.shape = TriggerShape::None;
                let (x, y) = self.anchor();
                v.center.x = x;
                v.center.y = y;
                v.is_visible = false;
                v.is_enabled = *enabled;
                v.hit_height = *hit_height;
                v.drag_points = self.drag_points();
                GameItemEnum::Trigger(v)
            }
            Self::Flasher {
                height,
                alpha,
                visible,
                ..
            } => {
                let mut v = Flasher::default();
                v.name = name.into();
                v.height = *height;
                v.alpha = *alpha;
                v.is_visible = *visible;
                v.drag_points = self.drag_points();
                GameItemEnum::Flasher(v)
            }
            Self::ShapedLight {
                center,
                intensity,
                falloff_radius,
                ..
            } => {
                let mut v = Light::default();
                v.name = name.into();
                v.center.x = center.x;
                v.center.y = center.y;
                v.is_backglass = false;
                v.intensity = *intensity;
                v.falloff_radius = *falloff_radius;
                v.drag_points = self.drag_points();
                GameItemEnum::Light(v)
            }
        }
    }
    pub(crate) fn matches(&self, item: &GameItemEnum, name: &str) -> bool {
        if item.name() != name || item.is_locked() != Some(false) {
            return false;
        }
        let points = match (self, item) {
            (
                Self::Wall {
                    height_bottom,
                    height_top,
                    collidable,
                    ..
                },
                GameItemEnum::Wall(v),
            ) if v.height_bottom == *height_bottom
                && v.height_top == *height_top
                && v.is_collidable == *collidable =>
            {
                &v.drag_points
            }
            (
                Self::Ramp {
                    height_bottom,
                    height_top,
                    width_bottom,
                    width_top,
                    left_wall_height,
                    right_wall_height,
                    collidable,
                    ..
                },
                GameItemEnum::Ramp(v),
            ) if v.height_bottom == *height_bottom
                && v.height_top == *height_top
                && v.width_bottom == *width_bottom
                && v.width_top == *width_top
                && v.left_wall_height == *left_wall_height
                && v.right_wall_height == *right_wall_height
                && v.left_wall_height_visible == *left_wall_height
                && v.right_wall_height_visible == *right_wall_height
                && v.is_collidable == *collidable
                && matches!(v.ramp_type, RampType::Flat) =>
            {
                &v.drag_points
            }
            (
                Self::Rubber {
                    height,
                    thickness,
                    collidable,
                    ..
                },
                GameItemEnum::Rubber(v),
            ) if v.height == *height
                && v.thickness == *thickness
                && v.is_collidable == *collidable =>
            {
                &v.drag_points
            }
            (
                Self::Trigger {
                    hit_height,
                    enabled,
                    ..
                },
                GameItemEnum::Trigger(v),
            ) if v.hit_height == *hit_height
                && v.is_enabled == *enabled
                && !v.is_visible
                && matches!(v.shape, TriggerShape::None)
                && (v.center.x, v.center.y) == self.anchor() =>
            {
                &v.drag_points
            }
            (
                Self::Flasher {
                    height,
                    alpha,
                    visible,
                    ..
                },
                GameItemEnum::Flasher(v),
            ) if v.height == *height
                && v.alpha == *alpha
                && v.is_visible == *visible
                && supported_flasher(v) =>
            {
                &v.drag_points
            }
            (
                Self::ShapedLight {
                    center,
                    intensity,
                    falloff_radius,
                    ..
                },
                GameItemEnum::Light(v),
            ) if !v.is_backglass
                && v.center.x.to_bits() == center.x.to_bits()
                && v.center.y.to_bits() == center.y.to_bits()
                && v.intensity.to_bits() == intensity.to_bits()
                && v.falloff_radius.to_bits() == falloff_radius.to_bits() =>
            {
                &v.drag_points
            }
            _ => return false,
        };
        points.len() == self.points().len()
            && points.iter().zip(self.points()).all(|(a, b)| {
                a.x.to_bits() == b.x.to_bits()
                    && a.y.to_bits() == b.y.to_bits()
                    && a.z == 0.0
                    && a.smooth == self.smooth()
                    && a.has_auto_texture
                    && !a.is_locked
            })
    }
}
/// Only ordinary playfield flashers without deprecated stored center
/// records, display links or external render modes are authored.
pub(crate) fn supported_flasher(v: &Flasher) -> bool {
    !v.backglass.unwrap_or(false)
        && !v.is_dmd.unwrap_or(false)
        && matches!(v.render_mode.as_ref(), None | Some(RenderMode::Flasher))
        && v.pos_x.is_none()
        && v.pos_y.is_none()
        && v.image_src_link.as_deref().is_none_or(str::is_empty)
        && v.state_src_link.as_deref().is_none_or(str::is_empty)
}
pub(crate) fn validate_points(p: &[Point], closed: bool) -> Result<()> {
    let min = if closed { 3 } else { 2 };
    if !(min..=128).contains(&p.len())
        || p.iter().any(|v| {
            !v.x.is_finite() || !v.y.is_finite() || v.x.abs() > 100000.0 || v.y.abs() > 100000.0
        })
    {
        bail!("Invalid control-point count or coordinates");
    }
    for i in 0..p.len() {
        for j in i + 1..p.len() {
            if p[i] == p[j] {
                bail!("Repeated control point");
            }
        }
    }
    let n = if closed { p.len() } else { p.len() - 1 };
    for i in 0..n {
        let a = p[i];
        let b = p[(i + 1) % p.len()];
        let dx = b.x as f64 - a.x as f64;
        let dy = b.y as f64 - a.y as f64;
        if dx * dx + dy * dy < 1.0 {
            bail!("Control-point segment shorter than one VPU");
        }
        // Reject reversals/overlap at neighboring segments.
        if i + 1 < n || closed {
            let c = p[(i + 2) % p.len()];
            let ex = c.x as f64 - b.x as f64;
            let ey = c.y as f64 - b.y as f64;
            if orient(a, b, c) == 0.0 && dx * ex + dy * ey <= 0.0 {
                bail!("Adjacent segments reverse or overlap");
            }
        }
        for j in i + 2..n {
            if closed && i == 0 && j == n - 1 {
                continue;
            }
            if intersects(a, b, p[j], p[(j + 1) % p.len()]) {
                bail!("Control-point segments intersect");
            }
        }
    }
    if closed {
        let area2: f64 = (0..p.len())
            .map(|i| {
                let a = p[i];
                let b = p[(i + 1) % p.len()];
                a.x as f64 * b.y as f64 - b.x as f64 * a.y as f64
            })
            .sum();
        if area2.abs() < 2.0 {
            bail!("Degenerate control polygon");
        }
    }
    Ok(())
}
fn orient(a: Point, b: Point, c: Point) -> f64 {
    (b.x as f64 - a.x as f64) * (c.y as f64 - a.y as f64)
        - (b.y as f64 - a.y as f64) * (c.x as f64 - a.x as f64)
}
fn on(a: Point, b: Point, c: Point) -> bool {
    c.x >= a.x.min(b.x) && c.x <= a.x.max(b.x) && c.y >= a.y.min(b.y) && c.y <= a.y.max(b.y)
}
fn intersects(a: Point, b: Point, c: Point, d: Point) -> bool {
    let (o1, o2, o3, o4) = (
        orient(a, b, c),
        orient(a, b, d),
        orient(c, d, a),
        orient(c, d, b),
    );
    (o1 == 0.0 && on(a, b, c))
        || (o2 == 0.0 && on(a, b, d))
        || (o3 == 0.0 && on(c, d, a))
        || (o4 == 0.0 && on(c, d, b))
        || (((o1 > 0.0 && o2 < 0.0) || (o1 < 0.0 && o2 > 0.0))
            && ((o3 > 0.0 && o4 < 0.0) || (o3 < 0.0 && o4 > 0.0)))
}
pub(crate) fn generate(shape: &Shape, name: &str, version: u32) -> Result<(u32, String, Vec<u8>)> {
    if !matches!(version, 1072 | 1080) {
        bail!("Unsupported geometry authoring format");
    }
    shape.validate()?;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("geometry.vpx");
    vpx::new_minimal_vpx(&path)?;
    let mut t = vpx::read(&path)?;
    t.version = vpx::version::Version::new(version);
    let item = shape.item(name);
    let item_type = item.type_name();
    t.add_game_item(item);
    vpx::write(&path, &t)?;
    let raw = crate::apply_property::read_item_at(&path, 0)?;
    if !shape.matches(&vpx::gameitem::read(&raw)?, name) {
        bail!("Generated geometry readback mismatch");
    }
    Ok((vpx::open(&path)?.read_version()?.u32(), item_type, raw))
}
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct StoredPoint {
    pub index: usize,
    pub x: Option<f32>,
    pub y: Option<f32>,
    pub z: Option<f32>,
    pub smooth: bool,
    pub is_slingshot: Option<bool>,
    pub has_auto_texture: bool,
    pub tex_coord: Option<f32>,
    pub is_locked: bool,
}
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct PointPage {
    pub schema_version: u32,
    pub source: crate::change_plan::Fingerprint,
    pub index: usize,
    pub item_name: String,
    pub item_type: String,
    pub total_points: usize,
    pub start: usize,
    pub next_start: Option<usize>,
    pub points: Vec<StoredPoint>,
}
/// Inspect decoded control points only, without returning mesh payloads.
pub fn inspect(
    path: &std::path::Path,
    index: usize,
    start: usize,
    limit: usize,
) -> Result<PointPage> {
    use anyhow::Context;
    if !(1..=128).contains(&limit) {
        bail!("Control-point page limit must be 1–128");
    }
    let source = crate::change_plan::fingerprint(path)?;
    let items = vpx::open(path)?.read_gameitems()?;
    let item = items.get(index).context("Object index out of range")?;
    let points = match item {
        GameItemEnum::Wall(v) => &v.drag_points,
        GameItemEnum::Ramp(v) => &v.drag_points,
        GameItemEnum::Rubber(v) => &v.drag_points,
        GameItemEnum::Trigger(v) => &v.drag_points,
        GameItemEnum::Light(v) => &v.drag_points,
        GameItemEnum::Flasher(v) => &v.drag_points,
        _ => bail!("Object type has no supported control-point inspection"),
    };
    if start > points.len() {
        bail!("Control-point start out of range");
    }
    let end = start.saturating_add(limit).min(points.len());
    let finite = |n: f32| n.is_finite().then_some(n);
    let page = points[start..end]
        .iter()
        .enumerate()
        .map(|(i, p)| StoredPoint {
            index: start + i,
            x: finite(p.x),
            y: finite(p.y),
            z: finite(p.z),
            smooth: p.smooth,
            is_slingshot: p.is_slingshot,
            has_auto_texture: p.has_auto_texture,
            tex_coord: finite(p.tex_coord),
            is_locked: p.is_locked,
        })
        .collect();
    if crate::change_plan::fingerprint(path)? != source {
        bail!("Source changed during control-point inspection");
    }
    let mut name_end = item.name().len().min(256);
    while !item.name().is_char_boundary(name_end) {
        name_end -= 1;
    }
    Ok(PointPage {
        schema_version: 1,
        source,
        index,
        item_name: item.name()[..name_end].into(),
        item_type: item.type_name(),
        total_points: points.len(),
        start,
        next_start: (end < points.len()).then_some(end),
        points: page,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    fn pts() -> Vec<Point> {
        vec![
            Point { x: 100.0, y: 100.0 },
            Point { x: 200.0, y: 100.0 },
            Point { x: 200.0, y: 200.0 },
            Point { x: 100.0, y: 200.0 },
        ]
    }
    #[test]
    fn inspection_is_paged_and_source_bound() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut t = vpx::read(&path)?;
        let s = Shape::Wall {
            points: pts(),
            height_bottom: 0.0,
            height_top: 50.0,
            collidable: true,
        };
        t.add_game_item(s.item("Boundary"));
        vpx::write(&path, &t)?;
        let before = crate::change_plan::fingerprint(&path)?;
        let page = inspect(&path, 0, 0, 2)?;
        assert_eq!(page.total_points, 4);
        assert_eq!(page.next_start, Some(2));
        assert_eq!(page.points[0].x, Some(100.0));
        assert_eq!(page.source, before);
        assert_eq!(inspect(&path, 0, 2, 2)?.next_start, None);
        assert!(inspect(&path, 0, 5, 2).is_err());
        assert!(inspect(&path, 0, 0, 129).is_err());
        assert_eq!(crate::change_plan::fingerprint(&path)?, before);
        Ok(())
    }
    #[test]
    fn shaped_light_append_preserves_independent_center_and_version() -> Result<()> {
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let before = crate::change_plan::fingerprint(&path)?;
        let shape = Shape::ShapedLight {
            points: pts(),
            center: Point { x: 125.0, y: 140.0 },
            intensity: 2.0,
            falloff_radius: 100.0,
            smooth: true,
        };
        for version in [1072, 1080] {
            let (_, _, raw) = generate(&shape, "Glow", version)?;
            assert!(shape.matches(&vpx::gameitem::read(&raw)?, "Glow"));
        }
        let p = crate::item_create::plan_geometry(
            &path,
            "source.vpx",
            &Edit {
                expected_source_sha256: before.sha256.clone(),
                name: "Glow".into(),
                geometry: shape,
            },
        )?;
        crate::apply_item::apply(src.path(), out.path(), "result.vpx", &p, |_| Ok(()))?;
        assert!(crate::apply_item::matches_plan(
            &out.path().join("result.vpx"),
            &p
        )?);
        assert_eq!(crate::change_plan::fingerprint(&path)?, before);
        Ok(())
    }
    #[test]
    fn geometry_validation_and_generation() -> Result<()> {
        let shapes = [
            Shape::Wall {
                points: pts(),
                height_bottom: 0.0,
                height_top: 50.0,
                collidable: true,
            },
            Shape::Ramp {
                points: pts(),
                height_bottom: 0.0,
                height_top: 80.0,
                width_bottom: 80.0,
                width_top: 60.0,
                left_wall_height: 20.0,
                right_wall_height: 30.0,
                smooth: true,
                collidable: true,
            },
            Shape::Rubber {
                points: pts(),
                height: 25.0,
                thickness: 8,
                smooth: true,
                collidable: true,
            },
            Shape::Trigger {
                points: pts(),
                hit_height: 50.0,
                enabled: true,
            },
        ];
        for s in shapes {
            let (_, _, raw) = generate(&s, "TestGeometry", 1072)?;
            assert!(s.matches(&vpx::gameitem::read(&raw)?, "TestGeometry"));
        }
        let mut p = pts();
        p.swap(1, 2);
        assert!(
            Shape::Wall {
                points: p,
                height_bottom: 0.0,
                height_top: 50.0,
                collidable: true
            }
            .validate()
            .is_err()
        );
        let mut p = pts();
        p.push(p[0]);
        assert!(
            Shape::Trigger {
                points: p,
                hit_height: 50.0,
                enabled: true
            }
            .validate()
            .is_err()
        );
        Ok(())
    }
}
