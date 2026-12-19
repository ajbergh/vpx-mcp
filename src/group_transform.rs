use anyhow::{Context, Result, bail};
use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::Path;
use vpin::vpx::gameitem::{GameItemEnum, dragpoint::DragPoint};

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    pub index: usize,
    pub expected_name: String,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AlignmentAxis {
    X,
    Y,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AlignmentEdge {
    Min,
    Center,
    Max,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Transform {
    Translate {
        delta_x: f32,
        delta_y: f32,
    },
    Rotate {
        pivot_x: f32,
        pivot_y: f32,
        degrees: f32,
    },
    Scale {
        pivot_x: f32,
        pivot_y: f32,
        factor_x: f32,
        factor_y: f32,
    },
    Align {
        reference_index: usize,
        expected_reference_name: String,
        axis: AlignmentAxis,
        edge: AlignmentEdge,
    },
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub expected_source_sha256: String,
    pub selection: Vec<Selection>,
    pub transform: Transform,
}

const MAX_SELECTION: usize = 8;
const MAX_COORDINATE: f32 = 10_000.0;
const MIN_COORDINATE: f32 = -1_000.0;

pub fn plan(path: &Path, relative: &str, edit: &Edit) -> Result<crate::sequence_plan::Plan> {
    if !(2..=MAX_SELECTION).contains(&edit.selection.len()) {
        bail!("Group transform selection must contain 2–8 items");
    }
    let source = crate::change_plan::fingerprint(path)?;
    if source.sha256 != edit.expected_source_sha256 {
        bail!("Source fingerprint mismatch");
    }

    let mut file = vpin::vpx::open(path)?;
    let data = file.read_gamedata()?;
    if data.locked.unwrap_or(0) & 1 != 0 {
        bail!("Table is editor-locked");
    }
    let items = file.read_gameitems()?;
    if items.len() != data.gameitems_size as usize || items.len() > 10_000 {
        bail!("Noncanonical game-item catalog");
    }

    let mut selection = edit.selection.clone();
    selection.sort_by_key(|item| item.index);
    if selection
        .windows(2)
        .any(|pair| pair[0].index == pair[1].index)
    {
        bail!("Group transform selection contains duplicate indices");
    }
    let alignment_reference = match &edit.transform {
        Transform::Align {
            reference_index,
            expected_reference_name,
            ..
        } => {
            if selection
                .iter()
                .any(|selected| selected.index == *reference_index)
            {
                bail!("Alignment reference must be separate from the items being aligned");
            }
            let reference = items
                .get(*reference_index)
                .context("Alignment reference index is out of range")?;
            if reference.name() != expected_reference_name
                || items
                    .iter()
                    .filter(|candidate| candidate.name().eq_ignore_ascii_case(reference.name()))
                    .count()
                    != 1
                || reference.is_locked() != Some(false)
                || reference
                    .part_group_name()
                    .is_some_and(|name| !name.is_empty())
            {
                bail!("Alignment reference identity is stale, ambiguous, locked or grouped");
            }
            Some(reference)
        }
        _ => None,
    };

    let mut steps = Vec::with_capacity(selection.len());
    for selected in selection {
        let item = items
            .get(selected.index)
            .context("Selected item index is out of range")?;
        if item.name() != selected.expected_name
            || items
                .iter()
                .filter(|candidate| candidate.name().eq_ignore_ascii_case(item.name()))
                .count()
                != 1
            || item.is_locked() != Some(false)
        {
            bail!("Selected item identity is stale, ambiguous or locked");
        }
        if item.part_group_name().is_some_and(|name| !name.is_empty()) {
            bail!("Part-group members must be handled through a group-aware selection");
        }
        if let Some((x, y, property_x, property_y)) = object_center(item) {
            let (proposed_x, proposed_y) =
                transform_center(x, y, &edit.transform, alignment_reference)?;
            let properties = [(property_x, x, proposed_x), (property_y, y, proposed_y)];
            let updates = properties
                .into_iter()
                .filter(|(_, expected, proposed)| expected.to_bits() != proposed.to_bits())
                .collect::<Vec<_>>();
            if steps.len() + updates.len() > crate::sequence_plan::MAX_STEPS {
                bail!("Group transform exceeds the authoring-sequence step limit");
            }
            for (property, expected_value, new_value) in updates {
                steps.push(crate::sequence_plan::Step::ObjectProperty(
                    crate::property_plan::Edit {
                        expected_source_sha256: source.sha256.clone(),
                        index: selected.index,
                        expected_name: selected.expected_name.clone(),
                        property,
                        expected_value,
                        new_value,
                    },
                ));
            }
            continue;
        }
        let points = transform_points(item, edit.transform.clone(), alignment_reference)?;
        let changes = points
            .into_iter()
            .enumerate()
            .filter_map(|(point_index, (expected, proposed))| {
                (!same_value(expected, proposed)).then_some(crate::geometry_edit::Change {
                    point_index,
                    expected,
                    proposed,
                })
            })
            .collect::<Vec<_>>();
        if changes.is_empty() {
            continue;
        }
        steps.push(crate::sequence_plan::Step::ControlPoints(
            crate::geometry_edit::Edit {
                expected_source_sha256: source.sha256.clone(),
                index: selected.index,
                expected_name: selected.expected_name,
                changes,
            },
        ));
    }
    if steps.is_empty() {
        bail!("Group transform would leave every selected item unchanged");
    }

    let sequence = crate::sequence_plan::Edit {
        expected_source_sha256: source.sha256,
        steps,
    };
    crate::sequence_plan::plan(path, relative, &sequence)
}

fn transform_center(
    x: f32,
    y: f32,
    transform: &Transform,
    alignment_reference: Option<&GameItemEnum>,
) -> Result<(f32, f32)> {
    let (proposed_x, proposed_y) = match transform {
        Transform::Translate { delta_x, delta_y } => {
            if !delta_x.is_finite() || !delta_y.is_finite() {
                bail!("Translation deltas must be finite");
            }
            (x as f64 + *delta_x as f64, y as f64 + *delta_y as f64)
        }
        Transform::Align {
            axis,
            edge,
            reference_index: _,
            expected_reference_name: _,
        } => {
            let reference = alignment_reference.context("Alignment requires a reference item")?;
            let target = match object_center(reference) {
                Some((reference_x, reference_y, _, _)) => {
                    (match axis {
                        AlignmentAxis::X => reference_x,
                        AlignmentAxis::Y => reference_y,
                    }) as f64
                }
                None => alignment_value(control_points(reference)?, *axis, *edge)?,
            };
            match axis {
                AlignmentAxis::X => (target, y as f64),
                AlignmentAxis::Y => (x as f64, target),
            }
        }
        Transform::Rotate {
            pivot_x,
            pivot_y,
            degrees,
        } => {
            if !pivot_x.is_finite()
                || !pivot_y.is_finite()
                || !degrees.is_finite()
                || !(-3600.0..=3600.0).contains(degrees)
            {
                bail!("Rotation pivot or angle is outside policy");
            }
            let radians = (*degrees as f64).to_radians();
            let dx = x as f64 - *pivot_x as f64;
            let dy = y as f64 - *pivot_y as f64;
            (
                *pivot_x as f64 + dx * radians.cos() - dy * radians.sin(),
                *pivot_y as f64 + dx * radians.sin() + dy * radians.cos(),
            )
        }
        Transform::Scale {
            pivot_x,
            pivot_y,
            factor_x,
            factor_y,
        } => {
            if !pivot_x.is_finite()
                || !pivot_y.is_finite()
                || !factor_x.is_finite()
                || !factor_y.is_finite()
                || *factor_x == 0.0
                || *factor_y == 0.0
                || factor_x.abs() > 100.0
                || factor_y.abs() > 100.0
            {
                bail!("Scale factors or pivot are outside policy");
            }
            (
                *pivot_x as f64 + (x as f64 - *pivot_x as f64) * *factor_x as f64,
                *pivot_y as f64 + (y as f64 - *pivot_y as f64) * *factor_y as f64,
            )
        }
    };
    let proposed_x = proposed_x as f32;
    let proposed_y = proposed_y as f32;
    if !x.is_finite()
        || !y.is_finite()
        || !proposed_x.is_finite()
        || !proposed_y.is_finite()
        || !(MIN_COORDINATE..=MAX_COORDINATE).contains(&proposed_x)
        || !(MIN_COORDINATE..=MAX_COORDINATE).contains(&proposed_y)
    {
        bail!("Transformed object center is outside coordinate policy");
    }
    Ok((proposed_x, proposed_y))
}

fn object_center(
    item: &GameItemEnum,
) -> Option<(
    f32,
    f32,
    crate::property_plan::Property,
    crate::property_plan::Property,
)> {
    use crate::property_plan::Property;
    match item {
        GameItemEnum::Flipper(value) => Some((
            value.center.x,
            value.center.y,
            Property::CenterX,
            Property::CenterY,
        )),
        GameItemEnum::Bumper(value) => Some((
            value.center.x,
            value.center.y,
            Property::CenterX,
            Property::CenterY,
        )),
        GameItemEnum::Kicker(value) => Some((
            value.center.x,
            value.center.y,
            Property::CenterX,
            Property::CenterY,
        )),
        GameItemEnum::Gate(value) => Some((
            value.center.x,
            value.center.y,
            Property::CenterX,
            Property::CenterY,
        )),
        GameItemEnum::Plunger(value) => Some((
            value.center.x,
            value.center.y,
            Property::CenterX,
            Property::CenterY,
        )),
        GameItemEnum::Spinner(value) => Some((
            value.center.x,
            value.center.y,
            Property::CenterX,
            Property::CenterY,
        )),
        GameItemEnum::Timer(value) => Some((
            value.center.x,
            value.center.y,
            Property::CenterX,
            Property::CenterY,
        )),
        GameItemEnum::Decal(value) => Some((
            value.center.x,
            value.center.y,
            Property::CenterX,
            Property::CenterY,
        )),
        GameItemEnum::Light(value) if value.drag_points.is_empty() => Some((
            value.center.x,
            value.center.y,
            Property::CenterX,
            Property::CenterY,
        )),
        GameItemEnum::Trigger(value) if value.drag_points.is_empty() => Some((
            value.center.x,
            value.center.y,
            Property::CenterX,
            Property::CenterY,
        )),
        GameItemEnum::Flasher(value)
            if value.drag_points.is_empty() && value.pos_x.is_some() && value.pos_y.is_some() =>
        {
            Some((
                value.pos_x?,
                value.pos_y?,
                Property::FlasherPositionX,
                Property::FlasherPositionY,
            ))
        }
        GameItemEnum::Primitive(value) => Some((
            value.position.x,
            value.position.y,
            Property::PrimitivePositionX,
            Property::PrimitivePositionY,
        )),
        GameItemEnum::HitTarget(value) => Some((
            value.position.x,
            value.position.y,
            Property::HitTargetPositionX,
            Property::HitTargetPositionY,
        )),
        _ => None,
    }
}

fn transform_points(
    item: &GameItemEnum,
    transform: Transform,
    alignment_reference: Option<&GameItemEnum>,
) -> Result<Vec<(crate::geometry_edit::Value, crate::geometry_edit::Value)>> {
    let points = control_points(item)?;
    if points.is_empty() || points.len() > 128 {
        bail!("Selected geometry point count is outside policy");
    }
    if points.iter().any(|point| point.is_locked) {
        bail!("Selected geometry contains a locked control point");
    }

    let (align_x, align_y) = match transform {
        Transform::Align {
            axis,
            edge,
            reference_index: _,
            expected_reference_name: _,
        } => {
            let reference = control_points(
                alignment_reference.context("Alignment requires a separate reference item")?,
            )?;
            if reference.is_empty() || reference.len() > 128 {
                bail!("Alignment reference geometry point count is outside policy");
            }
            let target = alignment_value(reference, axis, edge)?;
            let current = alignment_value(points, axis, edge)?;
            match axis {
                AlignmentAxis::X => (target - current, 0.0),
                AlignmentAxis::Y => (0.0, target - current),
            }
        }
        _ => (0.0, 0.0),
    };

    points
        .iter()
        .map(|point| {
            let expected = crate::geometry_edit::Value {
                x: point.x,
                y: point.y,
                z: point.z,
                smooth: point.smooth,
            };
            let (x, y) = match transform {
                Transform::Translate { delta_x, delta_y } => {
                    if !delta_x.is_finite() || !delta_y.is_finite() {
                        bail!("Translation deltas must be finite");
                    }
                    (
                        point.x as f64 + delta_x as f64,
                        point.y as f64 + delta_y as f64,
                    )
                }
                Transform::Rotate {
                    pivot_x,
                    pivot_y,
                    degrees,
                } => {
                    if !pivot_x.is_finite()
                        || !pivot_y.is_finite()
                        || !degrees.is_finite()
                        || !(-3600.0..=3600.0).contains(&degrees)
                    {
                        bail!("Rotation pivot or angle is outside policy");
                    }
                    let radians = (degrees as f64).to_radians();
                    let dx = point.x as f64 - pivot_x as f64;
                    let dy = point.y as f64 - pivot_y as f64;
                    (
                        pivot_x as f64 + dx * radians.cos() - dy * radians.sin(),
                        pivot_y as f64 + dx * radians.sin() + dy * radians.cos(),
                    )
                }
                Transform::Scale {
                    pivot_x,
                    pivot_y,
                    factor_x,
                    factor_y,
                } => {
                    if !pivot_x.is_finite()
                        || !pivot_y.is_finite()
                        || !factor_x.is_finite()
                        || !factor_y.is_finite()
                        || factor_x == 0.0
                        || factor_y == 0.0
                        || factor_x.abs() > 100.0
                        || factor_y.abs() > 100.0
                    {
                        bail!("Scale factors or pivot are outside policy");
                    }
                    (
                        pivot_x as f64 + (point.x as f64 - pivot_x as f64) * factor_x as f64,
                        pivot_y as f64 + (point.y as f64 - pivot_y as f64) * factor_y as f64,
                    )
                }
                Transform::Align { .. } => (point.x as f64 + align_x, point.y as f64 + align_y),
            };
            let proposed = crate::geometry_edit::Value {
                x: x as f32,
                y: y as f32,
                z: point.z,
                smooth: point.smooth,
            };
            if !proposed.x.is_finite()
                || !proposed.y.is_finite()
                || !(MIN_COORDINATE..=MAX_COORDINATE).contains(&proposed.x)
                || !(MIN_COORDINATE..=MAX_COORDINATE).contains(&proposed.y)
            {
                bail!("Transformed geometry is outside coordinate policy");
            }
            Ok((expected, proposed))
        })
        .collect()
}

fn control_points(item: &GameItemEnum) -> Result<&[DragPoint]> {
    Ok(match item {
        GameItemEnum::Wall(value) => &value.drag_points,
        GameItemEnum::Ramp(value) => &value.drag_points,
        GameItemEnum::Rubber(value) => &value.drag_points,
        GameItemEnum::Trigger(value)
            if matches!(
                value.shape,
                vpin::vpx::gameitem::trigger::TriggerShape::None
            ) && !value.is_visible
                && !value.drag_points.is_empty() =>
        {
            &value.drag_points
        }
        GameItemEnum::Light(value) if !value.is_backglass && !value.drag_points.is_empty() => {
            &value.drag_points
        }
        GameItemEnum::Flasher(value)
            if crate::geometry::supported_flasher(value) && !value.drag_points.is_empty() =>
        {
            &value.drag_points
        }
        _ => bail!(
            "Group transforms support walls, ramps, rubbers, invisible polygon triggers, shaped playfield lights and supported flashers"
        ),
    })
}

fn alignment_value(points: &[DragPoint], axis: AlignmentAxis, edge: AlignmentEdge) -> Result<f64> {
    let mut values = points.iter().map(|point| match axis {
        AlignmentAxis::X => point.x,
        AlignmentAxis::Y => point.y,
    });
    let first = values.next().context("Cannot align empty geometry")?;
    if !first.is_finite() {
        bail!("Alignment geometry contains a non-finite coordinate");
    }
    let (min, max) = values.try_fold((first, first), |(min, max), value| {
        if !value.is_finite() {
            bail!("Alignment geometry contains a non-finite coordinate");
        }
        Ok((min.min(value), max.max(value)))
    })?;
    Ok(match edge {
        AlignmentEdge::Min => min as f64,
        AlignmentEdge::Center => (min as f64 + max as f64) / 2.0,
        AlignmentEdge::Max => max as f64,
    })
}

fn same_value(left: crate::geometry_edit::Value, right: crate::geometry_edit::Value) -> bool {
    left.x.to_bits() == right.x.to_bits()
        && left.y.to_bits() == right.y.to_bits()
        && left.z.to_bits() == right.z.to_bits()
        && left.smooth == right.smooth
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use vpin::vpx::gameitem::{
        bumper::Bumper,
        decal::Decal,
        flasher::Flasher,
        flipper::Flipper,
        gate::Gate,
        hittarget::HitTarget,
        kicker::Kicker,
        light::Light,
        plunger::Plunger,
        primitive::Primitive,
        spinner::Spinner,
        textbox::TextBox,
        timer::Timer,
        trigger::{Trigger, TriggerShape},
    };

    #[test]
    fn translation_supports_center_only_objects_through_vcen_components() -> Result<()> {
        let source_root = tempfile::tempdir()?;
        let output_root = tempfile::tempdir()?;
        let source_path = source_root.path().join("source.vpx");
        vpin::vpx::new_minimal_vpx(&source_path)?;
        let mut table = vpin::vpx::read(&source_path)?;

        let mut flipper = Flipper::default();
        flipper.name = "Flipper".into();
        flipper.is_locked = false;
        let mut bumper = Bumper::default();
        bumper.name = "Bumper".into();
        bumper.is_locked = false;
        let mut kicker = Kicker::default();
        kicker.name = "Kicker".into();
        kicker.is_locked = false;
        let mut gate = Gate::default();
        gate.name = "Gate".into();
        gate.is_locked = false;
        let mut plunger = Plunger::default();
        plunger.name = "Plunger".into();
        plunger.is_locked = false;
        let mut spinner = Spinner::default();
        spinner.name = "Spinner".into();
        spinner.is_locked = false;
        let mut timer = Timer::default();
        timer.name = "Timer".into();
        timer.is_locked = false;
        let mut decal = Decal::default();
        decal.name = "Decal".into();
        decal.is_locked = false;
        let mut textbox = TextBox::default();
        textbox.name = "NotSelected".into();

        for item in [
            GameItemEnum::Flipper(flipper),
            GameItemEnum::Bumper(bumper),
            GameItemEnum::Kicker(kicker),
            GameItemEnum::Gate(gate),
            GameItemEnum::Plunger(plunger),
            GameItemEnum::Spinner(spinner),
            GameItemEnum::Timer(timer),
            GameItemEnum::Decal(decal),
            GameItemEnum::TextBox(textbox),
        ] {
            table.add_game_item(item);
        }
        vpin::vpx::write(&source_path, &table)?;
        let source = crate::change_plan::fingerprint(&source_path)?;
        let unchanged_item = crate::apply_property::read_item_at(&source_path, 8)?;
        let edit = Edit {
            expected_source_sha256: source.sha256.clone(),
            selection: [
                "Flipper", "Bumper", "Kicker", "Gate", "Plunger", "Spinner", "Timer", "Decal",
            ]
            .into_iter()
            .enumerate()
            .map(|(index, expected_name)| Selection {
                index,
                expected_name: expected_name.into(),
            })
            .collect(),
            transform: Transform::Translate {
                delta_x: 5.0,
                delta_y: -2.0,
            },
        };
        let plan = plan(&source_path, "source.vpx", &edit)?;
        assert_eq!(plan.edit.steps.len(), 16);
        crate::sequence_plan::validate_plan(&source_path, "source.vpx", &plan)?;
        crate::sequence_plan::apply(
            source_root.path(),
            output_root.path(),
            None,
            "translated.vpx",
            &plan,
            |_| Ok(()),
        )?;

        let output_path = output_root.path().join("translated.vpx");
        let mut output = vpin::vpx::open(&output_path)?;
        let output_items = output.read_gameitems()?;
        for item in output_items.iter().take(8) {
            let (x, y, _, _) = object_center(item).context("Translated center was not readable")?;
            assert_eq!((x, y), (5.0, -2.0), "{}", item.name());
        }
        assert_eq!(
            crate::apply_property::read_item_at(&output_path, 8)?,
            unchanged_item
        );
        assert_eq!(crate::change_plan::fingerprint(&source_path)?, source);
        Ok(())
    }

    #[test]
    fn aligns_center_only_objects_to_polygon_reference_edges() -> Result<()> {
        let source_root = tempfile::tempdir()?;
        let source_path = source_root.path().join("source.vpx");
        vpin::vpx::new_minimal_vpx(&source_path)?;
        let mut table = vpin::vpx::read(&source_path)?;
        let mut bumper = Bumper::default();
        bumper.name = "Bumper".into();
        bumper.center.x = 5.0;
        bumper.center.y = 12.0;
        let mut spinner = Spinner::default();
        spinner.name = "Spinner".into();
        spinner.center.x = 40.0;
        spinner.center.y = 34.0;
        table.add_game_item(GameItemEnum::Bumper(bumper));
        table.add_game_item(GameItemEnum::Spinner(spinner));
        table.add_game_item(wall("Reference", 0.0));
        vpin::vpx::write(&source_path, &table)?;
        let source = crate::change_plan::fingerprint(&source_path)?;
        let edit = Edit {
            expected_source_sha256: source.sha256.clone(),
            selection: vec![
                Selection {
                    index: 0,
                    expected_name: "Bumper".into(),
                },
                Selection {
                    index: 1,
                    expected_name: "Spinner".into(),
                },
            ],
            transform: Transform::Align {
                reference_index: 2,
                expected_reference_name: "Reference".into(),
                axis: AlignmentAxis::X,
                edge: AlignmentEdge::Max,
            },
        };

        let plan = plan(&source_path, "source.vpx", &edit)?;

        assert_eq!(plan.edit.steps.len(), 2);
        for step in &plan.edit.steps {
            let crate::sequence_plan::Step::ObjectProperty(property) = step else {
                bail!("Center alignment should use typed object-property steps");
            };
            assert_eq!(property.property, crate::property_plan::Property::CenterX);
            assert_eq!(property.new_value, 20.0);
        }
        crate::sequence_plan::validate_plan(&source_path, "source.vpx", &plan)?;
        assert_eq!(crate::change_plan::fingerprint(&source_path)?, source);
        Ok(())
    }

    #[test]
    fn translation_supports_center_only_light_trigger_and_positioned_flasher() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("center-layouts.vpx");
        vpin::vpx::new_minimal_vpx(&path)?;
        let mut table = vpin::vpx::read(&path)?;
        let mut light = Light::default();
        light.name = "PointLight".into();
        light.is_backglass = false;
        let mut trigger = Trigger::default();
        trigger.name = "PointTrigger".into();
        let mut flasher = Flasher::default();
        flasher.name = "PositionedFlasher".into();
        flasher.pos_x = Some(12.0);
        flasher.pos_y = Some(24.0);
        table.add_game_item(GameItemEnum::Light(light));
        table.add_game_item(GameItemEnum::Trigger(trigger));
        table.add_game_item(GameItemEnum::Flasher(flasher));
        vpin::vpx::write(&path, &table)?;
        let source = crate::change_plan::fingerprint(&path)?;
        let edit = Edit {
            expected_source_sha256: source.sha256.clone(),
            selection: vec![
                Selection {
                    index: 0,
                    expected_name: "PointLight".into(),
                },
                Selection {
                    index: 1,
                    expected_name: "PointTrigger".into(),
                },
                Selection {
                    index: 2,
                    expected_name: "PositionedFlasher".into(),
                },
            ],
            transform: Transform::Translate {
                delta_x: 3.0,
                delta_y: 4.0,
            },
        };
        let plan = plan(&path, "center-layouts.vpx", &edit)?;
        assert_eq!(plan.edit.steps.len(), 6);
        crate::sequence_plan::validate_plan(&path, "center-layouts.vpx", &plan)?;
        assert_eq!(crate::change_plan::fingerprint(&path)?, source);
        Ok(())
    }

    fn wall(name: &str, offset_x: f32) -> GameItemEnum {
        let points = [(10.0, 10.0), (20.0, 10.0), (20.0, 20.0), (10.0, 20.0)]
            .into_iter()
            .map(|(x, y)| DragPoint {
                x: x + offset_x,
                y,
                ..Default::default()
            })
            .collect();
        let mut wall = vpin::vpx::gameitem::wall::Wall::default();
        wall.name = name.into();
        wall.drag_points = points;
        GameItemEnum::Wall(wall)
    }

    fn polygon_points(offset_x: f32) -> Vec<DragPoint> {
        [(10.0, 10.0), (20.0, 10.0), (20.0, 20.0), (10.0, 20.0)]
            .into_iter()
            .map(|(x, y)| DragPoint {
                x: x + offset_x,
                y,
                ..Default::default()
            })
            .collect()
    }

    #[test]
    fn group_translation_supports_additional_conservative_polygon_layouts() -> Result<()> {
        let source_root = tempfile::tempdir()?;
        let source_path = source_root.path().join("source.vpx");
        vpin::vpx::new_minimal_vpx(&source_path)?;
        let mut table = vpin::vpx::read(&source_path)?;

        let mut light = Light::default();
        light.name = "ShapedLight".into();
        light.is_backglass = false;
        light.drag_points = polygon_points(0.0);
        table.add_game_item(GameItemEnum::Light(light));

        let mut flasher = Flasher::default();
        flasher.name = "PlayfieldFlasher".into();
        flasher.drag_points = polygon_points(30.0);
        table.add_game_item(GameItemEnum::Flasher(flasher));

        let mut trigger = Trigger::default();
        trigger.name = "InvisibleTrigger".into();
        trigger.shape = TriggerShape::None;
        trigger.is_visible = false;
        trigger.center.x = 75.0;
        trigger.center.y = 15.0;
        trigger.drag_points = polygon_points(60.0);
        table.add_game_item(GameItemEnum::Trigger(trigger));

        vpin::vpx::write(&source_path, &table)?;
        let source = crate::change_plan::fingerprint(&source_path)?;
        let edit = Edit {
            expected_source_sha256: source.sha256.clone(),
            selection: vec![
                Selection {
                    index: 0,
                    expected_name: "ShapedLight".into(),
                },
                Selection {
                    index: 1,
                    expected_name: "PlayfieldFlasher".into(),
                },
                Selection {
                    index: 2,
                    expected_name: "InvisibleTrigger".into(),
                },
            ],
            transform: Transform::Translate {
                delta_x: 5.0,
                delta_y: -2.0,
            },
        };

        let plan = plan(&source_path, "source.vpx", &edit)?;

        assert_eq!(plan.edit.steps.len(), 3);
        assert_eq!(crate::change_plan::fingerprint(&source_path)?, source);
        crate::sequence_plan::validate_plan(&source_path, "source.vpx", &plan)?;
        Ok(())
    }

    #[test]
    fn group_translation_is_reviewed_and_preserves_unselected_streams() -> Result<()> {
        let source_root = tempfile::tempdir()?;
        let output_root = tempfile::tempdir()?;
        let source_path = source_root.path().join("source.vpx");
        vpin::vpx::new_minimal_vpx(&source_path)?;
        let mut table = vpin::vpx::read(&source_path)?;
        table.add_game_item(wall("First", 0.0));
        table.add_game_item(wall("Second", 30.0));
        table.add_game_item(wall("Unchanged", 60.0));
        vpin::vpx::write(&source_path, &table)?;
        let source = crate::change_plan::fingerprint(&source_path)?;
        let (before_data, before_streams) = crate::apply_plan::snapshot(&source_path)?;
        let edit = Edit {
            expected_source_sha256: source.sha256.clone(),
            selection: vec![
                Selection {
                    index: 0,
                    expected_name: "First".into(),
                },
                Selection {
                    index: 1,
                    expected_name: "Second".into(),
                },
            ],
            transform: Transform::Translate {
                delta_x: 5.0,
                delta_y: -2.0,
            },
        };
        let plan = plan(&source_path, "source.vpx", &edit)?;
        assert_eq!(plan.edit.steps.len(), 2);
        assert_eq!(crate::change_plan::fingerprint(&source_path)?, source);
        crate::sequence_plan::apply(
            source_root.path(),
            output_root.path(),
            None,
            "translated.vpx",
            &plan,
            |_| Ok(()),
        )?;
        let output = output_root.path().join("translated.vpx");
        let (after_data, after_streams) = crate::apply_plan::snapshot(&output)?;
        let slots: Vec<PathBuf> = (0..3).map(crate::item_create::item_path).collect();
        assert_eq!(before_data, after_data);
        for (slot, (size, hash)) in &before_streams {
            if slots.contains(slot) && (slot == &slots[0] || slot == &slots[1]) {
                assert_ne!(after_streams.get(slot), Some(&(*size, hash.clone())));
            } else if slot != &PathBuf::from(std::path::MAIN_SEPARATOR_STR).join("GameStg/MAC") {
                assert_eq!(after_streams.get(slot), Some(&(*size, hash.clone())));
            }
        }
        assert_eq!(
            crate::apply_property::read_item_at(&output, 2)?,
            crate::apply_property::read_item_at(&source_path, 2)?
        );
        assert_eq!(crate::change_plan::fingerprint(&source_path)?, source);
        Ok(())
    }

    #[test]
    fn rotation_scaling_and_reflection_use_a_shared_pivot() -> Result<()> {
        let item = wall("Geometry", 0.0);
        let rotated = transform_points(
            &item,
            Transform::Rotate {
                pivot_x: 0.0,
                pivot_y: 0.0,
                degrees: 90.0,
            },
            None,
        )?;
        assert!((rotated[0].1.x + 10.0).abs() < 0.0001);
        assert!((rotated[0].1.y - 10.0).abs() < 0.0001);
        assert_eq!(rotated[0].1.z, rotated[0].0.z);

        let scaled = transform_points(
            &item,
            Transform::Scale {
                pivot_x: 0.0,
                pivot_y: 0.0,
                factor_x: 2.0,
                factor_y: 0.5,
            },
            None,
        )?;
        assert_eq!((scaled[0].1.x, scaled[0].1.y), (20.0, 5.0));

        let reflected = transform_points(
            &item,
            Transform::Scale {
                pivot_x: 15.0,
                pivot_y: 15.0,
                factor_x: -1.0,
                factor_y: 1.0,
            },
            None,
        )?;
        assert_eq!((reflected[0].1.x, reflected[0].1.y), (20.0, 10.0));
        assert_eq!(reflected[0].1.z, reflected[0].0.z);
        assert_eq!(reflected[0].1.smooth, reflected[0].0.smooth);
        Ok(())
    }

    #[test]
    fn group_reflection_is_reviewed_and_preserves_the_source() -> Result<()> {
        let source_root = tempfile::tempdir()?;
        let output_root = tempfile::tempdir()?;
        let source_path = source_root.path().join("source.vpx");
        vpin::vpx::new_minimal_vpx(&source_path)?;
        let mut table = vpin::vpx::read(&source_path)?;
        table.add_game_item(wall("First", 0.0));
        table.add_game_item(wall("Second", 30.0));
        table.add_game_item(wall("Unchanged", 60.0));
        vpin::vpx::write(&source_path, &table)?;
        let source = crate::change_plan::fingerprint(&source_path)?;
        let edit = Edit {
            expected_source_sha256: source.sha256.clone(),
            selection: vec![
                Selection {
                    index: 0,
                    expected_name: "First".into(),
                },
                Selection {
                    index: 1,
                    expected_name: "Second".into(),
                },
            ],
            transform: Transform::Scale {
                pivot_x: 60.0,
                pivot_y: 15.0,
                factor_x: -1.0,
                factor_y: 1.0,
            },
        };
        let plan = plan(&source_path, "source.vpx", &edit)?;
        assert_eq!(plan.edit.steps.len(), 2);
        assert_eq!(crate::change_plan::fingerprint(&source_path)?, source);
        crate::sequence_plan::apply(
            source_root.path(),
            output_root.path(),
            None,
            "reflected.vpx",
            &plan,
            |_| Ok(()),
        )?;

        let output_path = output_root.path().join("reflected.vpx");
        let mut output = vpin::vpx::open(&output_path)?;
        let items = output.read_gameitems()?;
        let (GameItemEnum::Wall(first), GameItemEnum::Wall(second)) = (&items[0], &items[1]) else {
            bail!("Expected wall items");
        };
        assert_eq!(first.drag_points[0].x, 110.0);
        assert_eq!(second.drag_points[0].x, 80.0);
        assert_eq!(
            crate::apply_property::read_item_at(&output_path, 2)?,
            crate::apply_property::read_item_at(&source_path, 2)?
        );
        assert_eq!(crate::change_plan::fingerprint(&source_path)?, source);
        Ok(())
    }

    #[test]
    fn group_translation_updates_primitive_and_hit_target_centers() -> Result<()> {
        let source_root = tempfile::tempdir()?;
        let output_root = tempfile::tempdir()?;
        let source_path = source_root.path().join("source.vpx");
        vpin::vpx::new_minimal_vpx(&source_path)?;
        let mut table = vpin::vpx::read(&source_path)?;
        let mut primitive = Primitive::default();
        primitive.name = "Primitive".into();
        primitive.is_locked = false;
        primitive.position.x = 100.0;
        primitive.position.y = 200.0;
        let mut hit_target = HitTarget::default();
        hit_target.name = "Target".into();
        hit_target.is_locked = false;
        hit_target.position.x = 300.0;
        hit_target.position.y = 400.0;
        table.add_game_item(GameItemEnum::Primitive(Box::new(primitive)));
        table.add_game_item(GameItemEnum::HitTarget(hit_target));
        table.add_game_item(wall("Unchanged", 0.0));
        vpin::vpx::write(&source_path, &table)?;
        let source = crate::change_plan::fingerprint(&source_path)?;
        let edit = Edit {
            expected_source_sha256: source.sha256.clone(),
            selection: vec![
                Selection {
                    index: 0,
                    expected_name: "Primitive".into(),
                },
                Selection {
                    index: 1,
                    expected_name: "Target".into(),
                },
            ],
            transform: Transform::Translate {
                delta_x: 25.0,
                delta_y: -15.0,
            },
        };
        let sequence = plan(&source_path, "source.vpx", &edit)?;
        assert_eq!(sequence.edit.steps.len(), 4);
        assert_eq!(crate::change_plan::fingerprint(&source_path)?, source);
        crate::sequence_plan::apply(
            source_root.path(),
            output_root.path(),
            None,
            "translated.vpx",
            &sequence,
            |_| Ok(()),
        )?;

        let output_path = output_root.path().join("translated.vpx");
        let mut output = vpin::vpx::open(&output_path)?;
        let items = output.read_gameitems()?;
        let GameItemEnum::Primitive(primitive) = &items[0] else {
            bail!("Expected a primitive");
        };
        let GameItemEnum::HitTarget(hit_target) = &items[1] else {
            bail!("Expected a hit target");
        };
        assert_eq!((primitive.position.x, primitive.position.y), (125.0, 185.0));
        assert_eq!(
            (hit_target.position.x, hit_target.position.y),
            (325.0, 385.0)
        );
        assert_eq!(
            crate::apply_property::read_item_at(&output_path, 2)?,
            crate::apply_property::read_item_at(&source_path, 2)?
        );
        assert_eq!(crate::change_plan::fingerprint(&source_path)?, source);

        let mut rotated = edit.clone();
        rotated.transform = Transform::Rotate {
            pivot_x: 0.0,
            pivot_y: 0.0,
            degrees: 90.0,
        };
        let rotated = plan(&source_path, "source.vpx", &rotated)?;
        assert_eq!(rotated.edit.steps.len(), 4);
        let rotation_values = rotated
            .edit
            .steps
            .iter()
            .map(|step| {
                let crate::sequence_plan::Step::ObjectProperty(property) = step else {
                    panic!("Expected typed center updates");
                };
                property.new_value
            })
            .collect::<Vec<_>>();
        assert_eq!(rotation_values, [-200.0, 100.0, -400.0, 300.0]);

        let mut scaled = edit;
        scaled.transform = Transform::Scale {
            pivot_x: 0.0,
            pivot_y: 0.0,
            factor_x: 2.0,
            factor_y: 0.5,
        };
        let scaled = plan(&source_path, "source.vpx", &scaled)?;
        let scale_values = scaled
            .edit
            .steps
            .iter()
            .map(|step| {
                let crate::sequence_plan::Step::ObjectProperty(property) = step else {
                    panic!("Expected typed center updates");
                };
                property.new_value
            })
            .collect::<Vec<_>>();
        assert_eq!(scale_values, [200.0, 100.0, 600.0, 200.0]);
        assert_eq!(crate::change_plan::fingerprint(&source_path)?, source);
        Ok(())
    }

    #[test]
    fn alignment_uses_selected_reference_and_preserves_other_point_values() -> Result<()> {
        let source_root = tempfile::tempdir()?;
        let output_root = tempfile::tempdir()?;
        let source_path = source_root.path().join("source.vpx");
        vpin::vpx::new_minimal_vpx(&source_path)?;
        let mut table = vpin::vpx::read(&source_path)?;
        let mut first = wall("First", 0.0);
        let mut second = wall("Second", 30.0);
        let third = wall("Third", 60.0);
        if let GameItemEnum::Wall(value) = &mut first {
            value.drag_points[0].z = 17.0;
        }
        if let GameItemEnum::Wall(value) = &mut second {
            value.drag_points[0].z = 23.0;
        }
        table.add_game_item(first);
        table.add_game_item(second);
        table.add_game_item(third);
        vpin::vpx::write(&source_path, &table)?;
        let source = crate::change_plan::fingerprint(&source_path)?;
        let edit = Edit {
            expected_source_sha256: source.sha256,
            selection: vec![
                Selection {
                    index: 1,
                    expected_name: "Second".into(),
                },
                Selection {
                    index: 2,
                    expected_name: "Third".into(),
                },
            ],
            transform: Transform::Align {
                reference_index: 0,
                expected_reference_name: "First".into(),
                axis: AlignmentAxis::X,
                edge: AlignmentEdge::Min,
            },
        };
        let plan = plan(&source_path, "source.vpx", &edit)?;
        assert_eq!(plan.edit.steps.len(), 2);
        crate::sequence_plan::apply(
            source_root.path(),
            output_root.path(),
            None,
            "aligned.vpx",
            &plan,
            |_| Ok(()),
        )?;
        let output_path = output_root.path().join("aligned.vpx");
        let mut output = vpin::vpx::open(&output_path)?;
        let items = output.read_gameitems()?;
        let (GameItemEnum::Wall(first), GameItemEnum::Wall(second)) = (&items[0], &items[1]) else {
            bail!("Expected wall items");
        };
        assert_eq!(first.drag_points[0].x, second.drag_points[0].x);
        assert_eq!(first.drag_points[0].z, 17.0);
        assert_eq!(second.drag_points[0].z, 23.0);
        Ok(())
    }

    #[test]
    fn refuses_ambiguous_stale_and_unsupported_group_selections() -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("source.vpx");
        vpin::vpx::new_minimal_vpx(&path)?;
        let mut table = vpin::vpx::read(&path)?;
        table.add_game_item(wall("First", 0.0));
        table.add_game_item(wall("First", 30.0));
        vpin::vpx::write(&path, &table)?;
        let source = crate::change_plan::fingerprint(&path)?;
        let edit = Edit {
            expected_source_sha256: source.sha256,
            selection: vec![
                Selection {
                    index: 0,
                    expected_name: "First".into(),
                },
                Selection {
                    index: 1,
                    expected_name: "First".into(),
                },
            ],
            transform: Transform::Translate {
                delta_x: 1.0,
                delta_y: 1.0,
            },
        };
        assert!(plan(&path, "source.vpx", &edit).is_err());
        let mut stale = edit.clone();
        stale.expected_source_sha256 = "stale".into();
        assert!(plan(&path, "source.vpx", &stale).is_err());

        let unsupported_root = tempfile::tempdir()?;
        let unsupported_path = unsupported_root.path().join("unsupported.vpx");
        vpin::vpx::new_minimal_vpx(&unsupported_path)?;
        let mut table = vpin::vpx::read(&unsupported_path)?;
        table.add_game_item(wall("Wall", 0.0));
        let mut textbox = vpin::vpx::gameitem::textbox::TextBox::default();
        textbox.name = "TextBox".into();
        table.add_game_item(GameItemEnum::TextBox(textbox));
        vpin::vpx::write(&unsupported_path, &table)?;
        let unsupported_source = crate::change_plan::fingerprint(&unsupported_path)?;
        let unsupported = Edit {
            expected_source_sha256: unsupported_source.sha256,
            selection: vec![
                Selection {
                    index: 0,
                    expected_name: "Wall".into(),
                },
                Selection {
                    index: 1,
                    expected_name: "TextBox".into(),
                },
            ],
            transform: Transform::Translate {
                delta_x: 1.0,
                delta_y: 1.0,
            },
        };
        assert!(plan(&unsupported_path, "unsupported.vpx", &unsupported).is_err());
        Ok(())
    }
}
