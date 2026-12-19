//! Read-only asset metadata and stored table settings; never returns media bytes.
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::Path;
use vpin::vpx::{self, gamedata::GameData, image::ImageData, sound::SoundData};

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AssetQuery {
    /// ASCII case-insensitive literal substring of the asset name.
    pub name_contains: Option<String>,
    /// Zero-based source index; continue with next_index.
    pub start_index: Option<usize>,
    /// Maximum matching rows (1–100, default 50).
    pub limit: Option<usize>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct AssetPage<T> {
    pub schema_version: u32,
    /// Storage representation, e.g. modern combined or legacy split materials.
    pub source: String,
    pub total_entries: usize,
    pub entries: Vec<T>,
    pub next_index: Option<usize>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct ImageRow {
    pub index: usize,
    pub name: String,
    /// Extension inferred from stored import path, not content sniffing.
    pub import_extension: Option<String>,
    pub stored_width: u32,
    pub stored_height: u32,
    pub linked: bool,
    /// Bytes of original encoded image data, if stored inline.
    pub encoded_bytes: Option<usize>,
    /// Bytes of LZW-compressed bitmap data, if present.
    pub lzw_bytes: Option<usize>,
    pub is_opaque: Option<bool>,
    pub alpha_test_value: Option<f32>,
    pub truncated: bool,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct WavHeader {
    pub format_tag: u16,
    pub channels: u16,
    pub sample_rate_hz: u32,
    pub bits_per_sample: u16,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct SoundRow {
    pub index: usize,
    pub name: String,
    pub import_extension: Option<String>,
    /// Raw samples for WAV, otherwise encoded file bytes; excludes header.
    pub payload_bytes: usize,
    /// 0 = table, 1 = backglass, other values preserved.
    pub output_target: u8,
    pub volume_offset: i32,
    pub balance_offset: i32,
    pub fade_offset: i32,
    pub wav_header: Option<WavHeader>,
    pub truncated: bool,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct MaterialRow {
    pub index: usize,
    pub name: String,
    /// Stored material type (modern: raw code; legacy: basic=0, metal=1).
    pub material_type: i32,
    pub roughness: Option<f32>,
    pub wrap_lighting: Option<f32>,
    pub opacity: Option<f32>,
    /// Losslessly representable modern expected-value spec, not a guarantee of raw edit eligibility.
    pub modern_edit_spec: Option<crate::modern_material::MaterialSpec>,
    pub truncated: bool,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct PhysicsRow {
    pub index: usize,
    pub name: String,
    pub elasticity: Option<f32>,
    pub elasticity_falloff: Option<f32>,
    pub friction: Option<f32>,
    pub scatter_angle_deg: Option<f32>,
    pub truncated: bool,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct TableSettings {
    pub schema_version: u32,
    pub left_vpu: Option<f32>,
    pub right_vpu: Option<f32>,
    pub top_vpu: Option<f32>,
    pub bottom_vpu: Option<f32>,
    pub width_vpu: Option<f32>,
    pub height_vpu: Option<f32>,
    pub glass_top_height_vpu: Option<f32>,
    pub glass_bottom_height_vpu: Option<f32>,
    pub gravity_internal: Option<f32>,
    pub friction: Option<f32>,
    pub elasticity: Option<f32>,
    pub elastic_falloff: Option<f32>,
    pub playfield_scatter_deg: Option<f32>,
    pub default_scatter_deg: Option<f32>,
    pub slope_min_deg: Option<f32>,
    pub slope_max_deg: Option<f32>,
    pub global_difficulty: Option<f32>,
    pub nudge_time: Option<f32>,
    pub physics_max_loops: u32,
    /// Nonzero selects an external physics override set.
    pub override_physics: u32,
    pub override_physics_flipper: Option<bool>,
    /// Stored profile: 0 = 10.8, 1 = 10.9; absent on older files.
    pub physics_profile: Option<u32>,
    pub playfield_image: String,
    pub playfield_material: String,
    pub backglass_desktop_image: String,
    pub backglass_fullscreen_image: String,
    pub backglass_single_screen_image: Option<String>,
    pub color_grade_image: String,
    pub ball_image: String,
    pub ball_front_image: String,
    pub environment_image: Option<String>,
    pub truncated: bool,
}

fn finite(v: f32) -> Option<f32> {
    v.is_finite().then_some(v)
}

fn bounded(s: &str, truncated: &mut bool) -> String {
    let mut end = s.len().min(256);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    *truncated |= end < s.len();
    s[..end].to_owned()
}

// For sound, mirror vpin's interpretation of its stored path on this platform.
fn extension(path: &str, truncated: &mut bool) -> Option<String> {
    Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .map(|s| bounded(&s.to_ascii_lowercase(), truncated))
}

fn validate(q: &AssetQuery) -> Result<()> {
    if !(1..=100).contains(&q.limit.unwrap_or(50)) {
        bail!("limit must be 1–100");
    }
    if let Some(s) = &q.name_contains {
        if s.trim().is_empty() || s.len() > 256 || s.contains(['\r', '\n']) {
            bail!("name_contains must contain 1–256 bytes on a single line");
        }
    }
    Ok(())
}

fn page<T, R>(
    all: &[T],
    q: &AssetQuery,
    source: &str,
    name: impl Fn(&T) -> &str,
    row: impl Fn(usize, &T) -> R,
) -> Result<AssetPage<R>> {
    validate(q)?;
    let needle = q.name_contains.as_deref().map(str::to_ascii_lowercase);
    let mut entries = Vec::new();
    let mut next_index = None;
    for (index, value) in all.iter().enumerate().skip(q.start_index.unwrap_or(0)) {
        if let Some(n) = &needle {
            if !name(value).to_ascii_lowercase().contains(n.as_str()) {
                continue;
            }
        }
        if entries.len() == q.limit.unwrap_or(50) {
            next_index = Some(index);
            break;
        }
        entries.push(row(index, value));
    }
    Ok(AssetPage {
        schema_version: 1,
        source: source.into(),
        total_entries: all.len(),
        entries,
        next_index,
    })
}

fn image_row(index: usize, i: &ImageData) -> ImageRow {
    let mut truncated = false;
    ImageRow {
        index,
        name: bounded(&i.name, &mut truncated),
        import_extension: extension(&i.path, &mut truncated),
        stored_width: i.width,
        stored_height: i.height,
        linked: i.is_link(),
        encoded_bytes: i.jpeg.as_ref().map(|p| p.data.len()),
        lzw_bytes: i.bits.as_ref().map(|b| b.lzw_compressed_data.len()),
        is_opaque: i.is_opaque,
        alpha_test_value: finite(i.alpha_test_value),
        truncated,
    }
}

fn sound_row(index: usize, s: &SoundData) -> SoundRow {
    let mut truncated = false;
    let ext = extension(&s.path, &mut truncated);
    let wav_header = if ext.as_deref().is_none_or(|e| e == "wav") {
        Some(WavHeader {
            format_tag: s.wave_form.format_tag,
            channels: s.wave_form.channels,
            sample_rate_hz: s.wave_form.samples_per_sec,
            bits_per_sample: s.wave_form.bits_per_sample,
        })
    } else {
        None
    };
    SoundRow {
        index,
        name: bounded(&s.name, &mut truncated),
        import_extension: ext,
        payload_bytes: s.data.len(),
        output_target: u8::from(&s.output_target),
        volume_offset: s.volume,
        balance_offset: s.balance,
        fade_offset: s.fade,
        wav_header,
        truncated,
    }
}

pub fn images(path: &Path, q: &AssetQuery) -> Result<AssetPage<ImageRow>> {
    validate(q)?;
    let mut file = vpx::open(path).context("Cannot open VPX")?;
    page(
        &file.read_images()?,
        q,
        "image_streams",
        |i| &i.name,
        image_row,
    )
}

pub fn sounds(path: &Path, q: &AssetQuery) -> Result<AssetPage<SoundRow>> {
    validate(q)?;
    let mut file = vpx::open(path).context("Cannot open VPX")?;
    page(
        &file.read_sounds()?,
        q,
        "sound_streams",
        |s| &s.name,
        sound_row,
    )
}

fn material_page(data: &GameData, q: &AssetQuery) -> Result<AssetPage<MaterialRow>> {
    // Prefer the modern representation when present, even if empty.
    if let Some(modern) = &data.materials {
        return page(
            modern,
            q,
            "modern_combined",
            |m| &m.name,
            |index, m| {
                let mut truncated = false;
                MaterialRow {
                    index,
                    name: bounded(&m.name, &mut truncated),
                    material_type: i32::from(&m.type_),
                    roughness: finite(m.roughness),
                    wrap_lighting: finite(m.wrap_lighting),
                    opacity: finite(m.opacity),
                    modern_edit_spec: crate::modern_material::discover(m),
                    truncated,
                }
            },
        );
    }
    page(
        &data.materials_old,
        q,
        "legacy_rendering",
        |m| &m.name,
        |index, m| {
            let mut truncated = false;
            MaterialRow {
                index,
                name: bounded(&m.name, &mut truncated),
                material_type: if m.is_metal { 1 } else { 0 },
                roughness: finite(m.roughness),
                wrap_lighting: finite(m.wrap_lighting),
                opacity: finite(m.opacity),
                modern_edit_spec: None,
                truncated,
            }
        },
    )
}

fn physics_page(data: &GameData, q: &AssetQuery) -> Result<AssetPage<PhysicsRow>> {
    if let Some(modern) = &data.materials {
        return page(
            modern,
            q,
            "modern_combined",
            |m| &m.name,
            |index, m| {
                let mut truncated = false;
                PhysicsRow {
                    index,
                    name: bounded(&m.name, &mut truncated),
                    elasticity: finite(m.elasticity),
                    elasticity_falloff: finite(m.elasticity_falloff),
                    friction: finite(m.friction),
                    scatter_angle_deg: finite(m.scatter_angle),
                    truncated,
                }
            },
        );
    }
    if let Some(legacy) = &data.materials_physics_old {
        return page(
            legacy,
            q,
            "legacy_physics",
            |m| &m.name,
            |index, m| {
                let mut truncated = false;
                PhysicsRow {
                    index,
                    name: bounded(&m.name, &mut truncated),
                    elasticity: finite(m.elasticity),
                    elasticity_falloff: finite(m.elasticity_falloff),
                    friction: finite(m.friction),
                    scatter_angle_deg: finite(m.scatter_angle),
                    truncated,
                }
            },
        );
    }
    validate(q)?;
    Ok(AssetPage {
        schema_version: 1,
        source: "legacy_physics_absent".into(),
        total_entries: 0,
        entries: Vec::new(),
        next_index: None,
    })
}

pub fn materials(path: &Path, q: &AssetQuery) -> Result<AssetPage<MaterialRow>> {
    validate(q)?;
    let mut file = vpx::open(path).context("Cannot open VPX")?;
    material_page(&file.read_gamedata()?, q)
}

pub fn physics_materials(path: &Path, q: &AssetQuery) -> Result<AssetPage<PhysicsRow>> {
    validate(q)?;
    let mut file = vpx::open(path).context("Cannot open VPX")?;
    physics_page(&file.read_gamedata()?, q)
}

pub fn settings(path: &Path) -> Result<TableSettings> {
    let mut file = vpx::open(path).context("Cannot open VPX")?;
    let d = file.read_gamedata()?;
    let mut truncated = false;
    Ok(TableSettings {
        schema_version: 1,
        left_vpu: finite(d.left),
        right_vpu: finite(d.right),
        top_vpu: finite(d.top),
        bottom_vpu: finite(d.bottom),
        width_vpu: finite(d.right - d.left),
        height_vpu: finite(d.bottom - d.top),
        glass_top_height_vpu: finite(d.glass_top_height),
        glass_bottom_height_vpu: d.glass_bottom_height.and_then(finite),
        gravity_internal: finite(d.gravity),
        friction: finite(d.friction),
        elasticity: finite(d.elasticity),
        elastic_falloff: finite(d.elastic_falloff),
        playfield_scatter_deg: finite(d.scatter),
        default_scatter_deg: finite(d.default_scatter),
        slope_min_deg: finite(d.angle_tilt_min),
        slope_max_deg: finite(d.angle_tilt_max),
        global_difficulty: finite(d.global_difficulty),
        nudge_time: finite(d.nudge_time),
        physics_max_loops: d.physics_max_loops,
        override_physics: d.override_physics,
        override_physics_flipper: d.override_physics_flipper,
        physics_profile: d.physic_profile,
        playfield_image: bounded(&d.image, &mut truncated),
        playfield_material: bounded(&d.playfield_material, &mut truncated),
        backglass_desktop_image: bounded(&d.backglass_image_full_desktop, &mut truncated),
        backglass_fullscreen_image: bounded(&d.backglass_image_full_fullscreen, &mut truncated),
        backglass_single_screen_image: d
            .backglass_image_full_single_screen
            .as_deref()
            .map(|s| bounded(s, &mut truncated)),
        color_grade_image: bounded(&d.image_color_grade, &mut truncated),
        ball_image: bounded(&d.ball_image, &mut truncated),
        ball_front_image: bounded(&d.ball_image_front, &mut truncated),
        environment_image: d.env_image.as_deref().map(|s| bounded(s, &mut truncated)),
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use vpin::vpx::{
        image::ImageDataBits,
        material::{Material, SaveMaterial, SavePhysicsMaterial},
    };

    #[test]
    fn filters_and_pages_by_source_index() -> Result<()> {
        let all = ["Light A", "Other", "light B"];
        let mut q = AssetQuery {
            name_contains: Some("LIGHT".into()),
            limit: Some(1),
            ..Default::default()
        };
        let p = page(&all, &q, "fixture", |s| *s, |i, s| (i, s.to_string()))?;
        assert_eq!(p.total_entries, 3);
        assert_eq!(p.entries[0].0, 0);
        assert_eq!(p.next_index, Some(2));
        q.start_index = p.next_index;
        let p = page(&all, &q, "fixture", |s| *s, |i, s| (i, s.to_string()))?;
        assert_eq!(p.entries[0].0, 2);
        assert_eq!(p.next_index, None);
        q.limit = Some(101);
        assert!(validate(&q).is_err());
        Ok(())
    }

    #[test]
    fn bitmap_payload_size_and_nonfinite_values() {
        let i = ImageData {
            name: "é".repeat(200),
            path: "texture.bmp".into(),
            bits: Some(ImageDataBits {
                lzw_compressed_data: vec![1, 2, 3],
            }),
            alpha_test_value: f32::NAN,
            ..Default::default()
        };
        let row = image_row(0, &i);
        assert_eq!(row.import_extension.as_deref(), Some("bmp"));
        assert_eq!(row.lzw_bytes, Some(3));
        assert_eq!(row.encoded_bytes, None);
        assert_eq!(row.alpha_test_value, None);
        assert!(row.truncated);
        assert_eq!(row.name.len(), 256);
    }

    #[test]
    fn modern_and_legacy_materials_are_not_double_counted() -> Result<()> {
        let mut d = GameData::default();
        d.materials = None;
        d.materials_old = vec![SaveMaterial {
            name: "Legacy".into(),
            ..Default::default()
        }];
        d.materials_physics_old = None;
        let q = AssetQuery::default();
        assert_eq!(material_page(&d, &q)?.source, "legacy_rendering");
        assert_eq!(physics_page(&d, &q)?.source, "legacy_physics_absent");
        d.materials_physics_old = Some(vec![SavePhysicsMaterial {
            name: "Legacy".into(),
            friction: 0.2,
            ..Default::default()
        }]);
        assert_eq!(physics_page(&d, &q)?.entries[0].friction, Some(0.2));
        let mut modern = Material::default();
        modern.name = "Modern".into();
        modern.friction = 0.4;
        d.materials = Some(vec![modern]);
        assert_eq!(material_page(&d, &q)?.entries[0].name, "Modern");
        assert_eq!(physics_page(&d, &q)?.entries[0].friction, Some(0.4));
        assert_eq!(material_page(&d, &q)?.total_entries, 1);
        Ok(())
    }

    #[test]
    fn reads_empty_generated_table_without_changes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("assets.vpx");
        vpx::new_minimal_vpx(&path)?;
        let before = std::fs::read(&path)?;
        let q = AssetQuery::default();
        assert_eq!(images(&path, &q)?.total_entries, 0);
        assert_eq!(sounds(&path, &q)?.total_entries, 0);
        assert_eq!(settings(&path)?.schema_version, 1);
        assert_eq!(materials(&path, &q)?.schema_version, 1);
        assert_eq!(physics_materials(&path, &q)?.schema_version, 1);
        assert_eq!(std::fs::read(&path)?, before);
        Ok(())
    }
}
