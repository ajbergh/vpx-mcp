use std::{
    collections::{BTreeMap, BTreeSet},
    io::Cursor,
    path::Path,
};

use anyhow::{Context, Result, bail, ensure};
use image::{ImageFormat, ImageReader, Limits};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use vpin::vpx::{self, VPX, gameitem::GameItemEnum};

use crate::{change_plan::sha, strip};

const MAX_INPUT: u64 = 2 * 1024 * 1024;
const MAX_CANDIDATE: u64 = 128 * 1024 * 1024;
const GEOMETRY_TOLERANCE_VPU: f64 = 0.25;
const MIN_MASK_IOU: f64 = 0.98;

#[derive(Deserialize)]
struct Registration {
    schema_version: u32,
    coordinates: Coordinates,
    raster: Raster,
    landmarks: BTreeMap<String, [f64; 2]>,
    inserts: BTreeMap<String, Insert>,
    gi_zones: BTreeMap<String, Zone>,
}

#[derive(Deserialize)]
struct Coordinates {
    units: String,
    axes: String,
    origin: [f64; 2],
    bounds: [f64; 4],
}

#[derive(Deserialize)]
struct Raster {
    width: u32,
    height: u32,
}

#[derive(Deserialize)]
struct Insert {
    #[serde(flatten)]
    circle: Circle,
    state_group: String,
}

#[derive(Deserialize)]
struct Zone {
    centers: Vec<[f64; 2]>,
    radius: f64,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
struct Circle {
    center: [f64; 2],
    radius: f64,
}

impl Circle {
    fn valid(self) -> bool {
        self.center.iter().all(|value| value.is_finite())
            && self.radius.is_finite()
            && self.radius > 0.0
    }
}

#[derive(Serialize)]
pub(crate) struct VisualReport {
    pub(crate) schema_version: u32,
    pub(crate) evidence: &'static str,
    mask_method: &'static str,
    pub(crate) status: &'static str,
    pub(crate) candidate_sha256: String,
    pub(crate) registration_sha256: String,
    pub(crate) geometry_sha256: String,
    pub(crate) texture_sha256: String,
    pub(crate) candidate_texture_sha256: Option<String>,
    pub(crate) bake_input_sha256: String,
    pub(crate) issues: Vec<Issue>,
    pub(crate) landmarks: BTreeMap<String, LandmarkReport>,
    pub(crate) inserts: BTreeMap<String, AreaReport>,
    pub(crate) gi_zones: BTreeMap<String, AreaReport>,
}

#[derive(Serialize)]
pub(crate) struct LandmarkReport {
    expected: [f64; 2],
    observed: Option<[f64; 2]>,
    delta_vpu: Option<f64>,
    issue: Option<Issue>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Issue {
    PlayfieldBoundsMismatch,
    MissingLandmark,
    ShiftedLandmark,
    MissingInsert,
    ShiftedInsert,
    InsertRadiusMismatch,
    MissingGiZone,
    ShiftedGiLight,
    GiRadiusMismatch,
    StateGroupMismatch,
    InvalidLightGeometry,
    MaskMismatch,
}

#[derive(Serialize)]
pub(crate) struct AreaReport {
    pub(crate) state_group: String,
    expected_members: BTreeSet<String>,
    observed_members: BTreeSet<String>,
    observed_lights: BTreeMap<String, Circle>,
    reference_mask_sha256: String,
    pub(crate) iou: f64,
    intersection_pixels: usize,
    union_pixels: usize,
    pub(crate) issues: Vec<Issue>,
}

pub(crate) fn check(registration: &Path, candidate: &Path) -> Result<VisualReport> {
    let registration_bytes = read_bounded(registration, MAX_INPUT)?;
    let reference: Registration =
        serde_json::from_slice(&registration_bytes).context("Cannot parse visual registration")?;
    reference.validate()?;
    let directory = registration
        .parent()
        .context("Missing visual reference directory")?;
    let candidate_bytes = read_bounded(candidate, MAX_CANDIDATE)?;
    let table = vpx::from_bytes(&candidate_bytes).context("Cannot read visual candidate VPX")?;
    let candidate_sha256 = sha(&candidate_bytes);
    drop(candidate_bytes);
    assess(
        &reference,
        directory,
        &table,
        candidate_sha256,
        sha(&registration_bytes),
    )
}

impl Registration {
    fn validate(&self) -> Result<()> {
        let coords = &self.coordinates;
        let [left, top, right, bottom] = coords.bounds;
        ensure!(
            self.schema_version == 1
                && coords.units == "vpu"
                && coords.axes == "x-right/y-down"
                && coords.origin == [left, top]
                && coords.bounds.iter().all(|value| value.is_finite())
                && (0.0..=100_000.0).contains(&(right - left))
                && (0.0..=100_000.0).contains(&(bottom - top))
                && left < right
                && top < bottom,
            "Unsupported visual registration coordinates"
        );
        ensure!(
            (1..=1024).contains(&self.raster.width) && (1..=1024).contains(&self.raster.height),
            "Visual registration raster must be between 1 and 1024 pixels per axis"
        );
        ensure!(
            !self.inserts.is_empty()
                && self.inserts.len() <= 32
                && !self.gi_zones.is_empty()
                && self.gi_zones.len() <= 8,
            "Visual registration must declare 1–32 inserts and 1–8 GI zones"
        );
        ensure!(
            !self.landmarks.is_empty()
                && self.landmarks.len() <= 64
                && self.landmarks.iter().all(|(name, position)| {
                    let valid = match name.split_once('.') {
                        Some((object, endpoint)) => {
                            valid_name(object) && matches!(endpoint, "start" | "end")
                        }
                        None => valid_name(name),
                    };
                    valid && position.iter().all(|value| value.is_finite())
                }),
            "Invalid visual registration landmarks"
        );
        for (name, insert) in &self.inserts {
            ensure!(
                valid_name(name) && valid_name(&insert.state_group) && insert.circle.valid(),
                "Invalid visual registration for insert {name}"
            );
        }
        for (name, zone) in &self.gi_zones {
            ensure!(
                valid_name(name)
                    && (1..=32).contains(&zone.centers.len())
                    && zone.centers.iter().all(|&center| Circle {
                        center,
                        radius: zone.radius
                    }
                    .valid()),
                "Invalid visual registration for GI zone {name}"
            );
        }
        Ok(())
    }

