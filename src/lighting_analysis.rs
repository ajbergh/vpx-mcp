use crate::change_plan::{self, Fingerprint};
use crate::references::{self, Kind};
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};
use vpin::vpx::{self, gameitem::GameItemEnum};

const MAX_STATE_GROUPS: usize = 100;
const MAX_GROUP_MEMBERS: usize = 50;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct NumericSummary {
    pub count: usize,
    pub minimum: Option<f32>,
    pub median: Option<f32>,
    pub maximum: Option<f32>,
}

#[derive(Debug, Default)]
struct Samples(Vec<f32>);

impl Samples {
    fn add(&mut self, value: f32) {
        if value.is_finite() {
            self.0.push(value);
        }
    }

    fn summary(&self) -> NumericSummary {
        let mut values = self.0.clone();
        values.sort_by(f32::total_cmp);
        let median = match values.len() {
            0 => None,
            count if count % 2 == 1 => Some(values[count / 2]),
            count => {
                let lower = f64::from(values[count / 2 - 1]);
                let upper = f64::from(values[count / 2]);
                Some(((lower + upper) / 2.0) as f32)
            }
        };
        NumericSummary {
            count: values.len(),
            minimum: values.first().copied(),
            median,
            maximum: values.last().copied(),
        }
    }
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct LightingRoleProfile {
    pub role: String,
    pub visible_peers: usize,
    pub intensity: NumericSummary,
    pub falloff_radius: NumericSummary,
    pub falloff_power: NumericSummary,
    pub proposed_intensity: Option<f32>,
    pub proposed_falloff_radius: Option<f32>,
    pub proposed_falloff_power: Option<f32>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct StateSourceGroup {
    pub state_source: String,
    pub state_source_truncated: bool,
    pub light_count: usize,
    pub member_indices: Vec<usize>,
    pub member_names: Vec<String>,
    pub member_names_truncated: usize,
    pub members_truncated: bool,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct Inventory {
    pub lights: usize,
    pub visible_lights: usize,
    pub backglass_lights: usize,
    pub bulb_lights: usize,
    pub lights_reflecting_on_ball: usize,
    pub lights_with_state_source: usize,
    pub flashers: usize,
    pub visible_flashers: usize,
    pub flashers_with_light_map: usize,
    pub flashers_with_image_a: usize,
    pub flashers_with_image_b: usize,
    pub flashers_display_texture: usize,
    pub flashers_dmd: usize,
    pub primitives: usize,
    pub visible_primitives: usize,
    pub primitives_with_static_rendering: usize,
    pub primitives_using_3d_mesh: usize,
    pub primitives_with_image: usize,
    pub primitives_with_material: usize,
    pub primitives_with_normal_map: usize,
    pub primitives_with_light_map: usize,
    pub reflection_enabled_primitives: usize,
    pub primitives_with_reflection_probe: usize,
    pub primitives_with_refraction_probe: usize,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct MissingRenderingReferences {
    pub images: usize,
    pub materials: usize,
    pub image_groups: Vec<references::MissingReferenceGroup>,
    pub material_groups: Vec<references::MissingReferenceGroup>,
    pub image_groups_truncated: bool,
    pub material_groups_truncated: bool,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct Report {
    pub schema_version: u32,
    pub source: Fingerprint,
    pub target_profile: String,
    pub inventory: Inventory,
    pub missing_rendering_references: MissingRenderingReferences,
    pub desktop_heuristic_basis: String,
    pub desktop_heuristic_unvalidated: bool,
    pub desktop_role_profiles: Vec<LightingRoleProfile>,
    pub shared_state_sources: Vec<StateSourceGroup>,
    pub shared_state_sources_truncated: bool,
    pub limitations: Vec<String>,
}

fn missing_rendering_references(path: &Path) -> Result<MissingRenderingReferences> {
    let images = references::missing_summary(path, Kind::Image)?;
    let materials = references::missing_summary(path, Kind::Material)?;
    Ok(MissingRenderingReferences {
        images: images.matching_edges,
        materials: materials.matching_edges,
        image_groups: images.groups,
        material_groups: materials.groups,
        image_groups_truncated: images.groups_truncated,
        material_groups_truncated: materials.groups_truncated,
    })
}

#[derive(Default)]
struct RoleSamples {
    visible_peers: usize,
    intensity: Samples,
    falloff_radius: Samples,
    falloff_power: Samples,
}

impl RoleSamples {
    fn profile(&self, role: String) -> LightingRoleProfile {
        let intensity = self.intensity.summary();
        let falloff_radius = self.falloff_radius.summary();
        let falloff_power = self.falloff_power.summary();
        let enough_peers = self.visible_peers >= 3;
        LightingRoleProfile {
            role,
            visible_peers: self.visible_peers,
            proposed_intensity: (enough_peers && intensity.count >= 3)
                .then_some(intensity.median)
                .flatten(),
            proposed_falloff_radius: (enough_peers && falloff_radius.count >= 3)
                .then_some(falloff_radius.median)
                .flatten(),
            proposed_falloff_power: (enough_peers && falloff_power.count >= 3)
                .then_some(falloff_power.median)
                .flatten(),
            intensity,
            falloff_radius,
            falloff_power,
        }
    }
}

pub fn analyze(path: &Path) -> Result<Report> {
    let source = change_plan::fingerprint(path)?;
    let mut file = vpx::open(path).context("Cannot open VPX")?;
    let items = file.read_gameitems()?;
    let missing_rendering_references = missing_rendering_references(path)?;

    let mut inventory = Inventory {
        lights: 0,
        visible_lights: 0,
        backglass_lights: 0,
        bulb_lights: 0,
        lights_reflecting_on_ball: 0,
        lights_with_state_source: 0,
        flashers: 0,
        visible_flashers: 0,
        flashers_with_light_map: 0,
        flashers_with_image_a: 0,
        flashers_with_image_b: 0,
        flashers_display_texture: 0,
        flashers_dmd: 0,
        primitives: 0,
        visible_primitives: 0,
        primitives_with_static_rendering: 0,
        primitives_using_3d_mesh: 0,
        primitives_with_image: 0,
        primitives_with_material: 0,
        primitives_with_normal_map: 0,
        primitives_with_light_map: 0,
        reflection_enabled_primitives: 0,
        primitives_with_reflection_probe: 0,
        primitives_with_refraction_probe: 0,
    };
    let mut role_samples: BTreeMap<(bool, bool), RoleSamples> = BTreeMap::new();
    let mut state_sources: BTreeMap<String, Vec<(usize, String)>> = BTreeMap::new();

    for (index, item) in items.iter().enumerate() {
        match item {
            GameItemEnum::Light(light) => {
                inventory.lights += 1;
                inventory.visible_lights += usize::from(light.visible == Some(true));
                inventory.backglass_lights += usize::from(light.is_backglass);
                inventory.bulb_lights += usize::from(light.is_bulb_light);
                inventory.lights_reflecting_on_ball += usize::from(light.show_reflection_on_ball);
                if let Some(state_source) = light
                    .state_src_link
                    .as_deref()
                    .filter(|value| !value.trim().is_empty())
                {
                    inventory.lights_with_state_source += 1;
                    state_sources
                        .entry(state_source.to_ascii_lowercase())
                        .or_default()
                        .push((index, item.name().to_owned()));
                }
                if light.visible == Some(true) {
                    let samples = role_samples
                        .entry((light.is_backglass, light.is_bulb_light))
                        .or_default();
                    samples.visible_peers += 1;
                    samples.intensity.add(light.intensity);
                    samples.falloff_radius.add(light.falloff_radius);
                    samples.falloff_power.add(light.falloff_power);
                }
            }
            GameItemEnum::Flasher(flasher) => {
                inventory.flashers += 1;
                inventory.visible_flashers += usize::from(flasher.is_visible);
                inventory.flashers_with_light_map +=
                    usize::from(flasher.light_map.as_deref().is_some_and(|s| !s.is_empty()));
                inventory.flashers_with_image_a += usize::from(!flasher.image_a.trim().is_empty());
                inventory.flashers_with_image_b += usize::from(!flasher.image_b.trim().is_empty());
                inventory.flashers_display_texture += usize::from(flasher.display_texture);
                inventory.flashers_dmd += usize::from(flasher.is_dmd == Some(true));
            }
            GameItemEnum::Primitive(primitive) => {
                inventory.primitives += 1;
                inventory.visible_primitives += usize::from(primitive.is_visible);
                inventory.primitives_with_static_rendering +=
                    usize::from(primitive.static_rendering);
                inventory.primitives_using_3d_mesh += usize::from(primitive.use_3d_mesh);
                inventory.primitives_with_image += usize::from(!primitive.image.trim().is_empty());
                inventory.primitives_with_material +=
                    usize::from(!primitive.material.trim().is_empty());
                inventory.primitives_with_normal_map += usize::from(
                    primitive
                        .normal_map
                        .as_deref()
                        .is_some_and(|s| !s.is_empty()),
                );
                inventory.primitives_with_light_map += usize::from(
                    primitive
                        .light_map
                        .as_deref()
                        .is_some_and(|s| !s.is_empty()),
                );
                inventory.reflection_enabled_primitives +=
                    usize::from(primitive.is_reflection_enabled == Some(true));
                inventory.primitives_with_reflection_probe += usize::from(
                    primitive
                        .reflection_probe
                        .as_deref()
                        .is_some_and(|s| !s.is_empty()),
                );
                inventory.primitives_with_refraction_probe += usize::from(
                    primitive
                        .refraction_probe
                        .as_deref()
                        .is_some_and(|s| !s.is_empty()),
                );
            }
            _ => {}
        }
    }

    if change_plan::fingerprint(path)? != source {
        bail!("Source changed during lighting analysis");
    }
    let desktop_role_profiles = role_samples
        .into_iter()
        .map(|((backglass, bulb), samples)| {
            let role = match (backglass, bulb) {
                (true, true) => "backglass_bulb",
                (true, false) => "backglass_non_bulb",
                (false, true) => "playfield_bulb",
                (false, false) => "playfield_non_bulb",
            };
            samples.profile(role.into())
        })
        .collect();
    let mut shared_state_sources = Vec::new();
    let mut shared_state_sources_truncated = false;
    for (state_source, members) in state_sources {
        if members.len() < 2 {
            continue;
        }
        if shared_state_sources.len() == MAX_STATE_GROUPS {
            shared_state_sources_truncated = true;
            break;
        }
        let light_count = members.len();
        let members_truncated = members.len() > MAX_GROUP_MEMBERS;
        let retained = members.into_iter().take(MAX_GROUP_MEMBERS);
        let mut member_indices = Vec::new();
        let mut member_names = Vec::new();
        let mut member_names_truncated = 0;
        for (index, name) in retained {
            member_indices.push(index);
            let mut end = name.len().min(256);
            while !name.is_char_boundary(end) {
                end -= 1;
            }
            if end < name.len() {
                member_names_truncated += 1;
            }
            member_names.push(name[..end].to_owned());
        }
        let mut state_source_end = state_source.len().min(256);
        while !state_source.is_char_boundary(state_source_end) {
            state_source_end -= 1;
        }
        shared_state_sources.push(StateSourceGroup {
            state_source: state_source[..state_source_end].to_owned(),
            state_source_truncated: state_source_end < state_source.len(),
            light_count,
            member_indices,
            member_names,
            member_names_truncated,
            members_truncated,
        });
    }

    Ok(Report {
        schema_version: 4,
        source,
        target_profile: "VPX 10.8 desktop".into(),
        inventory,
        missing_rendering_references,
        desktop_heuristic_basis: "For each visible playfield/backglass and bulb/non-bulb role, propose the median stored light intensity and falloff values when at least three peers are present.".into(),
        desktop_heuristic_unvalidated: true,
        desktop_role_profiles,
        shared_state_sources,
        shared_state_sources_truncated,
        limitations: vec![
            "Median values are heuristic review candidates derived from the same table, not a validated lighting preset or visual-quality target.".into(),
            "Object roles, switch logic, GI intent, textures, material interactions and renderer output cannot be established from these fields alone.".into(),
            "Shared state-source names identify stored links only; they do not prove General Illumination behavior.".into(),
            "Reflection flags and light-map references are stored settings, not proof of shadow or reflection rendering.".into(),
            "Missing image/material reference counts and source/relation groups cover static stored links that did not resolve in their catalogs; dynamic references are outside the count.".into(),
            "No screenshot is rendered, no table script is executed, and the source is not modified.".into(),
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use vpin::vpx::gameitem::{flasher::Flasher, light::Light, primitive::Primitive};

    #[test]
    fn reports_desktop_peer_medians_and_shared_state_sources_read_only() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("lighting.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        for (name, intensity, radius) in [
            ("GILeft", 10.0, 100.0),
            ("GICenter", 20.0, 200.0),
            ("GIRight", 30.0, 300.0),
        ] {
            let mut light = Light::default();
            light.name = name.into();
            light.visible = Some(true);
            light.intensity = intensity;
            light.falloff_radius = radius;
            light.falloff_power = 2.0;
            light.state_src_link = Some("GIState".into());
            table.add_game_item(GameItemEnum::Light(light));
        }
        let mut flasher = Flasher::default();
        flasher.name = "ImageFlasher".into();
        flasher.image_a = "FlashA".into();
        flasher.image_b = "FlashB".into();
        flasher.display_texture = true;
        flasher.is_dmd = Some(true);
        table.add_game_item(GameItemEnum::Flasher(flasher));

        let mut primitive = Primitive::default();
        primitive.name = "StaticPrimitive".into();
        primitive.is_visible = true;
        primitive.static_rendering = true;
        primitive.use_3d_mesh = true;
        primitive.image = "PrimitiveImage".into();
        primitive.material = "PrimitiveMaterial".into();
        primitive.normal_map = Some("NormalMap".into());
        primitive.light_map = Some("LightMap".into());
        table.add_game_item(GameItemEnum::Primitive(Box::new(primitive)));
        vpx::write(&path, &table)?;
        let before = change_plan::fingerprint(&path)?;

        let report = analyze(&path)?;

        assert_eq!(report.source, before);
        assert_eq!(report.target_profile, "VPX 10.8 desktop");
        assert!(report.desktop_heuristic_unvalidated);
        assert_eq!(report.inventory.lights, 3);
        assert_eq!(report.inventory.visible_lights, 3);
        assert_eq!(report.schema_version, 4);
        assert_eq!(report.inventory.flashers_with_image_a, 1);
        assert_eq!(report.inventory.flashers_with_image_b, 1);
        assert_eq!(report.inventory.flashers_display_texture, 1);
        assert_eq!(report.inventory.flashers_dmd, 1);
        assert_eq!(report.inventory.visible_primitives, 1);
        assert_eq!(report.inventory.primitives_with_static_rendering, 1);
        assert_eq!(report.inventory.primitives_using_3d_mesh, 1);
        assert_eq!(report.inventory.primitives_with_image, 1);
        assert_eq!(report.inventory.primitives_with_material, 1);
        assert_eq!(report.inventory.primitives_with_normal_map, 1);
        assert_eq!(report.inventory.primitives_with_light_map, 1);
        let playfield = report
            .desktop_role_profiles
            .iter()
            .find(|profile| profile.role == "playfield_non_bulb")
            .context("Playfield non-bulb profile missing")?;
        assert_eq!(playfield.proposed_intensity, Some(20.0));
        assert_eq!(playfield.proposed_falloff_radius, Some(200.0));
        assert_eq!(playfield.proposed_falloff_power, Some(2.0));
        assert_eq!(report.shared_state_sources.len(), 1);
        assert_eq!(report.shared_state_sources[0].state_source, "gistate");
        assert_eq!(report.shared_state_sources[0].light_count, 3);
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }

    #[test]
    fn reports_unresolved_stored_image_and_material_references_read_only() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("rendering-references.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        let mut primitive = Primitive::default();
        primitive.name = "UnresolvedPrimitive".into();
        primitive.image = "MissingTexture".into();
        primitive.material = "MissingMaterial".into();
        table.add_game_item(GameItemEnum::Primitive(Box::new(primitive)));
        vpx::write(&path, &table)?;
        let before = change_plan::fingerprint(&path)?;

        let report = analyze(&path)?;

        assert_eq!(report.schema_version, 4);
        assert_eq!(report.missing_rendering_references.images, 1);
        assert_eq!(report.missing_rendering_references.materials, 1);
        assert_eq!(report.missing_rendering_references.image_groups.len(), 1);
        assert_eq!(
            report.missing_rendering_references.image_groups[0].source_kind,
            "game_item"
        );
        assert_eq!(
            report.missing_rendering_references.image_groups[0].relation,
            "image"
        );
        assert_eq!(report.missing_rendering_references.image_groups[0].count, 1);
        assert_eq!(report.missing_rendering_references.material_groups.len(), 1);
        assert_eq!(
            report.missing_rendering_references.material_groups[0].relation,
            "material"
        );
        assert_eq!(
            report.missing_rendering_references.material_groups[0].count,
            1
        );
        assert_eq!(report.source, before);
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }

    #[test]
    fn no_median_preset_candidate_is_proposed_for_fewer_than_three_peers() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("lighting.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        let mut light = Light::default();
        light.name = "Single".into();
        light.visible = Some(true);
        table.add_game_item(GameItemEnum::Light(light));
        vpx::write(&path, &table)?;

        let report = analyze(&path)?;
        assert_eq!(report.desktop_role_profiles.len(), 1);
        assert_eq!(report.desktop_role_profiles[0].visible_peers, 1);
        assert_eq!(report.desktop_role_profiles[0].proposed_intensity, None);
        assert_eq!(report.missing_rendering_references.images, 0);
        assert_eq!(report.missing_rendering_references.materials, 0);
        assert!(report.missing_rendering_references.image_groups.is_empty());
        assert!(
            report
                .missing_rendering_references
                .material_groups
                .is_empty()
        );
        Ok(())
    }
}
