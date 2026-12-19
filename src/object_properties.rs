//! Explicit allowlist of stored object properties. Never serialize a whole mesh or game item.
use anyhow::{Context, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;
use vpin::vpx::{self, gameitem::GameItemEnum};

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct ObjectProperties {
    pub schema_version: u32,
    pub index: usize,
    pub name: String,
    pub item_type: String,
    /// False for object types not yet covered by the explicit property allowlist.
    pub properties_supported: bool,
    /// Stored values only. Optional absent and non-finite numeric fields are null.
    pub properties: Value,
    pub truncated: bool,
}

fn bounded(s: &str, truncated: &mut bool) -> String {
    let mut end = s.len().min(256);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    *truncated |= end < s.len();
    s[..end].to_owned()
}

pub(crate) fn properties(index: usize, item: &GameItemEnum) -> ObjectProperties {
    let mut truncated = false;
    let name = bounded(item.name(), &mut truncated);
    let props = match item {
        GameItemEnum::HitTarget(v) => json!({
            "geometry":{"position_vpu":[v.position.x,v.position.y,v.position.z],"size_vpu":[v.size.x,v.size.y,v.size.z],"rotation_z":v.rot_z},
            "physics":{"threshold":v.threshold,"elasticity":v.elasticity,"elasticity_falloff":v.elasticity_falloff,"friction":v.friction,"scatter":v.scatter,"drop_speed":v.drop_speed},
            "rendering":{"image":bounded(&v.image,&mut truncated),"material":bounded(&v.material,&mut truncated),"depth_bias":v.depth_bias},
            "flags":{"is_visible":v.is_visible,"is_collidable":v.is_collidable,"use_hit_event":v.use_hit_event,"is_reflection_enabled":v.is_reflection_enabled}
        }),
        GameItemEnum::Timer(v) => {
            json!({"geometry":{"center_vpu":[v.center.x,v.center.y],"backglass":v.backglass},
            "timer":{"enabled":v.timer.is_enabled,"interval_ms":v.timer.interval}})
        }
        GameItemEnum::TextBox(v) => {
            let alignment = match &v.align {
                vpin::vpx::gameitem::textbox::TextAlignment::Left => json!("left"),
                vpin::vpx::gameitem::textbox::TextAlignment::Center => json!("center"),
                vpin::vpx::gameitem::textbox::TextAlignment::Right => json!("right"),
                vpin::vpx::gameitem::textbox::TextAlignment::Other(value) => json!(value),
            };
            json!({
                "geometry":{"first_corner_backdrop":[v.ver1.x,v.ver1.y],"second_corner_backdrop":[v.ver2.x,v.ver2.y]},
                "rendering":{"text":bounded(&v.text,&mut truncated),"font_name":bounded(v.font.name(),&mut truncated),
                    "font_color_rgb":[v.font_color.r,v.font_color.g,v.font_color.b],
                    "background_color_rgb":[v.back_color.r,v.back_color.g,v.back_color.b],
                    "intensity_scale":v.intensity_scale,"alignment":alignment},
                "flags":{"transparent":v.is_transparent,"is_dmd":v.is_dmd},
                "timer":{"enabled":v.timer.is_enabled,"interval_ms":v.timer.interval}
            })
        }
        GameItemEnum::Decal(v) => {
            json!({"geometry":{"center_vpu":[v.center.x,v.center.y],"width":v.width,"height":v.height,"rotation":v.rotation,"backglass":v.backglass},
            "rendering":{"image":bounded(&v.image,&mut truncated),"material":bounded(&v.material,&mut truncated),"surface":bounded(&v.surface,&mut truncated)}})
        }
        GameItemEnum::Flipper(v) => json!({
            "geometry": {"center_vpu": [v.center.x, v.center.y],
                "base_radius": v.base_radius,
                "end_radius": v.end_radius,
                "flipper_radius_max": v.flipper_radius_max,
                "flipper_radius_min": v.flipper_radius_min,
                "height": v.height,
                "start_angle": v.start_angle,
                "end_angle": v.end_angle,
                "rubber_thickness": v.rubber_thickness,
                "rubber_height": v.rubber_height,
                "rubber_width": v.rubber_width,
                "rubber_thickness_int": v.rubber_thickness_int,
                "rubber_height_int": v.rubber_height_int,
                "rubber_width_int": v.rubber_width_int},
            "physics": {"mass": v.mass,
                "strength": v.strength,
                "return_": v.return_,
                "elasticity": v.elasticity,
                "elasticity_falloff": v.elasticity_falloff,
                "friction": v.friction,
                "ramp_up": v.ramp_up,
                "scatter": v.scatter,
                "torque_damping": v.torque_damping,
                "torque_damping_angle": v.torque_damping_angle,
                "override_physics": v.override_physics},
            "flags": {"is_enabled": v.is_enabled,
                "is_visible": v.is_visible,
                "is_reflection_enabled": v.is_reflection_enabled},
            "references": {"surface": bounded(&v.surface, &mut truncated),
                "material": bounded(&v.material, &mut truncated),
                "rubber_material": bounded(&v.rubber_material, &mut truncated),
                "image": v.image.as_deref().map(|s| bounded(s, &mut truncated))}
        }),
        GameItemEnum::Bumper(v) => json!({
            "geometry": {"center_vpu": [v.center.x, v.center.y],
                "radius": v.radius,
                "height_scale": v.height_scale,
                "orientation": v.orientation,
                "ring_drop_offset": v.ring_drop_offset},
            "physics": {"threshold": v.threshold,
                "force": v.force,
                "scatter": v.scatter,
                "ring_speed": v.ring_speed},
            "flags": {"is_cap_visible": v.is_cap_visible,
                "is_base_visible": v.is_base_visible,
                "is_ring_visible": v.is_ring_visible,
                "is_socket_visible": v.is_socket_visible,
                "hit_event": v.hit_event,
                "is_collidable": v.is_collidable,
                "is_reflection_enabled": v.is_reflection_enabled},
            "references": {"surface": bounded(&v.surface, &mut truncated),
                "cap_material": bounded(&v.cap_material, &mut truncated),
                "base_material": bounded(&v.base_material, &mut truncated),
                "socket_material": bounded(&v.socket_material, &mut truncated),
                "ring_material": v.ring_material.as_deref().map(|s| bounded(s, &mut truncated))}
        }),
        GameItemEnum::Light(v) => json!({
            "geometry": {"center_vpu": [v.center.x, v.center.y],
                "height": v.height,
                "falloff_radius": v.falloff_radius,
                "falloff_power": v.falloff_power,
                "mesh_radius": v.mesh_radius,
                "bulb_halo_height": v.bulb_halo_height,
                "drag_point_count": v.drag_points.len()},
            "rendering": {"state_u32": v.state_u32,
                "state": v.state,
                "blink_interval": v.blink_interval,
                "intensity": v.intensity,
                "transmission_scale": v.transmission_scale,
                "depth_bias": v.depth_bias,
                "fade_speed_up": v.fade_speed_up,
                "fade_speed_down": v.fade_speed_down,
                "bulb_modulate_vs_add": v.bulb_modulate_vs_add,
                "color_rgb": [v.color.r, v.color.g, v.color.b],
                "color2_rgb": [v.color2.r, v.color2.g, v.color2.b]},
            "flags": {"is_backglass": v.is_backglass,
                "is_bulb_light": v.is_bulb_light,
                "is_image_mode": v.is_image_mode,
                "show_bulb_mesh": v.show_bulb_mesh,
                "has_static_bulb_mesh": v.has_static_bulb_mesh,
                "show_reflection_on_ball": v.show_reflection_on_ball,
                "visible": v.visible},
            "references": {"surface": bounded(&v.surface, &mut truncated),
                "image": bounded(&v.image, &mut truncated),
                "blink_pattern": bounded(&v.blink_pattern, &mut truncated),
                "state_src_link": v.state_src_link.as_deref().map(|s| bounded(s, &mut truncated))}
        }),
        GameItemEnum::Flasher(v) => json!({
            "geometry": {"height": v.height,
                "pos_x": v.pos_x,
                "pos_y": v.pos_y,
                "rot_x": v.rot_x,
                "rot_y": v.rot_y,
                "rot_z": v.rot_z,
                "drag_point_count": v.drag_points.len()},
            "rendering": {"alpha": v.alpha,
                "modulate_vs_add": v.modulate_vs_add,
                "depth_bias": v.depth_bias,
                "filter_amount": v.filter_amount,
                "render_style": v.render_style,
                "glass_roughness": v.glass_roughness,
                "color_rgb": [v.color.r, v.color.g, v.color.b]},
            "flags": {"is_visible": v.is_visible,
                "is_dmd": v.is_dmd,
                "display_texture": v.display_texture,
                "backglass": v.backglass},
            "references": {"image_a": bounded(&v.image_a, &mut truncated),
                "image_b": bounded(&v.image_b, &mut truncated),
                "image_src_link": v.image_src_link.as_deref().map(|s| bounded(s, &mut truncated)),
                "light_map": v.light_map.as_deref().map(|s| bounded(s, &mut truncated)),
                "state_src_link": v.state_src_link.as_deref().map(|s| bounded(s, &mut truncated))}
        }),
        GameItemEnum::Primitive(v) => json!({
            "geometry": {"position_vpu": [v.position.x, v.position.y, v.position.z],
                "size_vpu": [v.size.x, v.size.y, v.size.z],
                "rot_and_tra": v.rot_and_tra,
                "sides": v.sides},
            "physics": {"threshold": v.threshold,
                "elasticity": v.elasticity,
                "elasticity_falloff": v.elasticity_falloff,
                "friction": v.friction,
                "scatter": v.scatter,
                "collision_reduction_factor": v.collision_reduction_factor,
                "overwrite_physics": v.overwrite_physics},
            "rendering": {"depth_bias": v.depth_bias,
                "alpha": v.alpha,
                "reflection_strength": v.reflection_strength,
                "refraction_thickness": v.refraction_thickness},
            "flags": {"is_visible": v.is_visible,
                "hit_event": v.hit_event,
                "is_collidable": v.is_collidable,
                "is_toy": v.is_toy,
                "use_3d_mesh": v.use_3d_mesh,
                "static_rendering": v.static_rendering,
                "is_reflection_enabled": v.is_reflection_enabled,
                "backfaces_enabled": v.backfaces_enabled},
            "mesh": {"num_vertices": v.num_vertices,
                "num_indices": v.num_indices,
                "compressed_vertices_len": v.compressed_vertices_len,
                "compressed_indices_len": v.compressed_indices_len,
                "compressed_vertex_payload_bytes": v.compressed_vertices_data.as_ref().map(Vec::len),
                "compressed_index_payload_bytes": v.compressed_indices_data.as_ref().map(Vec::len),
                "vertex_payload_bytes": v.vertices_data.as_ref().map(Vec::len),
                "index_payload_bytes": v.indices_data.as_ref().map(Vec::len)},
            "references": {"image": bounded(&v.image, &mut truncated),
                "material": bounded(&v.material, &mut truncated),
                "normal_map": v.normal_map.as_deref().map(|s| bounded(s, &mut truncated)),
                "physics_material": v.physics_material.as_deref().map(|s| bounded(s, &mut truncated)),
                "reflection_probe": v.reflection_probe.as_deref().map(|s| bounded(s, &mut truncated)),
                "refraction_probe": v.refraction_probe.as_deref().map(|s| bounded(s, &mut truncated)),
                "light_map": v.light_map.as_deref().map(|s| bounded(s, &mut truncated)),
                "state_src_link": v.state_src_link.as_deref().map(|s| bounded(s, &mut truncated))}
        }),
        GameItemEnum::Kicker(v) => json!({
            "geometry": {"center_vpu": [v.center.x, v.center.y],
                "radius": v.radius,
                "orientation": v.orientation,
                "hit_height": v.hit_height},
            "physics": {"scatter": v.scatter,
                "hit_accuracy": v.hit_accuracy},
            "flags": {"is_enabled": v.is_enabled,
                "fall_through": v.fall_through,
                "legacy_mode": v.legacy_mode},
            "references": {"material": bounded(&v.material, &mut truncated),
                "surface": bounded(&v.surface, &mut truncated)}
        }),
        GameItemEnum::Ramp(v) => json!({
            "geometry": {"height_bottom": v.height_bottom,
                "height_top": v.height_top,
                "width_bottom": v.width_bottom,
                "width_top": v.width_top,
                "left_wall_height": v.left_wall_height,
                "right_wall_height": v.right_wall_height,
                "left_wall_height_visible": v.left_wall_height_visible,
                "right_wall_height_visible": v.right_wall_height_visible,
                "wire_diameter": v.wire_diameter,
                "wire_distance_x": v.wire_distance_x,
                "wire_distance_y": v.wire_distance_y,
                "drag_point_count": v.drag_points.len()},
            "physics": {"threshold": v.threshold,
                "elasticity": v.elasticity,
                "friction": v.friction,
                "scatter": v.scatter,
                "overwrite_physics": v.overwrite_physics},
            "flags": {"hit_event": v.hit_event,
                "is_collidable": v.is_collidable,
                "is_visible": v.is_visible,
                "image_walls": v.image_walls,
                "is_reflection_enabled": v.is_reflection_enabled},
            "references": {"material": bounded(&v.material, &mut truncated),
                "image": bounded(&v.image, &mut truncated),
                "physics_material": v.physics_material.as_deref().map(|s| bounded(s, &mut truncated))}
        }),
        GameItemEnum::Rubber(v) => json!({
            "geometry": {"height": v.height,
                "hit_height": v.hit_height,
                "thickness": v.thickness,
                "rotation_x": v.rot_x,
                "rotation_y": v.rot_y,
                "rotation_z": v.rot_z,
                "drag_point_count": v.drag_points.len()},
            "physics": {"elasticity": v.elasticity,
                "elasticity_falloff": v.elasticity_falloff,
                "friction": v.friction,
                "scatter": v.scatter,
                "overwrite_physics": v.overwrite_physics},
            "flags": {"is_collidable": v.is_collidable},
            "references": {"image": bounded(&v.image, &mut truncated),
                "material": bounded(&v.material, &mut truncated),
                "physics_material": v.physics_material.as_deref().map(|s| bounded(s, &mut truncated))}
        }),
        GameItemEnum::Wall(v) => json!({
            "geometry": {"height_bottom": v.height_bottom,
                "height_top": v.height_top,
                "drag_point_count": v.drag_points.len()},
            "physics": {"threshold": v.threshold,
                "slingshot_force": v.slingshot_force,
                "slingshot_threshold": v.slingshot_threshold,
                "elasticity": v.elasticity,
                "elasticity_falloff": v.elasticity_falloff,
                "friction": v.friction,
                "scatter": v.scatter,
                "overwrite_physics": v.overwrite_physics},
            "flags": {"hit_event": v.hit_event,
                "is_droppable": v.is_droppable,
                "is_flipbook": v.is_flipbook,
                "is_bottom_solid": v.is_bottom_solid,
                "is_collidable": v.is_collidable,
                "display_texture": v.display_texture,
                "is_top_bottom_visible": v.is_top_bottom_visible,
                "slingshot_animation": v.slingshot_animation,
                "is_side_visible": v.is_side_visible,
                "is_reflection_enabled": v.is_reflection_enabled},
            "references": {"image": bounded(&v.image, &mut truncated),
                "side_image": bounded(&v.side_image, &mut truncated),
                "side_material": bounded(&v.side_material, &mut truncated),
                "top_material": bounded(&v.top_material, &mut truncated),
                "slingshot_material": bounded(&v.slingshot_material, &mut truncated),
                "physics_material": v.physics_material.as_deref().map(|s| bounded(s, &mut truncated))}
        }),
        GameItemEnum::Plunger(v) => json!({
            "geometry": {"center_vpu": [v.center.x, v.center.y],
                "width": v.width,
                "height": v.height,
                "z_adjust": v.z_adjust,
                "stroke": v.stroke,
                "park_position": v.park_position,
                "rod_diam": v.rod_diam,
                "ring_gap": v.ring_gap,
                "ring_diam": v.ring_diam,
                "ring_width": v.ring_width,
                "spring_diam": v.spring_diam,
                "spring_gauge": v.spring_gauge,
                "spring_loops": v.spring_loops,
                "spring_end_loops": v.spring_end_loops},
            "physics": {"speed_pull": v.speed_pull,
                "speed_fire": v.speed_fire,
                "mech_strength": v.mech_strength,
                "scatter_velocity": v.scatter_velocity,
                "momentum_xfer": v.momentum_xfer},
            "flags": {"is_mech_plunger": v.is_mech_plunger,
                "auto_plunger": v.auto_plunger,
                "is_visible": v.is_visible,
                "is_reflection_enabled": v.is_reflection_enabled},
            "references": {"material": bounded(&v.material, &mut truncated),
                "image": bounded(&v.image, &mut truncated),
                "surface": bounded(&v.surface, &mut truncated)}
        }),
        GameItemEnum::Spinner(v) => json!({
            "geometry": {"center_vpu": [v.center.x, v.center.y], "rotation": v.rotation,
                "height": v.height, "length": v.length, "angle_max": v.angle_max, "angle_min": v.angle_min},
            "physics": {"damping": v.damping, "elasticity": v.elasticity},
            "flags": {"is_visible": v.is_visible, "show_bracket": v.show_bracket,
                "is_reflection_enabled": v.is_reflection_enabled},
            "references": {"material": bounded(&v.material, &mut truncated),
                "image": bounded(&v.image, &mut truncated), "surface": bounded(&v.surface, &mut truncated)}
        }),
        GameItemEnum::Gate(v) => json!({
            "geometry": {"center_vpu": [v.center.x, v.center.y], "rotation": v.rotation,
                "height": v.height, "length": v.length, "angle_max": v.angle_max, "angle_min": v.angle_min},
            "physics": {"damping": v.damping, "elasticity": v.elasticity, "friction": v.friction,
                "gravity_factor": v.gravity_factor},
            "flags": {"is_visible": v.is_visible, "show_bracket": v.show_bracket,
                "is_collidable": v.is_collidable, "two_way": v.two_way,
                "is_reflection_enabled": v.is_reflection_enabled},
            "references": {"material": bounded(&v.material, &mut truncated),
                "surface": bounded(&v.surface, &mut truncated)}
        }),
        GameItemEnum::Trigger(v) => json!({
            "geometry": {"center_vpu": [v.center.x, v.center.y],
                "radius": v.radius,
                "rotation": v.rotation,
                "wire_thickness": v.wire_thickness,
                "scale_x": v.scale_x,
                "scale_y": v.scale_y,
                "hit_height": v.hit_height,
                "drag_point_count": v.drag_points.len()},
            "physics": {"anim_speed": v.anim_speed},
            "flags": {"is_visible": v.is_visible,
                "is_enabled": v.is_enabled,
                "is_reflection_enabled": v.is_reflection_enabled},
            "references": {"material": bounded(&v.material, &mut truncated),
                "surface": bounded(&v.surface, &mut truncated),
                "state_src_link": v.state_src_link.as_deref().map(|s| bounded(s, &mut truncated))}
        }),
        _ => Value::Null,
    };
    ObjectProperties {
        schema_version: 1,
        index,
        name,
        item_type: item.type_name(),
        properties_supported: !props.is_null(),
        properties: props,
        truncated,
    }
}

pub fn get(path: &Path, index: usize) -> Result<ObjectProperties> {
    let mut file = vpx::open(path).context("Cannot open VPX")?;
    let items = file.read_gameitems()?;
    let item = items.get(index).context("Game item index out of range")?;
    Ok(properties(index, item))
}

#[cfg(test)]
mod tests {
    use super::*;
    use vpin::vpx::gameitem::{
        flipper::Flipper, light::Light, primitive::Primitive, rubber::Rubber, textbox::TextBox,
    };

    #[test]
    fn flipper_geometry_physics_and_optional_values() {
        let mut v = Flipper::default();
        v.name = "Left".into();
        v.center.x = 12.0;
        v.strength = 42.0;
        v.scatter = None;
        v.friction = f32::NAN;
        v.surface = "é".repeat(200);
        let p = properties(3, &GameItemEnum::Flipper(v));
        assert_eq!(p.index, 3);
        assert_eq!(p.item_type, "Flipper");
        assert_eq!(p.properties["geometry"]["center_vpu"][0], json!(12.0));
        assert_eq!(p.properties["physics"]["strength"], json!(42.0));
        assert!(p.properties["physics"]["scatter"].is_null());
        assert!(p.properties["physics"]["friction"].is_null());
        assert!(p.truncated);
        assert_eq!(
            p.properties["references"]["surface"]
                .as_str()
                .unwrap()
                .len(),
            256
        );
    }

    #[test]
    fn primitive_mesh_is_metadata_only() {
        let mut p = Primitive::default();
        p.compressed_vertices_data = Some(vec![7; 4096]);
        p.num_vertices = Some(24);
        let result = properties(0, &GameItemEnum::Primitive(Box::new(p)));
        assert_eq!(result.properties["mesh"]["num_vertices"], json!(24));
        assert_eq!(
            result.properties["mesh"]["compressed_vertex_payload_bytes"],
            json!(4096)
        );
        assert!(
            result.properties["mesh"]
                .get("compressed_vertices_data")
                .is_none()
        );
        assert!(serde_json::to_vec(&result).unwrap().len() < 4096);
    }

    #[test]
    fn light_has_rgb_and_no_drag_point_payload() {
        let result = properties(0, &GameItemEnum::Light(Light::default()));
        assert_eq!(
            result.properties["rendering"]["color_rgb"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
        assert!(result.properties["geometry"].get("drag_points").is_none());
    }

    #[test]
    fn rubber_exposes_physics_geometry_and_references_without_control_points() {
        let mut rubber = Rubber::default();
        rubber.name = "OrbitRubber".into();
        rubber.height = 18.0;
        rubber.hit_height = Some(12.0);
        rubber.elasticity = 0.7;
        rubber.material = "RubberMaterial".into();
        rubber.physics_material = Some("RubberPhysics".into());

        let result = properties(4, &GameItemEnum::Rubber(rubber));

        assert!(result.properties_supported);
        assert_eq!(result.item_type, "Rubber");
        assert_eq!(result.properties["geometry"]["height"], json!(18.0));
        assert_eq!(result.properties["geometry"]["hit_height"], json!(12.0));
        assert_eq!(result.properties["physics"]["elasticity"], json!(0.7f32));
        assert_eq!(
            result.properties["references"]["physics_material"],
            json!("RubberPhysics")
        );
        assert!(result.properties["geometry"].get("drag_points").is_none());
        assert_eq!(result.properties["geometry"]["drag_point_count"], json!(0));
    }

    #[test]
    fn text_box_snapshot_exposes_bounded_display_and_backdrop_fields() {
        let mut textbox = TextBox::default();
        textbox.name = "Score".into();
        textbox.ver1.x = 25.0;
        textbox.ver1.y = 35.0;
        textbox.ver2.x = 125.0;
        textbox.ver2.y = 85.0;
        textbox.text = "S".repeat(300);
        textbox.is_transparent = true;
        textbox.timer.is_enabled = true;
        textbox.timer.interval = 250;
        let result = properties(2, &GameItemEnum::TextBox(textbox));
        assert!(result.properties_supported);
        assert_eq!(
            result.properties["geometry"]["first_corner_backdrop"][0],
            json!(25.0)
        );
        assert_eq!(
            result.properties["geometry"]["second_corner_backdrop"][1],
            json!(85.0)
        );
        assert_eq!(
            result.properties["rendering"]["text"]
                .as_str()
                .unwrap()
                .len(),
            256
        );
        assert!(result.truncated);
        assert_eq!(result.properties["rendering"]["alignment"], json!("left"));
        assert_eq!(result.properties["flags"]["transparent"], json!(true));
        assert_eq!(result.properties["timer"]["enabled"], json!(true));
        assert_eq!(result.properties["timer"]["interval_ms"], json!(250));
    }

    #[test]
    fn generated_file_is_unchanged() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("properties.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        let mut flipper = Flipper::default();
        flipper.name = "TestFlipper".into();
        flipper.strength = 123.0;
        table.add_game_item(GameItemEnum::Flipper(flipper));
        vpx::write(&path, &table)?;
        let before = std::fs::read(&path)?;
        assert_eq!(
            get(&path, 0)?.properties["physics"]["strength"],
            json!(123.0)
        );
        assert!(get(&path, 100).is_err());
        assert_eq!(before, std::fs::read(&path)?);
        Ok(())
    }
}
