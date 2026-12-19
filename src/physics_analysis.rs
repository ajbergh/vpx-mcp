use crate::{
    assets::{self, AssetQuery, PhysicsRow, TableSettings},
    change_plan::{self, Fingerprint},
    object_properties,
};
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};
use vpin::vpx;

const PAGE_SIZE: usize = 100;
const MAX_FRAMEWORK_CANDIDATES: usize = 100;

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct NumericSummary {
    pub finite_values: usize,
    pub minimum: Option<f32>,
    pub median: Option<f32>,
    pub maximum: Option<f32>,
}

#[derive(Debug, Default)]
struct Samples(Vec<f32>);

impl Samples {
    fn add(&mut self, value: Option<f32>) {
        if let Some(value) = value.filter(|value| value.is_finite()) {
            self.0.push(value);
        }
    }

    fn summary(&self) -> NumericSummary {
        let mut values = self.0.clone();
        values.sort_by(f32::total_cmp);
        let median = match values.len() {
            0 => None,
            count if count % 2 == 1 => Some(values[count / 2]),
            count => Some(
                ((f64::from(values[count / 2 - 1]) + f64::from(values[count / 2])) / 2.0) as f32,
            ),
        };
        NumericSummary {
            finite_values: values.len(),
            minimum: values.first().copied(),
            median,
            maximum: values.last().copied(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct PhysicsMaterialSummary {
    pub source: String,
    pub count: usize,
    pub elasticity: NumericSummary,
    pub elasticity_falloff: NumericSummary,
    pub friction: NumericSummary,
    pub scatter_angle_deg: NumericSummary,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct ObjectPhysicsCount {
    pub item_type: String,
    pub count: usize,
    pub objects_with_overrides: usize,
    pub objects_with_explicit_physics_material: usize,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct FrameworkCandidate {
    pub family: String,
    pub matched_term: String,
    pub line: usize,
    pub evidence: String,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Report {
    pub schema_version: u32,
    pub source: Fingerprint,
    pub table_settings: TableSettings,
    pub physics_materials: PhysicsMaterialSummary,
    pub object_physics: Vec<ObjectPhysicsCount>,
    pub items_total: usize,
    pub items_with_physics_properties: usize,
    pub items_with_physics_overrides: usize,
    pub items_with_explicit_physics_material: usize,
    pub framework_candidates: Vec<FrameworkCandidate>,
    pub framework_candidates_total: usize,
    pub framework_candidates_truncated: bool,
    pub limitations: Vec<String>,
}

#[derive(Default)]
struct ObjectCounts {
    count: usize,
    objects_with_overrides: usize,
    objects_with_explicit_physics_material: usize,
}

fn physics_materials(path: &Path) -> Result<PhysicsMaterialSummary> {
    let mut cursor = Some(0);
    let mut source = None;
    let mut count = 0usize;
    let mut elasticity = Samples::default();
    let mut elasticity_falloff = Samples::default();
    let mut friction = Samples::default();
    let mut scatter_angle_deg = Samples::default();
    while let Some(start_index) = cursor {
        let page = assets::physics_materials(
            path,
            &AssetQuery {
                start_index: Some(start_index),
                limit: Some(PAGE_SIZE),
                ..Default::default()
            },
        )?;
        if page.next_index.is_some_and(|next| next <= start_index) {
            bail!("Physics material pagination did not advance");
        }
        if source
            .as_ref()
            .is_some_and(|current| current != &page.source)
        {
            bail!("Physics material representation changed during analysis");
        }
        source = Some(page.source);
        for PhysicsRow {
            elasticity: material_elasticity,
            elasticity_falloff: material_falloff,
            friction: material_friction,
            scatter_angle_deg: material_scatter,
            ..
        } in page.entries
        {
            count += 1;
            elasticity.add(material_elasticity);
            elasticity_falloff.add(material_falloff);
            friction.add(material_friction);
            scatter_angle_deg.add(material_scatter);
        }
        cursor = page.next_index;
    }
    Ok(PhysicsMaterialSummary {
        source: source.unwrap_or_else(|| "unavailable".into()),
        count,
        elasticity: elasticity.summary(),
        elasticity_falloff: elasticity_falloff.summary(),
        friction: friction.summary(),
        scatter_angle_deg: scatter_angle_deg.summary(),
    })
}

fn framework_matches(script: &str) -> (Vec<FrameworkCandidate>, usize) {
    let terms = [
        ("nfozzy_physics", "nfozzy"),
        ("nfozzy_physics", "flipperpolarity"),
        ("nfozzy_physics", "flippernudge"),
        ("fleep_sound", "fleep"),
        ("flipper_correction", "flippercorrection"),
        ("rubber_dampening", "rubberdampen"),
        ("dynamic_ball_shadows", "dynamicballshadows"),
        ("rolling_sound", "rollingsound"),
        ("drop_sound", "dropsound"),
    ];
    let mut candidates = Vec::new();
    let mut total = 0usize;
    for (line_index, line) in script.lines().enumerate() {
        let lowered = line.to_ascii_lowercase();
        for (family, term) in terms {
            if lowered.contains(term) {
                total += 1;
                if candidates.len() < MAX_FRAMEWORK_CANDIDATES {
                    candidates.push(FrameworkCandidate {
                        family: family.into(),
                        matched_term: term.into(),
                        line: line_index + 1,
                        evidence: "literal case-insensitive line match; may occur in comments or unrelated code".into(),
                    });
                }
            }
        }
    }
    (candidates, total)
}

pub fn analyze(path: &Path) -> Result<Report> {
    let source = change_plan::fingerprint(path)?;
    let table_settings = assets::settings(path)?;
    let physics_materials = physics_materials(path)?;
    let mut file = vpx::open(path).context("Cannot open VPX")?;
    let items = file.read_gameitems()?;
    let script = file.read_gamedata()?.code.string;
    let mut object_counts: BTreeMap<String, ObjectCounts> = BTreeMap::new();
    let mut items_with_physics_properties = 0usize;
    let mut items_with_physics_overrides = 0usize;
    let mut items_with_explicit_physics_material = 0usize;
    for (index, item) in items.iter().enumerate() {
        let properties = object_properties::properties(index, item);
        let Some(physics) = properties.properties.get("physics") else {
            continue;
        };
        items_with_physics_properties += 1;
        let overrides = physics
            .get("overwrite_physics")
            .and_then(serde_json::Value::as_bool)
            == Some(true)
            || physics
                .get("override_physics")
                .and_then(serde_json::Value::as_u64)
                .is_some_and(|value| value != 0);
        let explicit_material = properties
            .properties
            .get("references")
            .and_then(|references| references.get("physics_material"))
            .and_then(serde_json::Value::as_str)
            .is_some_and(|name| !name.is_empty());
        let counts = object_counts
            .entry(item.type_name().to_ascii_lowercase())
            .or_default();
        counts.count += 1;
        counts.objects_with_overrides += usize::from(overrides);
        counts.objects_with_explicit_physics_material += usize::from(explicit_material);
        items_with_physics_overrides += usize::from(overrides);
        items_with_explicit_physics_material += usize::from(explicit_material);
    }
    let (framework_candidates, framework_candidates_total) = framework_matches(&script);
    if change_plan::fingerprint(path)? != source {
        bail!("Source changed during physics analysis");
    }
    let object_physics = object_counts
        .into_iter()
        .map(
            |(
                item_type,
                ObjectCounts {
                    count,
                    objects_with_overrides,
                    objects_with_explicit_physics_material,
                },
            )| ObjectPhysicsCount {
                item_type,
                count,
                objects_with_overrides,
                objects_with_explicit_physics_material,
            },
        )
        .collect();
    Ok(Report {
        schema_version: 1,
        source,
        table_settings,
        physics_materials,
        object_physics,
        items_total: items.len(),
        items_with_physics_properties,
        items_with_physics_overrides,
        items_with_explicit_physics_material,
        framework_candidates,
        framework_candidates_truncated: framework_candidates_total > MAX_FRAMEWORK_CANDIDATES,
        framework_candidates_total,
        limitations: vec![
            "Table settings and material ranges are stored values, not recommended physics targets.".into(),
            "Framework candidates are literal line matches only; they may occur in comments, helper names or unrelated code and do not prove integration.".into(),
            "Dynamic references, external scripts and framework behavior are not resolved.".into(),
            "Geometry, ball motion, gameplay behavior and runtime equivalence are not simulated or certified.".into(),
            "No table script is executed and the source is not modified.".into(),
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use vpin::vpx::gameitem::{GameItemEnum, rubber::Rubber};

    #[test]
    fn reports_stored_physics_coverage_and_literal_framework_candidates_read_only() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("physics.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        let mut rubber = Rubber::default();
        rubber.name = "Rubber1".into();
        rubber.physics_material = Some("RubberPhysics".into());
        rubber.overwrite_physics = Some(true);
        table.add_game_item(GameItemEnum::Rubber(rubber));
        table.set_script(
            "' Fleep is mentioned in a comment\r\nSub FlipperCorrection()\r\nEnd Sub\r\n".into(),
        );
        vpx::write(&path, &table)?;
        let before = change_plan::fingerprint(&path)?;

        let report = analyze(&path)?;

        assert_eq!(report.source, before);
        assert_eq!(report.items_total, 1);
        assert_eq!(report.items_with_physics_properties, 1);
        assert_eq!(report.items_with_physics_overrides, 1);
        assert_eq!(report.items_with_explicit_physics_material, 1);
        assert_eq!(report.physics_materials.count, 0);
        assert_eq!(report.framework_candidates_total, 2);
        assert_eq!(report.framework_candidates[0].family, "fleep_sound");
        assert_eq!(report.framework_candidates[0].line, 1);
        assert_eq!(report.framework_candidates[1].family, "flipper_correction");
        assert_eq!(report.framework_candidates[1].line, 2);
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }

    #[test]
    fn median_uses_finite_values_and_reports_missing_samples() {
        let mut samples = Samples::default();
        samples.add(Some(3.0));
        samples.add(None);
        samples.add(Some(f32::INFINITY));
        samples.add(Some(1.0));
        let summary = samples.summary();
        assert_eq!(summary.finite_values, 2);
        assert_eq!(summary.minimum, Some(1.0));
        assert_eq!(summary.median, Some(2.0));
        assert_eq!(summary.maximum, Some(3.0));
    }
}