    fn project(&self, circles: impl IntoIterator<Item = Circle>) -> Vec<u8> {
        let [left, top, right, bottom] = self.coordinates.bounds;
        let width = self.raster.width as usize;
        let height = self.raster.height as usize;
        let dx = (right - left) / width as f64;
        let dy = (bottom - top) / height as f64;
        let mut pixels = vec![0; width * height];
        for Circle {
            center: [x, y],
            radius,
        } in circles
        {
            let x0 = (((x - radius - left) / dx).floor() as usize).min(width);
            let x1 = (((x + radius - left) / dx).ceil() as usize).min(width);
            let y0 = (((y - radius - top) / dy).floor() as usize).min(height);
            let y1 = (((y + radius - top) / dy).ceil() as usize).min(height);
            for j in y0..y1 {
                let y_delta = top + (j as f64 + 0.5) * dy - y;
                for i in x0..x1 {
                    let x_delta = left + (i as f64 + 0.5) * dx - x;
                    if x_delta * x_delta + y_delta * y_delta <= radius * radius {
                        pixels[j * width + i] = 255;
                    }
                }
            }
        }
        pixels
    }

    fn read_mask(&self, directory: &Path, name: &str) -> Result<(Vec<u8>, String)> {
        let path = directory.join(format!("{name}-mask.png"));
        let bytes = read_bounded(&path, MAX_INPUT)?;
        let mut reader = ImageReader::with_format(Cursor::new(&bytes), ImageFormat::Png);
        let mut limits = Limits::default();
        limits.max_image_width = Some(self.raster.width);
        limits.max_image_height = Some(self.raster.height);
        limits.max_alloc = Some(8 * 1024 * 1024);
        reader.limits(limits);
        let image = reader
            .decode()
            .with_context(|| format!("Cannot decode {}", path.display()))?;
        let gray = image
            .as_luma8()
            .with_context(|| format!("{name} mask must be 8-bit grayscale"))?;
        ensure!(
            gray.dimensions() == (self.raster.width, self.raster.height)
                && gray.as_raw().iter().all(|value| matches!(value, 0 | 255)),
            "{name} mask must match the registered raster and contain binary pixels"
        );
        Ok((gray.as_raw().clone(), sha(&bytes)))
    }
}

fn assess(
    reference: &Registration,
    directory: &Path,
    table: &VPX,
    candidate_sha256: String,
    registration_sha256: String,
) -> Result<VisualReport> {
    let mut lights = BTreeMap::new();
    for item in &table.gameitems {
        if let GameItemEnum::Light(light) = item {
            ensure!(
                lights
                    .insert(light.name.to_ascii_lowercase(), light)
                    .is_none(),
                "Ambiguous visual candidate light {}",
                light.name
            );
        }
    }
    let mut groups = BTreeMap::new();
    for collection in &table.collections {
        let name = collection.name.to_ascii_lowercase();
        if name.starts_with("state_") {
            ensure!(
                groups.insert(name, collection.items.as_slice()).is_none(),
                "Ambiguous visual candidate collection {}",
                collection.name
            );
        }
    }

    let mut inserts = BTreeMap::new();
    for (name, insert) in &reference.inserts {
        let expected_mask = reference.project([insert.circle]);
        let mask_sha256 = sha(&expected_mask);
        let native = strip::native_name(name);
        let mut area = measure(
            reference,
            &lights,
            &groups,
            &insert.state_group,
            &[(native.clone(), insert.circle)],
            (expected_mask, mask_sha256),
            false,
        )?;
        if !lights.contains_key(&native.to_ascii_lowercase()) {
            area.issues.push(Issue::MissingInsert);
        }
        inserts.insert(name.clone(), area);
    }

    let mut gi_zones = BTreeMap::new();
    for (name, zone) in &reference.gi_zones {
        let (expected_mask, mask_sha256) = reference.read_mask(directory, name)?;
        let expected: Vec<_> = strip::gi_group_names(name, zone.centers.len() as u32)
            .into_iter()
            .zip(zone.centers.iter().map(|&center| Circle {
                center,
                radius: zone.radius,
            }))
            .collect();
        gi_zones.insert(
            name.clone(),
            measure(
                reference,
                &lights,
                &groups,
                name,
                &expected,
                (expected_mask, mask_sha256),
                true,
            )?,
        );
    }

    let mut landmarks = BTreeMap::new();
    for (name, expected) in &reference.landmarks {
        let observed = observe_landmark(table, name)?;
        let delta_vpu = observed.map(|[x, y]| (x - expected[0]).hypot(y - expected[1]));
        let issue = match (observed, delta_vpu) {
            (None, _) => Some(Issue::MissingLandmark),
            (Some(_), Some(delta)) if delta > GEOMETRY_TOLERANCE_VPU => {
                Some(Issue::ShiftedLandmark)
            }
            _ => None,
        };
        landmarks.insert(
            name.clone(),
            LandmarkReport {
                expected: *expected,
                observed,
                delta_vpu,
                issue,
            },
        );
    }
    let data = &table.gamedata;
    let actual_bounds = [data.left, data.top, data.right, data.bottom].map(f64::from);
    let mut issues: Vec<Issue> = landmarks
        .values()
        .filter_map(|report| report.issue)
        .collect();
    if actual_bounds
        .iter()
        .zip(reference.coordinates.bounds)
        .any(|(actual, expected)| {
            !actual.is_finite() || (actual - expected).abs() > GEOMETRY_TOLERANCE_VPU
        })
    {
        issues.push(Issue::PlayfieldBoundsMismatch);
    }
    let passed = issues.is_empty()
        && inserts
            .values()
            .chain(gi_zones.values())
            .all(|area| area.issues.is_empty());

    let geometry_sha256 = geometry_digest(table, actual_bounds)?;
    let texture_sha256 = sha(&read_bounded(&directory.join("playfield.png"), MAX_INPUT)?);
    let candidate_texture_sha256 = playfield_texture_digest(table)?;
    let mask_digests: Vec<_> = inserts
        .values()
        .chain(gi_zones.values())
        .map(|area| &area.reference_mask_sha256)
        .collect();
    let bake_input_sha256 = sha(&serde_json::to_vec(&(
        "studio_synthetic_visual_v1",
        &geometry_sha256,
        &texture_sha256,
        &candidate_texture_sha256,
        &registration_sha256,
        mask_digests,
    ))?);
    Ok(VisualReport {
        schema_version: 1,
        evidence: "synthetic",
        mask_method: "projected_light_falloff_discs",
        status: if passed { "pass" } else { "fail" },
        candidate_sha256,
        registration_sha256,
        geometry_sha256,
        texture_sha256,
        candidate_texture_sha256,
        bake_input_sha256,
        issues,
        landmarks,
        inserts,
        gi_zones,
    })
}

fn measure(
    reference: &Registration,
    lights: &BTreeMap<String, &vpx::gameitem::light::Light>,
    groups: &BTreeMap<String, &[String]>,
    state_group: &str,
    expected: &[(String, Circle)],
    (expected_mask, reference_mask_sha256): (Vec<u8>, String),
    is_gi: bool,
) -> Result<AreaReport> {
    let collection = format!("state_{}", state_group.to_ascii_lowercase());
    let members = groups.get(&collection).copied().unwrap_or_default();
    let members_set: BTreeSet<_> = members
        .iter()
        .map(|name| name.to_ascii_lowercase())
        .collect();
    let expected_set: BTreeSet<_> = expected
        .iter()
        .map(|(name, _)| name.to_ascii_lowercase())
        .collect();
    let observed_members = if is_gi {
        members_set.clone()
    } else {
        members_set.intersection(&expected_set).cloned().collect()
    };
    let expected_group = if is_gi {
        expected_set.clone()
    } else {
        reference
            .inserts
            .iter()
            .filter(|(_, insert)| insert.state_group.eq_ignore_ascii_case(state_group))
            .map(|(name, _)| strip::native_name(name).to_ascii_lowercase())
            .collect()
    };
    ensure!(
        observed_members.len() <= 32,
        "Too many members in synthetic visual group {state_group}"
    );
    let mut issues = Vec::new();
    if is_gi
        && observed_members
            .iter()
            .all(|name| !lights.contains_key(name))
    {
        issues.push(Issue::MissingGiZone);
    }
    let wrong_group = groups.iter().any(|(name, items)| {
        name != &collection
            && items
                .iter()
                .any(|item| expected_set.contains(&item.to_ascii_lowercase()))
    });
    if members_set != expected_group
        || members_set.len() != members.len()
        || observed_members
            .iter()
            .any(|name| !lights.contains_key(name))
        || wrong_group
    {
        issues.push(Issue::StateGroupMismatch);
    }
    let names = expected_set.union(&observed_members);
    let mut observed_lights = BTreeMap::new();
    let mut projected = Vec::new();
    let mut invalid_geometry = false;
    for name in names {
        if let Some(light) = lights.get(name) {
            let circle = Circle {
                center: [f64::from(light.center.x), f64::from(light.center.y)],
                radius: f64::from(light.falloff_radius),
            };
            if circle.valid() {
                observed_lights.insert(name.clone(), circle);
                if light.visible != Some(false) && (!is_gi || observed_members.contains(name)) {
                    projected.push(circle);
                }
            } else {
                invalid_geometry = true;
            }
        }
    }
    if invalid_geometry {
        issues.push(Issue::InvalidLightGeometry);
    }
    if expected.iter().any(|(name, wanted)| {
        observed_lights
            .get(&name.to_ascii_lowercase())
            .is_some_and(|actual| {
                let [dx, dy] = [
                    actual.center[0] - wanted.center[0],
                    actual.center[1] - wanted.center[1],
                ];
                dx.hypot(dy) > GEOMETRY_TOLERANCE_VPU
            })
    }) {
        issues.push(if is_gi {
            Issue::ShiftedGiLight
        } else {
            Issue::ShiftedInsert
        });
    }
    if expected.iter().any(|(name, wanted)| {
        observed_lights
            .get(&name.to_ascii_lowercase())
            .is_some_and(|actual| (actual.radius - wanted.radius).abs() > GEOMETRY_TOLERANCE_VPU)
    }) {
        issues.push(if is_gi {
            Issue::GiRadiusMismatch
        } else {
            Issue::InsertRadiusMismatch
        });
    }
    ensure!(
        expected_mask.contains(&255),
        "Empty visual reference mask for {state_group}"
    );
    let actual_mask = reference.project(projected);
    let mut intersection_pixels = 0;
    let mut union_pixels = 0;
    for (expected, actual) in expected_mask.into_iter().zip(actual_mask) {
        intersection_pixels += usize::from(expected != 0 && actual != 0);
        union_pixels += usize::from(expected != 0 || actual != 0);
    }
    let iou = intersection_pixels as f64 / union_pixels as f64;
    if iou < MIN_MASK_IOU {
        issues.push(Issue::MaskMismatch);
    }
    Ok(AreaReport {
        state_group: state_group.to_owned(),
        expected_members: expected_set,
        observed_members,
        observed_lights,
        reference_mask_sha256,
        iou,
        intersection_pixels,
        union_pixels,
        issues,
    })
}

fn observe_landmark(table: &VPX, name: &str) -> Result<Option<[f64; 2]>> {
    let (object, endpoint) = match name.split_once('.') {
        Some((object, endpoint)) => (object, Some(endpoint)),
        None => (name, None),
    };
    let mut observed = None;
    for item in &table.gameitems {
        match (endpoint, item) {
            (None, GameItemEnum::Flipper(flipper)) if flipper.name.eq_ignore_ascii_case(object) => {
                ensure!(
                    observed.is_none(),
                    "Ambiguous visual landmark object {object}"
                );
                observed = Some([f64::from(flipper.center.x), f64::from(flipper.center.y)]);
            }
            (Some(endpoint), GameItemEnum::Ramp(ramp))
                if ramp.name.eq_ignore_ascii_case(object) =>
            {
                ensure!(
                    observed.is_none(),
                    "Ambiguous visual landmark object {object}"
                );
                let point = match endpoint {
                    "start" => ramp.drag_points.first(),
                    "end" => ramp.drag_points.last(),
                    _ => None,
                };
                if let Some(point) = point {
                    observed = Some([f64::from(point.x), f64::from(point.y)]);
                }
            }
            _ => {}
        }
    }
    Ok(observed)
}

fn geometry_digest(table: &VPX, bounds: [f64; 4]) -> Result<String> {
    let groups: BTreeMap<_, _> = table
        .collections
        .iter()
        .map(|collection| (&collection.name, &collection.items))
        .collect();
    let data = &table.gamedata;
    let reference = (
        bounds,
        data.glass_top_height,
        data.glass_bottom_height,
        &table.gameitems,
        groups,
    );
    let mut hasher = Sha256::new();
    serde_json::to_writer(&mut hasher, &reference)?;
    Ok(format!("{:x}", hasher.finalize()))
}

fn playfield_texture_digest(table: &VPX) -> Result<Option<String>> {
    let name = &table.gamedata.image;
    if name.is_empty() {
        return Ok(None);
    }
    let mut images = table
        .images
        .iter()
        .filter(|image| image.name.eq_ignore_ascii_case(name));
    let image = images
        .next()
        .context("Candidate is missing its referenced playfield texture")?;
    ensure!(
        images.next().is_none(),
        "Candidate playfield texture name is ambiguous"
    );
    let bytes = if let Some(encoded) = &image.jpeg {
        &encoded.data
    } else if let Some(bitmap) = &image.bits {
        &bitmap.lzw_compressed_data
    } else if image.link == Some(1) {
        table
            .info
            .screenshot
            .as_ref()
            .context("Candidate playfield texture links a missing screenshot")?
    } else {
        bail!("Candidate playfield texture has no stored payload");
    };
    Ok(Some(sha(bytes)))
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 25
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn read_bounded(path: &Path, limit: u64) -> Result<Vec<u8>> {
    crate::project::read_regular(path, limit)
        .with_context(|| format!("Cannot read bounded visual input {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use vpin::vpx::{
        collection::Collection,
        gameitem::{
            dragpoint::DragPoint, flipper::Flipper, light::Light, ramp::Ramp, vertex2d::Vertex2D,
        },
    };

    #[test]
    fn checks_independent_masks_against_saved_vpx() -> Result<()> {
        let registration_path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("fixtures/studio/practice/visual/registration.json");
        let reference: Registration = serde_json::from_slice(&std::fs::read(&registration_path)?)?;
        let temporary = tempfile::tempdir()?;
        let candidate = temporary.path().join("candidate.vpx");
        vpx::new_minimal_vpx(&candidate)?;
        let mut table = vpx::read(&candidate)?;
        let [left, top, right, bottom] = reference.coordinates.bounds.map(|value| value as f32);
        table.gamedata.left = left;
        table.gamedata.top = top;
        table.gamedata.right = right;
        table.gamedata.bottom = bottom;

        let mut ramps = BTreeMap::<String, (Option<[f64; 2]>, Option<[f64; 2]>)>::new();
        for (name, expected) in &reference.landmarks {
            match name.split_once('.') {
                None => table.gameitems.push(GameItemEnum::Flipper(Flipper {
                    name: name.clone(),
                    center: Vertex2D {
                        x: expected[0] as f32,
                        y: expected[1] as f32,
                    },
                    ..Default::default()
                })),
                Some((object, endpoint)) => {
                    let entry = ramps.entry(object.to_owned()).or_insert((None, None));
                    match endpoint {
                        "start" => entry.0 = Some(*expected),
                        "end" => entry.1 = Some(*expected),
                        _ => {}
                    }
                }
            }
        }
        for (name, (start, end)) in ramps {
            let points = [start, end]
                .into_iter()
                .flatten()
                .map(|[x, y]| DragPoint {
                    x: x as f32,
                    y: y as f32,
                    ..Default::default()
                })
                .collect();
            table.gameitems.push(GameItemEnum::Ramp(Ramp {
                name,
                drag_points: points,
                ..Default::default()
            }));
        }
        let mut groups = BTreeMap::<String, Vec<_>>::new();
        for (name, insert) in &reference.inserts {
            let light_name = strip::native_name(name);
            table.gameitems.push(light(&light_name, insert.circle));
            groups
                .entry(insert.state_group.clone())
                .or_default()
                .push(light_name);
        }
        for (name, zone) in &reference.gi_zones {
            let names = strip::gi_group_names(name, zone.centers.len() as u32);
            for (name, &center) in names.iter().zip(&zone.centers) {
                table.gameitems.push(light(
                    name,
                    Circle {
                        center,
                        radius: zone.radius,
                    },
                ));
            }
            groups.insert(name.clone(), names);
        }
        for (group, items) in groups {
            table.collections.push(Collection {
                name: format!("State_{group}"),
                items,
                fire_events: false,
                stop_single_events: false,
                group_elements: false,
            });
        }
        vpx::write(&candidate, &table)?;
        let baseline = check(&registration_path, &candidate)?;
        assert_eq!(
            baseline.status,
            "pass",
            "{}",
            serde_json::to_string_pretty(&baseline)?
        );

        let insert = table
            .gameitems
            .iter_mut()
            .find_map(|item| match item {
                GameItemEnum::Light(light) if light.name == "InsertLeft" => Some(light),
                _ => None,
            })
            .context("Test candidate is missing InsertLeft")?;
        insert.center.x += 8.0;
        table
            .gameitems
            .iter_mut()
            .find_map(|item| match item {
                GameItemEnum::Flipper(flipper) if flipper.name == "FlipperLeft" => Some(flipper),
                _ => None,
            })
            .context("Test candidate is missing FlipperLeft")?
            .center
            .x += 8.0;
        table
            .collections
            .retain(|collection| collection.name != "State_GILower");
        vpx::write(&candidate, &table)?;
        let changed = check(&registration_path, &candidate)?;
        assert_eq!(changed.status, "fail");
        assert!(
            changed.inserts["InsertLeft"]
                .issues
                .contains(&Issue::ShiftedInsert)
        );
        assert!(changed.inserts["InsertLeft"].iou < MIN_MASK_IOU);
        assert_eq!(changed.inserts["InsertRight"].iou, 1.0);
        assert_eq!(
            changed.landmarks["FlipperLeft"].issue,
            Some(Issue::ShiftedLandmark)
        );
        assert_eq!(changed.landmarks["PracticeRamp.start"].issue, None);
        assert!(
            changed.gi_zones["GILower"]
                .issues
                .contains(&Issue::MissingGiZone)
        );
        assert_eq!(changed.gi_zones["GILower"].iou, 0.0);
        assert_eq!(changed.gi_zones["GIUpper"].iou, 1.0);
        assert_ne!(changed.candidate_sha256, baseline.candidate_sha256);
        assert_ne!(changed.geometry_sha256, baseline.geometry_sha256);
        assert_eq!(changed.texture_sha256, baseline.texture_sha256);
        assert_ne!(changed.bake_input_sha256, baseline.bake_input_sha256);
        Ok(())
    }

    fn light(name: &str, circle: Circle) -> GameItemEnum {
        let mut light = Light {
            name: name.to_owned(),
            falloff_radius: circle.radius as f32,
            ..Default::default()
        };
        light.center.x = circle.center[0] as f32;
        light.center.y = circle.center[1] as f32;
        GameItemEnum::Light(light)
    }
}
