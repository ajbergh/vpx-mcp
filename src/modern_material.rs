//! Modern material authoring with exact, parallel legacy compatibility rows.
use crate::{
    apply_plan,
    change_plan::{self, Fingerprint, PlanValidation},
    gamedata_records as records,
    structured_audit::{self, AuditQuery, ScriptParseStatus},
    workspace::Workspace,
};
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::File,
    io::{self, Write},
    path::Path,
};
use vpin::vpx::{
    self,
    color::Color,
    gamedata::{GameData, write_all_gamedata_records},
    material::{Material, MaterialType, SaveMaterial, SavePhysicsMaterial},
    version::Version,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MaterialSpec {
    pub name: String,
    /// Four packed 0xRRGGBB colors, not Windows COLORREF.
    pub base_rgb: u32,
    pub glossy_rgb: u32,
    pub clearcoat_rgb: u32,
    pub refraction_tint_rgb: u32,
    pub is_metal: bool,
    pub wrap_lighting: f32,
    /// VPX stored roughness is the UI shininess (0 matte, 1 shiny).
    pub shininess: f32,
    pub glossy_image_lerp: f32,
    pub thickness: f32,
    pub edge: f32,
    pub edge_alpha: f32,
    pub opacity: f32,
    pub opacity_active: bool,
    pub elasticity: f32,
    pub elasticity_falloff: f32,
    pub friction: f32,
    pub scatter_angle: f32,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub expected_source_sha256: String,
    /// Null or omitted means append. A complete original spec means replace;
    /// replacement does not rename materials.
    #[serde(default)]
    pub expected_material: Option<MaterialSpec>,
    pub material: MaterialSpec,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub schema_version: u32,
    pub operation: String,
    pub plan_id: String,
    pub source_path: String,
    pub source: Fingerprint,
    pub edit: Edit,
    pub material_index: usize,
    pub original_material_count: u32,
    pub proposed_material_count: u32,
    pub original_gamedata_sha256: String,
    pub proposed_gamedata_sha256: String,
    pub apply_enabled: bool,
}
fn validate_spec(s: &MaterialSpec) -> Result<()> {
    if s.name.is_empty()
        || s.name.len() > 31
        || !s.name.as_bytes()[0].is_ascii_alphabetic()
        || !s
            .name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_')
        || [
            s.base_rgb,
            s.glossy_rgb,
            s.clearcoat_rgb,
            s.refraction_tint_rgb,
        ]
        .iter()
        .any(|v| *v > 0xffffff)
        || [
            s.wrap_lighting,
            s.shininess,
            s.glossy_image_lerp,
            s.edge,
            s.edge_alpha,
            s.opacity,
            s.friction,
        ]
        .iter()
        .any(|v| !(0.0..=1.0).contains(v))
        || !(0.05..=1.0).contains(&s.thickness)
        || !(0.0..=2.0).contains(&s.elasticity)
        || !(0.0..=100.0).contains(&s.elasticity_falloff)
        || !(-360.0..=360.0).contains(&s.scatter_angle)
    {
        bail!("Invalid modern material name, RGB or tool policy bounds");
    }
    Ok(())
}
fn material(s: &MaterialSpec) -> Result<Material> {
    // The pinned VPin release keeps refraction_tint private but exposes it
    // through the public lossless Material serde representation.
    Ok(serde_json::from_value(serde_json::json!({
        "name":s.name,"type":if s.is_metal {"metal"}else{"basic"},
        "base_color":Color::from_rgb(s.base_rgb),"glossy_color":Color::from_rgb(s.glossy_rgb),
        "clearcoat_color":Color::from_rgb(s.clearcoat_rgb),"refraction_tint":Color::from_rgb(s.refraction_tint_rgb),
        "wrap_lighting":s.wrap_lighting,"roughness":s.shininess,"glossy_image_lerp":s.glossy_image_lerp,
        "thickness":s.thickness,"edge":s.edge,"edge_alpha":s.edge_alpha,"opacity":s.opacity,
        "opacity_active":s.opacity_active,"elasticity":s.elasticity,"elasticity_falloff":s.elasticity_falloff,
        "friction":s.friction,"scatter_angle":s.scatter_angle
    }))?)
}
/// Return a complete expected-value specification only when all modern
/// fields can be represented without loss by the authoring policy. Raw
/// record eligibility is separately checked during preview.
pub(crate) fn discover(m: &Material) -> Option<MaterialSpec> {
    let is_metal = match &m.type_ {
        MaterialType::Basic => false,
        MaterialType::Metal => true,
        _ => return None,
    };
    let serialized = serde_json::to_value(m).ok()?;
    let tint: Color = serde_json::from_value(serialized.get("refraction_tint")?.clone()).ok()?;
    let s = MaterialSpec {
        name: m.name.clone(),
        is_metal,
        base_rgb: m.base_color.to_rgb(),
        glossy_rgb: m.glossy_color.to_rgb(),
        clearcoat_rgb: m.clearcoat_color.to_rgb(),
        refraction_tint_rgb: tint.to_rgb(),
        wrap_lighting: m.wrap_lighting,
        shininess: m.roughness,
        glossy_image_lerp: m.glossy_image_lerp,
        thickness: m.thickness,
        edge: m.edge,
        edge_alpha: m.edge_alpha,
        opacity: m.opacity,
        opacity_active: m.opacity_active,
        elasticity: m.elasticity,
        elasticity_falloff: m.elasticity_falloff,
        friction: m.friction,
        scatter_angle: m.scatter_angle,
    };
    if validate_spec(&s).is_err() || &material(&s).ok()? != m {
        return None;
    }
    Some(s)
}
pub(crate) struct Rows {
    pub mate: Vec<u8>,
    pub phma: Vec<u8>,
    pub matr: Vec<u8>,
}
pub(crate) fn rows(s: &MaterialSpec, version: &Version) -> Result<Rows> {
    let m = material(s)?;
    let mut d = GameData::default();
    d.materials_size = 1;
    d.materials_old = vec![SaveMaterial::from(&m)];
    d.materials_physics_old = Some(vec![SavePhysicsMaterial::from(&m)]);
    d.materials = Some(vec![m]);
    let generated = write_all_gamedata_records(&d, version);
    let list = records::records(&generated)?;
    let mate = records::unique(&list, b"MATE")?.context("Generated MATE missing")?;
    let phma = records::unique(&list, b"PHMA")?.context("Generated PHMA missing")?;
    let matr = records::unique(&list, b"MATR")?.context("Generated MATR missing")?;
    if mate.payload.len() != 76 || phma.payload.len() != 48 {
        bail!("Unexpected compatibility row layout");
    }
    Ok(Rows {
        mate: generated[mate.payload.clone()].to_vec(),
        phma: generated[phma.payload.clone()].to_vec(),
        matr: generated[matr.full.clone()].to_vec(),
    })
}
pub(crate) fn checked_catalog(d: &GameData) -> Result<&[Material]> {
    let modern = d.materials.as_deref().unwrap_or(&[]);
    let count = d.materials_size as usize;
    if count >= 10000
        || modern.len() != count
        || d.materials_old.len() != count
        || d.materials_physics_old.as_ref().map_or(0, Vec::len) != count
    {
        bail!("Expected complete parallel modern and legacy material catalogs");
    }
    let physics = d.materials_physics_old.as_deref().unwrap_or(&[]);
    let mut names = HashSet::new();
    for ((m, r), p) in modern.iter().zip(&d.materials_old).zip(physics) {
        if m.name != r.name
            || m.name != p.name
            || m.name.is_empty()
            || !names.insert(m.name.to_ascii_lowercase())
        {
            bail!("Material names or compatibility row ordering are ambiguous");
        }
    }
    Ok(modern)
}
/// Patch only the selected material rows or append new rows. Replacement
/// initially requires exact canonical target rows, including compatibility
/// records; unknown fields/padding are not normalized or discarded.
pub(crate) fn patched(path: &Path, raw: &[u8], e: &Edit) -> Result<(Vec<u8>, usize, u32, u32)> {
    validate_spec(&e.material)?;
    let mut f = vpx::open(path)?;
    let version = f.read_version()?;
    if version.u32() != 1080 {
        bail!("Initial modern authoring supports format version 1080 only");
    }
    let d = f.read_gamedata()?;
    if d.locked.unwrap_or(0) & 1 != 0 {
        bail!("Table editor-locked");
    }
    let modern = checked_catalog(&d)?;
    let count = d.materials_size as usize;
    let list = records::records(raw)?;
    let masi = records::unique(&list, b"MASI")?.context("Explicit MASI missing")?;
    if raw[masi.payload.clone()] != d.materials_size.to_le_bytes() {
        bail!("Stored MASI mismatch");
    }
    let mate = records::unique(&list, b"MATE")?;
    let phma = records::unique(&list, b"PHMA")?;
    let matr: Vec<_> = list.iter().filter(|r| &r.tag == b"MATR").collect();
    if mate.map_or(0, |r| r.payload.len()) != count * 76
        || phma.map_or(0, |r| r.payload.len()) != count * 48
        || matr.len() != count
    {
        bail!("Noncanonical material record count or size");
    }
    if [mate, phma]
        .into_iter()
        .flatten()
        .any(|r| r.full.start < masi.full.start)
        || matr.iter().any(|r| r.full.start < masi.full.start)
    {
        bail!("Material records precede count");
    }
    let new = rows(&e.material, &version)?;
    let index = if let Some(old) = &e.expected_material {
        validate_spec(old)?;
        if old.name != e.material.name || old == &e.material {
            bail!("Material rename or no-op refused");
        }
        let index = modern
            .iter()
            .position(|m| m.name == old.name)
            .context("Exact material name absent")?;
        if modern[index] != material(old)? {
            bail!("Stored modern material differs from expected spec");
        }
        let old_rows = rows(old, &version)?;
        let mr = mate.context("MATE missing")?;
        let pr = phma.context("PHMA missing")?;
        let m = mr.payload.start + index * 76;
        let p = pr.payload.start + index * 48;
        if raw[m..m + 76] != old_rows.mate
            || raw[p..p + 48] != old_rows.phma
            || raw[matr[index].full.clone()] != old_rows.matr
        {
            bail!("Target material records are not canonical; refusing to discard unknown data");
        }
        index
    } else {
        if modern
            .iter()
            .any(|m| m.name.eq_ignore_ascii_case(&e.material.name))
        {
            bail!("Material name already exists");
        }
        count
    };
    let append = e.expected_material.is_none();
    let proposed = d.materials_size + u32::from(append);
    let mut out = Vec::with_capacity(raw.len() + new.matr.len() + 160);
    let mut matr_index = 0;
    for r in &list {
        match &r.tag {
            b"MASI" if append => {
                out.extend(records::sized(b"MASI", &proposed.to_le_bytes())?);
                if mate.is_none() {
                    out.extend(records::sized(b"MATE", &new.mate)?);
                }
                if phma.is_none() {
                    out.extend(records::sized(b"PHMA", &new.phma)?);
                }
                if matr.is_empty() {
                    out.extend(&new.matr);
                }
            }
            b"MATE" | b"PHMA" => {
                let row = if &r.tag == b"MATE" {
                    &new.mate
                } else {
                    &new.phma
                };
                let mut bytes = raw[r.payload.clone()].to_vec();
                if append {
                    bytes.extend(row);
                } else {
                    let start = index * row.len();
                    bytes[start..start + row.len()].copy_from_slice(row);
                }
                out.extend(records::sized(&r.tag, &bytes)?);
            }
            b"MATR" => {
                if !append && matr_index == index {
                    out.extend(&new.matr);
                } else {
                    out.extend(&raw[r.full.clone()]);
                }
                matr_index += 1;
                if append && matr_index == count {
                    out.extend(&new.matr);
                }
            }
            _ => out.extend(&raw[r.full.clone()]),
        }
    }
    Ok((out, index, d.materials_size, proposed))
}
pub fn plan(path: &Path, relative: &str, e: &Edit) -> Result<Plan> {
    let source = change_plan::fingerprint(path)?;
    if source.sha256 != e.expected_source_sha256 {
        bail!("Source fingerprint mismatch");
    }
    let (raw, _) = apply_plan::snapshot(path)?;
    let (after, index, count, proposed) = patched(path, &raw, e)?;
    let mut p = Plan {
        schema_version: 1,
        operation: if e.expected_material.is_some() {
            "preview_modern_material_replace"
        } else {
            "preview_modern_material_append"
        }
        .into(),
        plan_id: String::new(),
        source_path: relative.into(),
        source,
        edit: e.clone(),
        material_index: index,
        original_material_count: count,
        proposed_material_count: proposed,
        original_gamedata_sha256: change_plan::sha(&raw),
        proposed_gamedata_sha256: change_plan::sha(&after),
        apply_enabled: false,
    };
    let mut bytes = b"vpx-mcp-modern-material-v1\0".to_vec();
    bytes.extend(serde_json::to_vec(&p)?);
    p.plan_id = change_plan::sha(&bytes);
    if change_plan::fingerprint(path)? != p.source {
        bail!("Source changed during planning");
    }
    Ok(p)
}
pub fn validate_plan(path: &Path, relative: &str, p: &Plan) -> Result<PlanValidation> {
    let rebuilt = plan(path, relative, &p.edit)?;
    if serde_json::to_vec(&rebuilt)? != serde_json::to_vec(p)? {
        bail!("Modern material plan differs from recomputed preview");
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
    let mut f = vpx::open(path)?;
    let version = f.read_version()?;
    let d = f.read_gamedata()?;
    let modern = checked_catalog(&d)?;
    let (raw, _) = apply_plan::snapshot(path)?;
    if version.u32() != 1080
        || d.materials_size != p.proposed_material_count
        || change_plan::sha(&raw) != p.proposed_gamedata_sha256
        || modern.get(p.material_index) != Some(&material(&p.edit.material)?)
    {
        return Ok(false);
    }
    let list = records::records(&raw)?;
    let mate = records::unique(&list, b"MATE")?.context("MATE missing")?;
    let phma = records::unique(&list, b"PHMA")?.context("PHMA missing")?;
    let matr = list
        .iter()
        .filter(|r| &r.tag == b"MATR")
        .nth(p.material_index)
        .context("MATR missing")?;
    let expected = rows(&p.edit.material, &version)?;
    let m = mate.payload.start + p.material_index * 76;
    let q = phma.payload.start + p.material_index * 48;
    Ok(raw.get(m..m + 76) == Some(expected.mate.as_slice())
        && raw.get(q..q + 48) == Some(expected.phma.as_slice())
        && raw[matr.full.clone()] == expected.matr)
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
    let (raw, streams) = apply_plan::snapshot(stage.path())?;
    if change_plan::sha(&raw) != p.original_gamedata_sha256 {
        bail!("GameData hash mismatch");
    }
    let expected = patched(stage.path(), &raw, &p.edit)?.0;
    if change_plan::sha(&expected) != p.proposed_gamedata_sha256 {
        bail!("Proposed material bytes differ");
    }
    {
        let mut c = cfb::open_rw(stage.path())?;
        c.create_stream("/GameStg/GameData")?.write_all(&expected)?;
        c.flush()?;
    }
    let mac = vpx::open(stage.path())?.compute_mac()?;
    {
        let mut c = cfb::open_rw(stage.path())?;
        c.create_stream("/GameStg/MAC")?.write_all(&mac)?;
        c.flush()?;
    }
    apply_plan::require_mac(stage.path())?;
    let (after, after_streams) = apply_plan::snapshot(stage.path())?;
    if after != expected || streams != after_streams || !matches_plan(stage.path(), p)? {
        bail!("Unexpected modern material changes");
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
        serde_json::json!({"schema_version":1,"operation":if p.edit.expected_material.is_some() {"modern_material_replace"} else {"modern_material_append"},"plan_id":p.plan_id,
        "output_name":name,"source":p.source,"output":output,"material":p.edit.material,
        "new_material_count":p.proposed_material_count,"unchanged_other_streams":streams.len(),
        "script_unchanged":true,"source_unchanged":true,"mac_verified":true,"runtime_tested":false}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn spec(name: &str) -> MaterialSpec {
        MaterialSpec {
            name: name.into(),
            base_rgb: 0x123456,
            glossy_rgb: 0x112233,
            clearcoat_rgb: 0x334455,
            refraction_tint_rgb: 0x998877,
            is_metal: false,
            wrap_lighting: 0.2,
            shininess: 0.7,
            glossy_image_lerp: 0.8,
            thickness: 0.3,
            edge: 0.5,
            edge_alpha: 0.7,
            opacity: 0.6,
            opacity_active: true,
            elasticity: 0.8,
            elasticity_falloff: 0.1,
            friction: 0.3,
            scatter_angle: 5.0,
        }
    }
    #[test]
    fn discovery_roundtrips_full_spec_and_refuses_unknown_type() {
        let s = spec("Glass");
        let mut m = material(&s).unwrap();
        assert_eq!(discover(&m), Some(s));
        m.type_ = MaterialType::Unknown;
        assert!(discover(&m).is_none());
    }
    #[test]
    fn modern_append_and_replace_preserve_unrelated_bytes() -> Result<()> {
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let next = tempfile::tempdir()?;
        let last = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        table.version = Version::new(1080);
        table.set_script("Option Explicit\r\nConst X = 1\r\n".into());
        vpx::write(&path, &table)?;
        let before = change_plan::fingerprint(&path)?;
        let e = Edit {
            expected_source_sha256: before.sha256.clone(),
            expected_material: None,
            material: spec("Glass"),
        };
        let p = plan(&path, "source.vpx", &e)?;
        apply(src.path(), out.path(), "first.vpx", &p, |_| Ok(()))?;
        let first = out.path().join("first.vpx");
        assert!(matches_plan(&first, &p)?);
        let fp = change_plan::fingerprint(&first)?;
        let mut duplicate = e.clone();
        duplicate.expected_source_sha256 = fp.sha256.clone();
        assert!(plan(&first, "first.vpx", &duplicate).is_err());
        let e2 = Edit {
            expected_source_sha256: fp.sha256.clone(),
            expected_material: None,
            material: spec("Metal"),
        };
        let p2 = plan(&first, "first.vpx", &e2)?;
        apply(out.path(), next.path(), "second.vpx", &p2, |_| Ok(()))?;
        let second = next.path().join("second.vpx");
        let mut changed = e.material.clone();
        changed.opacity = 0.4;
        changed.base_rgb = 0xabcdef;
        let fp2 = change_plan::fingerprint(&second)?;
        let edit = Edit {
            expected_source_sha256: fp2.sha256.clone(),
            expected_material: Some(e.material.clone()),
            material: changed,
        };
        let p3 = plan(&second, "second.vpx", &edit)?;
        assert_eq!(p3.material_index, 0);
        assert_eq!(p3.proposed_material_count, 2);
        let mut forged = p3.clone();
        forged.proposed_material_count = 3;
        assert!(validate_plan(&second, "second.vpx", &forged).is_err());
        apply(next.path(), last.path(), "edited.vpx", &p3, |_| Ok(()))?;
        let edited = last.path().join("edited.vpx");
        assert!(matches_plan(&edited, &p3)?);
        assert!(validate_plan(&edited, "edited.vpx", &p3).is_err());
        let (old, old_streams) = apply_plan::snapshot(&second)?;
        let (new, new_streams) = apply_plan::snapshot(&edited)?;
        assert_eq!(old_streams, new_streams);
        let ol = records::records(&old)?;
        let nl = records::records(&new)?;
        for (tag, width) in [(b"MATE", 76), (b"PHMA", 48)] {
            let a = records::unique(&ol, tag)?.unwrap();
            let b = records::unique(&nl, tag)?.unwrap();
            assert_eq!(
                old[a.payload.start + width..a.payload.end],
                new[b.payload.start + width..b.payload.end]
            );
        }
        let untouched = |raw: &[u8], list: &[records::Record]| -> Vec<u8> {
            let mut seen = 0;
            list.iter()
                .filter(|r| {
                    if &r.tag == b"MATR" {
                        seen += 1;
                        return seen != 1;
                    }
                    !matches!(&r.tag, b"MATE" | b"PHMA")
                })
                .flat_map(|r| raw[r.full.clone()].iter().copied())
                .collect()
        };
        assert_eq!(untouched(&old, &ol), untouched(&new, &nl));
        assert_eq!(change_plan::fingerprint(&path)?, before);
        assert_eq!(change_plan::fingerprint(&first)?, fp);
        assert_eq!(change_plan::fingerprint(&second)?, fp2);
        Ok(())
    }
    #[test]
    fn modern_tail_removal_preserves_previous_rows_and_refuses_referenced_material() -> Result<()> {
        use crate::catalog_remove::{self, Kind};
        let src = tempfile::tempdir()?;
        let a = tempfile::tempdir()?;
        let b = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut t = vpx::read(&path)?;
        t.version = Version::new(1080);
        vpx::write(&path, &t)?;
        let p = plan(
            &path,
            "source.vpx",
            &Edit {
                expected_source_sha256: change_plan::fingerprint(&path)?.sha256,
                expected_material: None,
                material: spec("FirstGlass"),
            },
        )?;
        apply(src.path(), a.path(), "first.vpx", &p, |_| Ok(()))?;
        let first = a.path().join("first.vpx");
        let p = plan(
            &first,
            "first.vpx",
            &Edit {
                expected_source_sha256: change_plan::fingerprint(&first)?.sha256,
                expected_material: None,
                material: spec("UniqueTailGlass"),
            },
        )?;
        apply(a.path(), b.path(), "second.vpx", &p, |_| Ok(()))?;
        let second = b.path().join("second.vpx");
        let fp = change_plan::fingerprint(&second)?;
        let e = catalog_remove::Edit {
            expected_source_sha256: fp.sha256.clone(),
            kind: Kind::Material,
            index: 1,
            expected_name: "UniqueTailGlass".into(),
        };
        let plan = catalog_remove::plan(&second, "second.vpx", &e)?;
        catalog_remove::apply(b.path(), out.path(), "removed.vpx", &plan, |_| Ok(()))?;
        assert!(catalog_remove::matches_plan(
            &out.path().join("removed.vpx"),
            &plan
        )?);
        let (expected, expected_streams) = apply_plan::snapshot(&first)?;
        let (actual, actual_streams) = apply_plan::snapshot(&out.path().join("removed.vpx"))?;
        assert_eq!(expected, actual);
        assert_eq!(expected_streams, actual_streams);
        let referenced = b.path().join("referenced.vpx");
        let mut t = vpx::read(&second)?;
        let mut wall = vpin::vpx::gameitem::wall::Wall::default();
        wall.name = "ReferenceWall".into();
        wall.top_material = "UniqueTailGlass".into();
        t.add_game_item(vpin::vpx::gameitem::GameItemEnum::Wall(wall));
        vpx::write(&referenced, &t)?;
        let e = catalog_remove::Edit {
            expected_source_sha256: change_plan::fingerprint(&referenced)?.sha256,
            ..e
        };
        assert!(catalog_remove::plan(&referenced, "referenced.vpx", &e).is_err());
        assert_eq!(change_plan::fingerprint(&second)?, fp);
        Ok(())
    }
    #[test]
    fn legacy_and_invalid_specs_refused() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("legacy.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut e = Edit {
            expected_source_sha256: change_plan::fingerprint(&path)?.sha256,
            expected_material: None,
            material: spec("Glass"),
        };
        assert!(plan(&path, "legacy.vpx", &e).is_err());
        e.material.thickness = 0.0;
        assert!(validate_spec(&e.material).is_err());
        e.material.thickness = 0.5;
        e.material.base_rgb = 0x1000000;
        assert!(validate_spec(&e.material).is_err());
        Ok(())
    }
}
