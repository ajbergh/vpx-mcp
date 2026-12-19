//! Selective nested DPNT edits; no whole-item reserialization.
use crate::{
    apply_plan, apply_property,
    change_plan::{self, Fingerprint, PlanValidation},
    geometry::{self, Point},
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
    ops::Range,
    path::Path,
};
use vpin::vpx::{
    self,
    gameitem::{GameItemEnum, dragpoint::DragPoint},
};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Value {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub smooth: bool,
}
impl Value {
    fn read(p: &DragPoint) -> Self {
        Self {
            x: p.x,
            y: p.y,
            z: p.z,
            smooth: p.smooth,
        }
    }
    fn same(self, o: Self) -> bool {
        self.x.to_bits() == o.x.to_bits()
            && self.y.to_bits() == o.y.to_bits()
            && self.z.to_bits() == o.z.to_bits()
            && self.smooth == o.smooth
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Change {
    pub point_index: usize,
    pub expected: Value,
    pub proposed: Value,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub expected_source_sha256: String,
    pub index: usize,
    pub expected_name: String,
    pub changes: Vec<Change>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Topology {
    Insert {
        before_index: usize,
        expected_count: usize,
        point: Value,
    },
    Delete {
        point_index: usize,
        expected_count: usize,
        expected: Value,
    },
    /// All indices refer to the original point list. Multiple insertions
    /// at a boundary retain their declared order.
    Batch {
        expected_count: usize,
        operations: Vec<TopologyOperation>,
    },
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum TopologyOperation {
    Insert { before_index: usize, point: Value },
    Delete { point_index: usize, expected: Value },
}
impl Topology {
    fn final_count(&self) -> Option<usize> {
        match self {
            Self::Insert { expected_count, .. } => expected_count.checked_add(1),
            Self::Delete { expected_count, .. } => expected_count.checked_sub(1),
            Self::Batch {
                expected_count,
                operations,
            } => {
                let inserts = operations
                    .iter()
                    .filter(|op| matches!(op, TopologyOperation::Insert { .. }))
                    .count();
                expected_count
                    .checked_sub(operations.len() - inserts)?
                    .checked_add(inserts)
            }
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TopologyEdit {
    pub expected_source_sha256: String,
    pub index: usize,
    pub expected_name: String,
    pub topology: Topology,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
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
    pub changes: Vec<Change>,
    pub original_stream_sha256: String,
    pub proposed_stream_sha256: String,
    pub proposed_stream_bytes: usize,
    pub apply_enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topology: Option<Topology>,
}
fn points(item: &GameItemEnum) -> Result<(&[DragPoint], bool)> {
    Ok(match item {
        GameItemEnum::Wall(v) => (&v.drag_points, true),
        GameItemEnum::Ramp(v) => (&v.drag_points, false),
        GameItemEnum::Rubber(v) => (&v.drag_points, true),
        GameItemEnum::Trigger(v)
            if matches!(v.shape, vpin::vpx::gameitem::trigger::TriggerShape::None)
                && !v.is_visible =>
        {
            (&v.drag_points, true)
        }
        GameItemEnum::Light(v) if !v.is_backglass && !v.drag_points.is_empty() => {
            (&v.drag_points, true)
        }
        GameItemEnum::Flasher(v) if geometry::supported_flasher(v) && !v.drag_points.is_empty() => {
            (&v.drag_points, true)
        }
        _ => bail!("Unsupported control-point authoring layout"),
    })
}
/// Walls, ramps and rubbers use PNTS. Polygon triggers and lights store a
/// contiguous DPNT suffix without that marker.
fn point_ranges(raw: &[u8], require_marker: bool) -> Result<Vec<Range<usize>>> {
    let mut ranges = Vec::new();
    let mut marker = false;
    let mut in_points = false;
    item_patch::walk(raw, |tag, r| {
        match &tag {
            b"PNTS" => {
                if !require_marker || marker || in_points || r.len() != 8 {
                    bail!("Invalid point marker");
                }
                marker = true;
                in_points = true;
            }
            b"DPNT" => {
                if (require_marker && !marker) || r.len() <= 8 || ranges.len() >= 128 {
                    bail!("Unsupported point framing or count");
                }
                in_points = true;
                ranges.push(r.start + 8..r.end);
            }
            _ => {
                if in_points {
                    bail!("Unknown point section record");
                }
            }
        }
        Ok(())
    })?;
    if (require_marker && !marker) || ranges.is_empty() {
        bail!("Missing point section");
    }
    Ok(ranges)
}
fn payload(raw: &[u8], r: &Range<usize>, tag: &[u8; 4]) -> Result<Range<usize>> {
    // item_patch expects a four-byte item type prefix; use a synthetic prefix
    // solely for scanning the nested stream, never for publication.
    let mut framed = vec![0; 4];
    framed.extend_from_slice(&raw[r.clone()]);
    let rec = item_patch::record(&framed, tag)?;
    Ok(r.start + rec.start + 4..r.start + rec.end - 4)
}
fn replace(raw: &mut [u8], r: Range<usize>, old: &[u8], new: &[u8]) -> Result<()> {
    if raw.get(r.clone()) != Some(old) || old.len() != new.len() {
        bail!("Nested record differs from expected canonical value");
    }
    raw[r].copy_from_slice(new);
    Ok(())
}
fn mean(points: &[Point]) -> Result<(f32, f32)> {
    if points.is_empty() {
        bail!("Empty polygon");
    }
    let n = points.len() as f64;
    Ok((
        (points.iter().map(|p| p.x as f64).sum::<f64>() / n) as f32,
        (points.iter().map(|p| p.y as f64).sum::<f64>() / n) as f32,
    ))
}
fn trigger_center(item: &GameItemEnum, points: &[Point]) -> Result<Option<(f32, f32)>> {
    if let GameItemEnum::Trigger(v) = item {
        let expected = mean(points)?;
        if v.center.x.to_bits() != expected.0.to_bits()
            || v.center.y.to_bits() != expected.1.to_bits()
        {
            bail!("Stored trigger center does not equal the canonical control-point mean");
        }
        return Ok(Some(expected));
    }
    Ok(None)
}
/// Translate a canonical control-point item without regenerating any other
/// record. Destination x/y denotes the new first point, or the stored
/// polygon trigger center for triggers.
pub(crate) fn translate(
    raw: &[u8],
    x: f32,
    y: f32,
    bounds: (f32, f32, f32, f32),
) -> Result<Vec<u8>> {
    let item = vpx::gameitem::read(raw)?;
    if item.is_locked() != Some(false) {
        bail!("Geometry object locked");
    }
    let (stored, closed) = points(&item)?;
    let ranges = point_ranges(
        raw,
        !matches!(
            &item,
            GameItemEnum::Trigger(_) | GameItemEnum::Light(_) | GameItemEnum::Flasher(_)
        ),
    )?;
    if ranges.len() != stored.len() || stored.is_empty() {
        bail!("Geometry point count mismatch");
    }
    let initial: Vec<Point> = stored.iter().map(|p| Point { x: p.x, y: p.y }).collect();
    geometry::validate_points(&initial, closed)?;
    let trigger = trigger_center(&item, &initial)?;
    // Light center is independent of the polygon mean. Translate the
    // center and all absolute control points by the same displacement.
    let light = if let GameItemEnum::Light(v) = &item {
        Some((v.center.x, v.center.y))
    } else {
        None
    };
    let center = trigger.or(light);
    let anchor = center.unwrap_or((stored[0].x, stored[0].y));
    if !anchor.0.is_finite()
        || !anchor.1.is_finite()
        || !(bounds.0..=bounds.1).contains(&x)
        || !(bounds.2..=bounds.3).contains(&y)
    {
        bail!("Invalid geometry translation anchor");
    }
    let dx = x as f64 - anchor.0 as f64;
    let dy = y as f64 - anchor.1 as f64;
    let mut out = raw.to_vec();
    let mut proposed = Vec::new();
    for (i, (p, r)) in stored.iter().zip(&ranges).enumerate() {
        if p.is_locked {
            bail!("Geometry contains locked point");
        }
        let next = if i == 0 && center.is_none() {
            Point { x, y }
        } else {
            Point {
                x: (p.x as f64 + dx) as f32,
                y: (p.y as f64 + dy) as f32,
            }
        };
        if !(bounds.0..=bounds.1).contains(&next.x) || !(bounds.2..=bounds.3).contains(&next.y) {
            bail!("Translated point outside playfield bounds");
        }
        let xy = |a: f32, b: f32| [a.to_le_bytes(), b.to_le_bytes()].concat();
        replace(
            &mut out,
            payload(raw, r, b"VCEN")?,
            &xy(p.x, p.y),
            &xy(next.x, next.y),
        )?;
        proposed.push(next);
    }
    geometry::validate_points(&proposed, closed)?;
    if let Some(old) = center {
        let new = if trigger.is_some() {
            mean(&proposed)?
        } else {
            (x, y)
        };
        if new.0.to_bits() != x.to_bits() || new.1.to_bits() != y.to_bits() {
            bail!("Translated trigger mean differs from requested center after rounding");
        }
        out = item_patch::center(&out, old, new)?;
    }
    let after = vpx::gameitem::read(&out)?;
    let (readback, _) = points(&after)?;
    trigger_center(&after, &proposed)?;
    if let GameItemEnum::Light(v) = &after {
        if v.center.x.to_bits() != x.to_bits() || v.center.y.to_bits() != y.to_bits() {
            bail!("Translated light center mismatch");
        }
    }
    if after.name() != item.name()
        || after.type_name() != item.type_name()
        || after.is_locked() != Some(false)
        || readback.len() != proposed.len()
        || readback
            .iter()
            .zip(&proposed)
            .any(|(p, q)| p.x.to_bits() != q.x.to_bits() || p.y.to_bits() != q.y.to_bits())
    {
        bail!("Translated point readback mismatch");
    }
    Ok(out)
}
fn encoded_point(point: &DragPoint) -> Result<Vec<u8>> {
    // The pinned VPin BIFF writer module is crate-private. Use its public
    // table writer on a disposable minimal table, not on the reviewed file.
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("point.vpx");
    vpx::new_minimal_vpx(&path)?;
    let mut table = vpx::read(&path)?;
    let mut wall = vpx::gameitem::wall::Wall::default();
    wall.name = "PointTemplate".into();
    wall.drag_points = vec![point.clone()];
    table.add_game_item(GameItemEnum::Wall(wall));
    vpx::write(&path, &table)?;
    let raw = apply_property::read_item_at(&path, 0)?;
    let ranges = point_ranges(&raw, true)?;
    if ranges.len() != 1 {
        bail!("Unexpected generated point count");
    }
    let item = vpx::gameitem::read(&raw)?;
    let (decoded, _) = points(&item)?;
    if decoded != std::slice::from_ref(point) {
        bail!("Generated point differs from requested value");
    }
    let r = &ranges[0];
    Ok(raw[r.start - 8..r.end].to_vec())
}
fn batch_topology(
    raw: &[u8],
    item: &GameItemEnum,
    stored: &[DragPoint],
    ranges: &[Range<usize>],
    expected_count: usize,
    operations: &[TopologyOperation],
) -> Result<(Vec<u8>, Vec<DragPoint>)> {
    use std::collections::{BTreeMap, BTreeSet};
    if expected_count != stored.len() || !(2..=16).contains(&operations.len()) {
        bail!("Batch topology requires exact original count and 2–16 operations");
    }
    let mut insertions = BTreeMap::<usize, Vec<DragPoint>>::new();
    let mut deletions = BTreeSet::new();
    for op in operations {
        match op {
            TopologyOperation::Insert {
                before_index,
                point,
            } => {
                if *before_index > stored.len()
                    || !(-1000.0..=10000.0).contains(&point.z)
                    || (!matches!(item, GameItemEnum::Ramp(_)) && point.z != 0.0)
                {
                    bail!("Invalid batch insertion index or Z");
                }
                insertions
                    .entry(*before_index)
                    .or_default()
                    .push(DragPoint {
                        x: point.x,
                        y: point.y,
                        z: point.z,
                        smooth: point.smooth,
                        has_auto_texture: true,
                        ..Default::default()
                    });
            }
            TopologyOperation::Delete {
                point_index,
                expected,
            } => {
                let point = stored
                    .get(*point_index)
                    .context("Batch deletion index out of range")?;
                if !deletions.insert(*point_index) || !Value::read(point).same(*expected) {
                    bail!("Duplicate or stale batch deletion");
                }
                let canonical = encoded_point(point)?;
                if raw[ranges[*point_index].clone()] != canonical[8..] {
                    bail!("Batch deletion would discard noncanonical or unknown point records");
                }
            }
        }
    }
    let count = stored.len() - deletions.len() + insertions.values().map(Vec::len).sum::<usize>();
    if count > 128 {
        bail!("Batch topology exceeds point limit");
    }
    let first = ranges.first().context("Missing original point section")?;
    let last = ranges.last().context("Missing original point section")?;
    let mut out = raw[..first.start - 8].to_vec();
    let mut proposed = Vec::with_capacity(count);
    for i in 0..=stored.len() {
        if let Some(points) = insertions.get(&i) {
            let neighbor = &ranges[i.min(ranges.len() - 1)];
            let old_size =
                u32::from_le_bytes(raw[neighbor.start - 8..neighbor.start - 4].try_into()?);
            for p in points {
                let mut record = encoded_point(p)?;
                if old_size != 4 {
                    let size = u32::try_from(record.len() - 4)?;
                    record[..4].copy_from_slice(&size.to_le_bytes());
                }
                out.extend(record);
                proposed.push(p.clone());
            }
        }
        if i < stored.len() && !deletions.contains(&i) {
            let r = &ranges[i];
            out.extend_from_slice(&raw[r.start - 8..r.end]);
            proposed.push(stored[i].clone());
        }
    }
    out.extend_from_slice(&raw[last.end..]);
    Ok((out, proposed))
}
/// Splice point records without re-encoding any retained point.
/// Do not remove unknown child bytes or redistribute manual texture/SLNG
/// semantics. Existing points and metadata remain byte-for-byte intact.
fn topology_patch(raw: &[u8], item: &GameItemEnum, topology: &Topology) -> Result<Vec<u8>> {
    let (stored, closed) = points(item)?;
    let ranges = point_ranges(
        raw,
        !matches!(
            item,
            GameItemEnum::Trigger(_) | GameItemEnum::Light(_) | GameItemEnum::Flasher(_)
        ),
    )?;
    if stored.len() != ranges.len()
        || stored.is_empty()
        || stored
            .iter()
            .any(|p| p.is_locked || !p.has_auto_texture || p.is_slingshot == Some(true))
    {
        bail!("Topology changes require unlocked auto-textured non-slingshot points");
    }
    let initial: Vec<Point> = stored.iter().map(|p| Point { x: p.x, y: p.y }).collect();
    geometry::validate_points(&initial, closed)?;
    let center = trigger_center(item, &initial)?;
    let mut proposed = stored.to_vec();
    let mut out = match topology {
        Topology::Insert {
            before_index,
            expected_count,
            point,
        } => {
            if *expected_count != stored.len()
                || *before_index > stored.len()
                || stored.len() >= 128
                || !(-1000.0..=10000.0).contains(&point.z)
                || (!matches!(item, GameItemEnum::Ramp(_)) && point.z != 0.0)
            {
                bail!("Invalid insertion index, expected count or Z");
            }
            let native = DragPoint {
                x: point.x,
                y: point.y,
                z: point.z,
                smooth: point.smooth,
                has_auto_texture: true,
                ..Default::default()
            };
            let mut record = encoded_point(&native)?;
            // Match the adjacent point's length convention. The child
            // payload and its terminating ENDB are generated by VPin.
            let neighbor = &ranges[(*before_index).min(ranges.len() - 1)];
            let old_size =
                u32::from_le_bytes(raw[neighbor.start - 8..neighbor.start - 4].try_into()?);
            if old_size != 4 {
                let size = u32::try_from(record.len() - 4)?;
                record[..4].copy_from_slice(&size.to_le_bytes());
            }
            let at = if *before_index == ranges.len() {
                ranges.last().context("Missing last point")?.end
            } else {
                ranges[*before_index].start - 8
            };
            proposed.insert(*before_index, native);
            let mut out = raw[..at].to_vec();
            out.extend(record);
            out.extend_from_slice(&raw[at..]);
            out
        }
        Topology::Delete {
            point_index,
            expected_count,
            expected,
        } => {
            if *expected_count != stored.len() {
                bail!("Stale point count");
            }
            let point = stored
                .get(*point_index)
                .context("Deletion index out of range")?;
            if !Value::read(point).same(*expected) {
                bail!("Stale deletion point");
            }
            let r = &ranges[*point_index];
            let canonical = encoded_point(point)?;
            if raw[r.clone()] != canonical[8..] {
                bail!("Deletion would discard noncanonical or unknown point records");
            }
            proposed.remove(*point_index);
            let mut out = raw[..r.start - 8].to_vec();
            out.extend_from_slice(&raw[r.end..]);
            out
        }
        Topology::Batch {
            expected_count,
            operations,
        } => {
            let (bytes, points) =
                batch_topology(raw, item, stored, &ranges, *expected_count, operations)?;
            proposed = points;
            bytes
        }
    };
    let coords: Vec<Point> = proposed.iter().map(|p| Point { x: p.x, y: p.y }).collect();
    geometry::validate_points(&coords, closed)?;
    if let Some(old) = center {
        out = item_patch::center(&out, old, mean(&coords)?)?;
    }
    let after = vpx::gameitem::read(&out)?;
    let (actual, _) = points(&after)?;
    trigger_center(&after, &coords)?;
    if after.name() != item.name()
        || after.type_name() != item.type_name()
        || after.is_locked() != Some(false)
        || actual != proposed.as_slice()
        || Some(actual.len()) != topology.final_count()
    {
        bail!("Topology typed readback mismatch");
    }
    Ok(out)
}
pub(crate) fn patch(raw: &[u8], p: &Plan) -> Result<Vec<u8>> {
    let item = vpx::gameitem::read(raw)?;
    if item.name() != p.item_name
        || item.type_name() != p.item_type
        || item.is_locked() != Some(false)
    {
        bail!("Object identity or lock mismatch");
    }
    if let Some(topology) = &p.topology {
        if !p.changes.is_empty() {
            bail!("Topology and coordinate edits must be separately reviewed");
        }
        return topology_patch(raw, &item, topology);
    }
    let (stored, closed) = points(&item)?;
    let ranges = point_ranges(
        raw,
        !matches!(
            &item,
            GameItemEnum::Trigger(_) | GameItemEnum::Light(_) | GameItemEnum::Flasher(_)
        ),
    )?;
    if ranges.len() != stored.len() || p.changes.is_empty() || p.changes.len() > 128 {
        bail!("Point count mismatch");
    }
    let mut out = raw.to_vec();
    let initial: Vec<Point> = stored.iter().map(|p| Point { x: p.x, y: p.y }).collect();
    let center = trigger_center(&item, &initial)?;
    let mut proposed: Vec<Value> = stored.iter().map(Value::read).collect();
    let mut seen = std::collections::HashSet::new();
    for c in &p.changes {
        if !seen.insert(c.point_index) {
            bail!("Duplicate point index");
        }
        let old = stored
            .get(c.point_index)
            .context("Point index out of range")?;
        if old.is_locked || !Value::read(old).same(c.expected) || c.expected.same(c.proposed) {
            bail!("Locked, stale or unchanged point");
        }
        if c.proposed.smooth && old.is_slingshot == Some(true) {
            bail!("Cannot smooth a slingshot point");
        }
        if !(-1000.0..=10000.0).contains(&c.proposed.z) {
            bail!("Point Z outside policy");
        }
        // Only ramps expose Z editing initially; other types keep stored Z.
        if !matches!(&item, GameItemEnum::Ramp(_))
            && c.expected.z.to_bits() != c.proposed.z.to_bits()
        {
            bail!("Z editing restricted to ramps");
        }
        let r = &ranges[c.point_index];
        let xy = |v: Value| [v.x.to_le_bytes(), v.y.to_le_bytes()].concat();
        let pos = payload(raw, r, b"VCEN")?;
        replace(&mut out, pos, &xy(c.expected), &xy(c.proposed))?;
        let pos = payload(raw, r, b"POSZ")?;
        replace(
            &mut out,
            pos,
            &c.expected.z.to_le_bytes(),
            &c.proposed.z.to_le_bytes(),
        )?;
        let pos = payload(raw, r, b"SMTH")?;
        replace(
            &mut out,
            pos,
            &u32::from(c.expected.smooth).to_le_bytes(),
            &u32::from(c.proposed.smooth).to_le_bytes(),
        )?;
        proposed[c.point_index] = c.proposed;
    }
    let proposed_points: Vec<Point> = proposed.iter().map(|v| Point { x: v.x, y: v.y }).collect();
    geometry::validate_points(&proposed_points, closed)?;
    if let Some(old) = center {
        out = item_patch::center(&out, old, mean(&proposed_points)?)?;
    }
    let after = vpx::gameitem::read(&out)?;
    trigger_center(&after, &proposed_points)?;
    let (readback, _) = points(&after)?;
    if after.name() != p.item_name
        || after.type_name() != p.item_type
        || after.is_locked() != Some(false)
        || readback.len() != proposed.len()
        || readback
            .iter()
            .zip(&proposed)
            .any(|(a, b)| !Value::read(a).same(*b))
    {
        bail!("Point typed readback mismatch");
    }
    Ok(out)
}
pub fn plan(path: &Path, relative: &str, e: &Edit) -> Result<Plan> {
    plan_inner(path, relative, e, None)
}
pub fn plan_topology(path: &Path, relative: &str, e: &TopologyEdit) -> Result<Plan> {
    plan_inner(
        path,
        relative,
        &Edit {
            expected_source_sha256: e.expected_source_sha256.clone(),
            index: e.index,
            expected_name: e.expected_name.clone(),
            changes: Vec::new(),
        },
        Some(&e.topology),
    )
}
fn plan_inner(path: &Path, relative: &str, e: &Edit, topology: Option<&Topology>) -> Result<Plan> {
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
    let item = items.get(e.index).context("Object index out of range")?;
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
    if e.changes.iter().any(|c| {
        !(d.left..=d.right).contains(&c.proposed.x) || !(d.top..=d.bottom).contains(&c.proposed.y)
    }) {
        bail!("Proposed point outside playfield bounds");
    }
    let raw = apply_property::read_item_at(path, e.index)?;
    let mut p = Plan {
        schema_version: 1,
        plan_id: String::new(),
        operation: if topology.is_some() {
            "preview_control_point_topology"
        } else {
            "preview_control_point_edit"
        }
        .into(),
        source_path: relative.into(),
        source,
        index: e.index,
        item_name: e.expected_name.clone(),
        item_type: item.type_name(),
        changes: e.changes.clone(),
        original_stream_sha256: change_plan::sha(&raw),
        proposed_stream_sha256: String::new(),
        proposed_stream_bytes: 0,
        apply_enabled: false,
        topology: topology.cloned(),
    };
    let changed = patch(&raw, &p)?;
    // Topology and center-coupled edits must leave the entire shape in bounds.
    let after = vpx::gameitem::read(&changed)?;
    if topology.is_some()
        || matches!(
            &after,
            GameItemEnum::Trigger(_) | GameItemEnum::Light(_) | GameItemEnum::Flasher(_)
        )
    {
        let (points, _) = points(&after)?;
        if points
            .iter()
            .any(|q| !(d.left..=d.right).contains(&q.x) || !(d.top..=d.bottom).contains(&q.y))
        {
            bail!("Proposed geometry outside playfield bounds");
        }
    }
    p.proposed_stream_sha256 = change_plan::sha(&changed);
    p.proposed_stream_bytes = changed.len();
    let mut bytes = b"vpx-mcp-control-point-edit-v1\0".to_vec();
    bytes.extend(serde_json::to_vec(&p)?);
    p.plan_id = change_plan::sha(&bytes);
    if change_plan::fingerprint(path)? != p.source {
        bail!("Source changed during planning");
    }
    Ok(p)
}
pub(crate) fn rebase(path: &Path, relative: &str, hash: String, p: &Plan) -> Result<Plan> {
    plan_inner(
        path,
        relative,
        &Edit {
            expected_source_sha256: hash,
            index: p.index,
            expected_name: p.item_name.clone(),
            changes: p.changes.clone(),
        },
        p.topology.as_ref(),
    )
}
pub fn validate_plan(path: &Path, relative: &str, p: &Plan) -> Result<PlanValidation> {
    let rebuilt = rebase(path, relative, p.source.sha256.clone(), p)?;
    if serde_json::to_vec(&rebuilt)? != serde_json::to_vec(p)? {
        bail!("Point manifest differs from recomputed preview");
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
    let (stored, _) = points(&item)?;
    Ok(raw.len() == p.proposed_stream_bytes
        && change_plan::sha(&raw) == p.proposed_stream_sha256
        && item.name() == p.item_name
        && item.type_name() == p.item_type
        && p.changes.iter().all(|c| {
            stored
                .get(c.point_index)
                .is_some_and(|v| Value::read(v).same(c.proposed))
        })
        && p.topology
            .as_ref()
            .is_none_or(|t| t.final_count() == Some(stored.len())))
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
        bail!("Unexpected control-point edit side effects");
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
        serde_json::json!({"schema_version":1,"operation":if p.topology.is_some(){"control_point_topology"}else{"control_point_edit"},"plan_id":p.plan_id,
        "output_name":name,"source":p.source,"output":output,"index":p.index,"item_name":p.item_name,
        "changes":p.changes,"topology":p.topology,
        "unchanged_other_streams":streams.len(),"gamedata_unchanged":true,"source_unchanged":true,
        "mac_verified":true,"runtime_tested":false}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn flasher_create_edit_duplicate_and_tail_remove() -> Result<()> {
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let before = change_plan::fingerprint(&path)?;
        let shape = geometry::Shape::Flasher {
            points: vec![
                Point { x: 100.0, y: 100.0 },
                Point { x: 200.0, y: 100.0 },
                Point { x: 200.0, y: 200.0 },
                Point { x: 100.0, y: 200.0 },
            ],
            height: 75.0,
            alpha: 80,
            visible: true,
            smooth: false,
        };
        let p = item_create::plan_geometry(
            &path,
            "source.vpx",
            &geometry::Edit {
                expected_source_sha256: before.sha256.clone(),
                name: "Glow".into(),
                geometry: shape.clone(),
            },
        )?;
        crate::apply_item::apply(src.path(), out.path(), "created.vpx", &p, |_| Ok(()))?;
        let created = out.path().join("created.vpx");
        let fp = change_plan::fingerprint(&created)?;
        let raw = apply_property::read_item_at(&created, 0)?;
        assert!(shape.matches(&vpx::gameitem::read(&raw)?, "Glow"));
        let e = Edit {
            expected_source_sha256: fp.sha256.clone(),
            index: 0,
            expected_name: "Glow".into(),
            changes: vec![Change {
                point_index: 0,
                expected: Value {
                    x: 100.0,
                    y: 100.0,
                    z: 0.0,
                    smooth: false,
                },
                proposed: Value {
                    x: 110.0,
                    y: 100.0,
                    z: 0.0,
                    smooth: false,
                },
            }],
        };
        let q = plan(&created, "created.vpx", &e)?;
        let changed = patch(&raw, &q)?;
        let GameItemEnum::Flasher(v) = vpx::gameitem::read(&changed)? else {
            bail!("Wrong flasher type")
        };
        assert_eq!(v.height, 75.0);
        assert_eq!(v.alpha, 80);
        assert_eq!(v.drag_points[0].x, 110.0);
        let clone = item_create::plan_duplicate(
            &created,
            "created.vpx",
            &item_create::DuplicateEdit {
                expected_source_sha256: fp.sha256.clone(),
                index: 0,
                expected_name: "Glow".into(),
                name: "GlowCopy".into(),
                x: 300.0,
                y: 400.0,
            },
        )?;
        let (_, _, bytes) = item_create::generate_for_plan(&created, &clone)?;
        let renamed = item_patch::wide_string(&bytes, b"NAME", "GlowCopy", "Glow")?;
        assert_eq!(
            translate(&renamed, 100.0, 100.0, (0.0, 1000.0, 0.0, 2000.0))?,
            raw
        );
        let removal = crate::item_remove::plan(
            &created,
            "created.vpx",
            &crate::item_remove::Edit {
                expected_source_sha256: fp.sha256,
                index: 0,
                expected_name: "Glow".into(),
            },
        )?;
        let removed = tempfile::tempdir()?;
        crate::item_remove::apply(out.path(), removed.path(), "removed.vpx", &removal, |_| {
            Ok(())
        })?;
        assert!(crate::item_remove::matches_plan(
            &removed.path().join("removed.vpx"),
            &removal
        )?);
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }
    #[test]
    fn multi_point_topology_validates_final_polygon_and_preserves_retained_records() -> Result<()> {
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut t = vpx::read(&path)?;
        let shape = geometry::Shape::Wall {
            points: vec![
                Point { x: 100.0, y: 100.0 },
                Point { x: 200.0, y: 100.0 },
                Point { x: 200.0, y: 200.0 },
            ],
            height_bottom: 0.0,
            height_top: 50.0,
            collidable: true,
        };
        t.add_game_item(shape.item("Triangle"));
        vpx::write(&path, &t)?;
        let before = change_plan::fingerprint(&path)?;
        let old = Value {
            x: 200.0,
            y: 100.0,
            z: 0.0,
            smooth: false,
        };
        let new = Value {
            x: 250.0,
            y: 100.0,
            z: 0.0,
            smooth: false,
        };
        let e = TopologyEdit {
            expected_source_sha256: before.sha256.clone(),
            index: 0,
            expected_name: "Triangle".into(),
            topology: Topology::Batch {
                expected_count: 3,
                operations: vec![
                    TopologyOperation::Delete {
                        point_index: 1,
                        expected: old,
                    },
                    TopologyOperation::Insert {
                        before_index: 1,
                        point: new,
                    },
                ],
            },
        };
        let raw = apply_property::read_item_at(&path, 0)?;
        let p = plan_topology(&path, "source.vpx", &e)?;
        let updated = patch(&raw, &p)?;
        let r1 = point_ranges(&raw, true)?;
        let r2 = point_ranges(&updated, true)?;
        for i in [0, 2] {
            assert_eq!(
                raw[r1[i].start - 8..r1[i].end],
                updated[r2[i].start - 8..r2[i].end]
            );
        }
        let reverse = Topology::Batch {
            expected_count: 3,
            operations: vec![
                TopologyOperation::Delete {
                    point_index: 1,
                    expected: new,
                },
                TopologyOperation::Insert {
                    before_index: 1,
                    point: old,
                },
            ],
        };
        let mut q = p.clone();
        q.topology = Some(reverse);
        assert_eq!(patch(&updated, &q)?, raw);
        let mut bad = e.clone();
        bad.topology = Topology::Batch {
            expected_count: 3,
            operations: vec![
                TopologyOperation::Delete {
                    point_index: 1,
                    expected: old,
                },
                TopologyOperation::Delete {
                    point_index: 1,
                    expected: old,
                },
            ],
        };
        assert!(plan_topology(&path, "source.vpx", &bad).is_err());
        apply(src.path(), out.path(), "edited.vpx", &p, |_| Ok(()))?;
        assert!(matches_plan(&out.path().join("edited.vpx"), &p)?);
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }
    #[test]
    fn shaped_light_edits_preserve_center_and_clone_translates_offset() -> Result<()> {
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut t = vpx::read(&path)?;
        let mut l = vpx::gameitem::light::Light::default();
        l.name = "ShapedLight".into();
        l.center.x = 125.0;
        l.center.y = 140.0;
        l.is_backglass = false;
        l.drag_points = [
            (100.0, 100.0),
            (200.0, 100.0),
            (200.0, 200.0),
            (100.0, 200.0),
        ]
        .into_iter()
        .map(|(x, y)| DragPoint {
            x,
            y,
            z: 0.0,
            smooth: false,
            has_auto_texture: true,
            ..Default::default()
        })
        .collect();
        t.add_game_item(GameItemEnum::Light(l));
        vpx::write(&path, &t)?;
        let before = change_plan::fingerprint(&path)?;
        let raw = apply_property::read_item_at(&path, 0)?;
        let e = Edit {
            expected_source_sha256: before.sha256.clone(),
            index: 0,
            expected_name: "ShapedLight".into(),
            changes: vec![Change {
                point_index: 0,
                expected: Value {
                    x: 100.0,
                    y: 100.0,
                    z: 0.0,
                    smooth: false,
                },
                proposed: Value {
                    x: 110.0,
                    y: 100.0,
                    z: 0.0,
                    smooth: true,
                },
            }],
        };
        let p = plan(&path, "source.vpx", &e)?;
        let changed = patch(&raw, &p)?;
        let GameItemEnum::Light(v) = vpx::gameitem::read(&changed)? else {
            bail!("Unexpected item type");
        };
        assert_eq!((v.center.x, v.center.y), (125.0, 140.0));
        let mut reverse = p.clone();
        let c = &mut reverse.changes[0];
        std::mem::swap(&mut c.expected, &mut c.proposed);
        assert_eq!(patch(&changed, &reverse)?, raw);
        apply(src.path(), out.path(), "edited.vpx", &p, |_| Ok(()))?;
        assert!(matches_plan(&out.path().join("edited.vpx"), &p)?);
        let duplicate = item_create::plan_duplicate(
            &path,
            "source.vpx",
            &item_create::DuplicateEdit {
                expected_source_sha256: before.sha256.clone(),
                index: 0,
                expected_name: "ShapedLight".into(),
                name: "CloneLight".into(),
                x: 325.0,
                y: 440.0,
            },
        )?;
        let (_, _, cloned) = item_create::generate_for_plan(&path, &duplicate)?;
        let GameItemEnum::Light(v) = vpx::gameitem::read(&cloned)? else {
            bail!("Unexpected clone type");
        };
        assert_eq!((v.center.x, v.center.y), (325.0, 440.0));
        assert_eq!((v.drag_points[0].x, v.drag_points[0].y), (300.0, 400.0));
        let renamed = item_patch::wide_string(&cloned, b"NAME", "CloneLight", "ShapedLight")?;
        assert_eq!(
            translate(&renamed, 125.0, 140.0, (0.0, 1000.0, 0.0, 2000.0))?,
            raw
        );
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }
    #[test]
    fn insertion_deletion_roundtrip_and_topology_refusal() -> Result<()> {
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let next = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut t = vpx::read(&path)?;
        let shape = geometry::Shape::Wall {
            points: vec![
                Point { x: 100.0, y: 100.0 },
                Point { x: 200.0, y: 100.0 },
                Point { x: 200.0, y: 200.0 },
                Point { x: 100.0, y: 200.0 },
            ],
            height_bottom: 0.0,
            height_top: 50.0,
            collidable: true,
        };
        t.add_game_item(shape.item("WallOne"));
        vpx::write(&path, &t)?;
        let before = change_plan::fingerprint(&path)?;
        let value = Value {
            x: 150.0,
            y: 100.0,
            z: 0.0,
            smooth: false,
        };
        let e = TopologyEdit {
            expected_source_sha256: before.sha256.clone(),
            index: 0,
            expected_name: "WallOne".into(),
            topology: Topology::Insert {
                before_index: 1,
                expected_count: 4,
                point: value,
            },
        };
        let p = plan_topology(&path, "source.vpx", &e)?;
        apply(src.path(), out.path(), "inserted.vpx", &p, |_| Ok(()))?;
        let inserted = out.path().join("inserted.vpx");
        assert!(matches_plan(&inserted, &p)?);
        let fp = change_plan::fingerprint(&inserted)?;
        let mut delete = TopologyEdit {
            expected_source_sha256: fp.sha256,
            index: 0,
            expected_name: "WallOne".into(),
            topology: Topology::Delete {
                point_index: 1,
                expected_count: 4,
                expected: value,
            },
        };
        assert!(plan_topology(&inserted, "inserted.vpx", &delete).is_err());
        delete.topology = Topology::Delete {
            point_index: 1,
            expected_count: 5,
            expected: value,
        };
        let q = plan_topology(&inserted, "inserted.vpx", &delete)?;
        apply(out.path(), next.path(), "removed.vpx", &q, |_| Ok(()))?;
        assert_eq!(
            apply_property::read_item_at(&path, 0)?,
            apply_property::read_item_at(&next.path().join("removed.vpx"), 0)?
        );
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }
    #[test]
    fn trigger_edit_and_translation_keep_center_coupled() -> Result<()> {
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut t = vpx::read(&path)?;
        let shape = geometry::Shape::Trigger {
            points: vec![
                Point { x: 100.0, y: 100.0 },
                Point { x: 200.0, y: 100.0 },
                Point { x: 200.0, y: 200.0 },
                Point { x: 100.0, y: 200.0 },
            ],
            hit_height: 50.0,
            enabled: true,
        };
        t.add_game_item(shape.item("TriggerOne"));
        vpx::write(&path, &t)?;
        let before = change_plan::fingerprint(&path)?;
        let e = Edit {
            expected_source_sha256: before.sha256.clone(),
            index: 0,
            expected_name: "TriggerOne".into(),
            changes: vec![Change {
                point_index: 0,
                expected: Value {
                    x: 100.0,
                    y: 100.0,
                    z: 0.0,
                    smooth: false,
                },
                proposed: Value {
                    x: 120.0,
                    y: 100.0,
                    z: 0.0,
                    smooth: false,
                },
            }],
        };
        let raw = apply_property::read_item_at(&path, 0)?;
        let p = plan(&path, "source.vpx", &e)?;
        let changed = patch(&raw, &p)?;
        let GameItemEnum::Trigger(v) = vpx::gameitem::read(&changed)? else {
            bail!("Unexpected type")
        };
        assert_eq!((v.center.x, v.center.y), (155.0, 150.0));
        let mut reverse = p.clone();
        let c = &mut reverse.changes[0];
        std::mem::swap(&mut c.expected, &mut c.proposed);
        assert_eq!(patch(&changed, &reverse)?, raw);
        apply(src.path(), out.path(), "edited.vpx", &p, |_| Ok(()))?;
        assert!(matches_plan(&out.path().join("edited.vpx"), &p)?);
        let dup = item_create::plan_duplicate(
            &path,
            "source.vpx",
            &item_create::DuplicateEdit {
                expected_source_sha256: before.sha256.clone(),
                index: 0,
                expected_name: "TriggerOne".into(),
                name: "TriggerClone".into(),
                x: 350.0,
                y: 450.0,
            },
        )?;
        let (_, _, cloned) = item_create::generate_for_plan(&path, &dup)?;
        let GameItemEnum::Trigger(v) = vpx::gameitem::read(&cloned)? else {
            bail!("Unexpected clone type")
        };
        assert_eq!((v.center.x, v.center.y), (350.0, 450.0));
        assert_eq!((v.drag_points[0].x, v.drag_points[0].y), (300.0, 400.0));
        let restored = item_patch::wide_string(&cloned, b"NAME", "TriggerClone", "TriggerOne")?;
        assert_eq!(
            translate(&restored, 150.0, 150.0, (0.0, 1000.0, 0.0, 2000.0))?,
            raw
        );
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }
    #[test]
    fn point_edit_preserves_other_bytes_and_refuses_invalid_polygon() -> Result<()> {
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut t = vpx::read(&path)?;
        let shape = geometry::Shape::Wall {
            points: vec![
                Point { x: 100.0, y: 100.0 },
                Point { x: 200.0, y: 100.0 },
                Point { x: 200.0, y: 200.0 },
                Point { x: 100.0, y: 200.0 },
            ],
            height_bottom: 0.0,
            height_top: 50.0,
            collidable: true,
        };
        t.add_game_item(shape.item("WallOne"));
        vpx::write(&path, &t)?;
        let before = change_plan::fingerprint(&path)?;
        let mut e = Edit {
            expected_source_sha256: before.sha256.clone(),
            index: 0,
            expected_name: "WallOne".into(),
            changes: vec![Change {
                point_index: 0,
                expected: Value {
                    x: 100.0,
                    y: 100.0,
                    z: 0.0,
                    smooth: false,
                },
                proposed: Value {
                    x: 110.0,
                    y: 100.0,
                    z: 0.0,
                    smooth: true,
                },
            }],
        };
        let raw = apply_property::read_item_at(&path, 0)?;
        let p = plan(&path, "source.vpx", &e)?;
        let changed = patch(&raw, &p)?;
        let mut reverse = p.clone();
        let c = &mut reverse.changes[0];
        std::mem::swap(&mut c.expected, &mut c.proposed);
        assert_eq!(patch(&changed, &reverse)?, raw);
        apply(src.path(), out.path(), "edited.vpx", &p, |_| Ok(()))?;
        assert!(matches_plan(&out.path().join("edited.vpx"), &p)?);
        e.changes[0].proposed.x = 200.0;
        assert!(plan(&path, "source.vpx", &e).is_err());
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }
}
