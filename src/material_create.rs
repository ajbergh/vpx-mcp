//! Append legacy rendering and physics material records without rewriting other GameData.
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
    fs::File,
    io::{self, Write},
    path::Path,
};
use vpin::vpx::{
    self,
    color::Color,
    gamedata::{GameData, write_all_gamedata_records},
    material::{SaveMaterial, SavePhysicsMaterial},
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MaterialSpec {
    pub name: String,
    /// RGB packed as 0xRRGGBB, not Windows COLORREF.
    pub base_rgb: u32,
    pub is_metal: bool,
    pub shininess: f32,
    pub friction: f32,
    pub elasticity: f32,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub expected_source_sha256: String,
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
    pub material: MaterialSpec,
    pub original_material_count: u32,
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
        || s.base_rgb > 0xffffff
        || !(0.0..=1.0).contains(&s.shininess)
        || !(0.0..=1.0).contains(&s.friction)
        || !(0.0..=2.0).contains(&s.elasticity)
    {
        bail!("Invalid material name, RGB or physical/rendering bounds");
    }
    Ok(())
}
fn material_rows(s: &MaterialSpec) -> (SaveMaterial, SavePhysicsMaterial) {
    let render = SaveMaterial {
        name: s.name.clone(),
        base_color: Color::from_rgb(s.base_rgb),
        is_metal: s.is_metal,
        roughness: s.shininess,
        ..Default::default()
    };
    let physics = SavePhysicsMaterial {
        name: s.name.clone(),
        friction: s.friction,
        elasticity: s.elasticity,
        ..Default::default()
    };
    (render, physics)
}
fn checked_legacy(d: &GameData, s: &MaterialSpec) -> Result<()> {
    validate_spec(s)?;
    if d.materials.is_some()
        || d.materials_size >= 10000
        || d.materials_size as usize != d.materials_old.len()
    {
        bail!("Only canonical legacy material catalogs supported");
    }
    if d.materials_size != 0
        && d.materials_physics_old
            .as_ref()
            .is_none_or(|p| p.len() != d.materials_old.len())
    {
        bail!("Existing parallel physics array must be present and complete");
    }
    if let Some(physics) = &d.materials_physics_old {
        if physics.len() != d.materials_old.len()
            || physics
                .iter()
                .zip(&d.materials_old)
                .any(|(p, m)| p.name != m.name)
        {
            bail!("Legacy material/physics arrays differ");
        }
    }
    if d.materials_old
        .iter()
        .any(|m| m.name.eq_ignore_ascii_case(&s.name))
    {
        bail!("Material name already exists");
    }
    Ok(())
}
pub(crate) fn patched(path: &Path, raw: &[u8], s: &MaterialSpec) -> Result<Vec<u8>> {
    let mut file = vpx::open(path)?;
    let version = file.read_version()?;
    if version.u32() != 1072 {
        bail!("Initial legacy material authoring requires version 1072");
    }
    let d = file.read_gamedata()?;
    if d.locked.unwrap_or(0) & 1 != 0 {
        bail!("Table editor-locked");
    }
    checked_legacy(&d, s)?;
    let list = records::records(raw)?;
    let masi = records::unique(&list, b"MASI")?.context("Explicit MASI missing")?;
    if raw[masi.payload.clone()] != d.materials_size.to_le_bytes() {
        bail!("Stored MASI mismatch");
    }
    let mate = records::unique(&list, b"MATE")?;
    let phma = records::unique(&list, b"PHMA")?;
    if list.iter().any(|r| &r.tag == b"MATR") {
        bail!("Mixed modern material representation unsupported");
    }
    let count = d.materials_size as usize;
    for (record, size) in [(mate, 76usize), (phma, 48usize)] {
        if record.map_or(0, |r| r.payload.len()) != count * size {
            bail!("Noncanonical legacy material array length");
        }
    }
    let (render, physics) = material_rows(s);
    let mut template = GameData::default();
    template.materials_size = 1;
    template.materials_old = vec![render];
    template.materials_physics_old = Some(vec![physics]);
    template.materials = None;
    let generated = write_all_gamedata_records(&template, &version);
    let generated_list = records::records(&generated)?;
    let new_mate = records::unique(&generated_list, b"MATE")?.context("Generated MATE missing")?;
    let new_phma = records::unique(&generated_list, b"PHMA")?.context("Generated PHMA missing")?;
    if new_mate.payload.len() != 76 || new_phma.payload.len() != 48 {
        bail!("Unexpected material writer layout");
    }
    let mut out = Vec::with_capacity(raw.len() + 160);
    for r in &list {
        match &r.tag {
            b"MASI" => {
                out.extend(records::sized(
                    b"MASI",
                    &(d.materials_size + 1).to_le_bytes(),
                )?);
                if mate.is_none() {
                    out.extend(&generated[new_mate.full.clone()]);
                }
                if phma.is_none() {
                    out.extend(&generated[new_phma.full.clone()]);
                }
            }
            b"MATE" => {
                let mut bytes = raw[r.payload.clone()].to_vec();
                bytes.extend(&generated[new_mate.payload.clone()]);
                out.extend(records::sized(b"MATE", &bytes)?);
            }
            b"PHMA" => {
                let mut bytes = raw[r.payload.clone()].to_vec();
                bytes.extend(&generated[new_phma.payload.clone()]);
                out.extend(records::sized(b"PHMA", &bytes)?);
            }
            _ => out.extend(&raw[r.full.clone()]),
        }
    }
    Ok(out)
}
pub fn plan(path: &Path, relative: &str, e: &Edit) -> Result<Plan> {
    let source = change_plan::fingerprint(path)?;
    if source.sha256 != e.expected_source_sha256 {
        bail!("Source fingerprint mismatch");
    }
    let count = vpx::open(path)?.read_gamedata()?.materials_size;
    let (raw, _) = apply_plan::snapshot(path)?;
    let after = patched(path, &raw, &e.material)?;
    let mut p = Plan {
        schema_version: 1,
        operation: "preview_legacy_material_append".into(),
        plan_id: String::new(),
        source_path: relative.into(),
        source,
        material: e.material.clone(),
        original_material_count: count,
        original_gamedata_sha256: change_plan::sha(&raw),
        proposed_gamedata_sha256: change_plan::sha(&after),
        apply_enabled: false,
    };
    let mut bytes = b"vpx-mcp-legacy-material-append-v1\0".to_vec();
    bytes.extend(serde_json::to_vec(&p)?);
    p.plan_id = change_plan::sha(&bytes);
    if change_plan::fingerprint(path)? != p.source {
        bail!("Source changed during planning");
    }
    Ok(p)
}
pub fn validate_plan(path: &Path, relative: &str, p: &Plan) -> Result<PlanValidation> {
    let rebuilt = plan(
        path,
        relative,
        &Edit {
            expected_source_sha256: p.source.sha256.clone(),
            material: p.material.clone(),
        },
    )?;
    if serde_json::to_vec(&rebuilt)? != serde_json::to_vec(p)? {
        bail!("Material plan differs from recomputed preview");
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
    let d = vpx::open(path)?.read_gamedata()?;
    let (raw, _) = apply_plan::snapshot(path)?;
    if d.materials.is_some()
        || d.materials_size != p.original_material_count + 1
        || d.materials_old.len() != d.materials_size as usize
        || change_plan::sha(&raw) != p.proposed_gamedata_sha256
    {
        return Ok(false);
    }
    let Some(m) = d.materials_old.last() else {
        return Ok(false);
    };
    let Some(q) = d.materials_physics_old.as_ref().and_then(|v| v.last()) else {
        return Ok(false);
    };
    let (render, physics) = material_rows(&p.material);
    Ok(m.name == render.name
        && m.base_color == render.base_color
        && m.is_metal == render.is_metal
        && m.roughness.to_bits() == render.roughness.to_bits()
        && q.name == physics.name
        && q.friction.to_bits() == physics.friction.to_bits()
        && q.elasticity.to_bits() == physics.elasticity.to_bits())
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
    let expected = patched(stage.path(), &raw, &p.material)?;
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
        bail!("Unexpected material append changes");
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
        serde_json::json!({"schema_version":1,"operation":"legacy_material_append","plan_id":p.plan_id,
        "output_name":name,"source":p.source,"output":output,"material":p.material,
        "new_material_count":p.original_material_count+1,"unchanged_other_streams":streams.len(),
        "script_unchanged":true,"source_unchanged":true,"mac_verified":true,"runtime_tested":false}),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn append_two_legacy_materials_preserves_old_rows_and_source() -> Result<()> {
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let next = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let before = change_plan::fingerprint(&path)?;
        let e = Edit {
            expected_source_sha256: before.sha256.clone(),
            material: MaterialSpec {
                name: "Metal".into(),
                base_rgb: 0x123456,
                is_metal: true,
                shininess: 0.75,
                friction: 0.3,
                elasticity: 0.8,
            },
        };
        let p = plan(&path, "source.vpx", &e)?;
        apply(src.path(), out.path(), "first.vpx", &p, |_| Ok(()))?;
        let first = out.path().join("first.vpx");
        assert!(matches_plan(&first, &p)?);
        let f = change_plan::fingerprint(&first)?;
        let mut e = Edit {
            expected_source_sha256: f.sha256.clone(),
            material: e.material,
        };
        assert!(plan(&first, "first.vpx", &e).is_err());
        e.material.name = "Rubber".into();
        e.material.is_metal = false;
        let second = plan(&first, "first.vpx", &e)?;
        apply(out.path(), next.path(), "second.vpx", &second, |_| Ok(()))?;
        let second_path = next.path().join("second.vpx");
        let d = vpx::open(&second_path)?.read_gamedata()?;
        let (first_raw, first_streams) = apply_plan::snapshot(&first)?;
        let (second_raw, second_streams) = apply_plan::snapshot(&second_path)?;
        let first_records = records::records(&first_raw)?;
        let second_records = records::records(&second_raw)?;
        for tag in [b"MATE", b"PHMA"] {
            let first_row = records::unique(&first_records, tag)?.unwrap();
            let second_row = records::unique(&second_records, tag)?.unwrap();
            assert!(
                second_raw[second_row.payload.clone()]
                    .starts_with(&first_raw[first_row.payload.clone()])
            );
        }
        let untouched = |raw: &[u8], list: &[records::Record]| -> Vec<u8> {
            list.iter()
                .filter(|r| !matches!(&r.tag, b"MASI" | b"MATE" | b"PHMA"))
                .flat_map(|r| raw[r.full.clone()].iter().copied())
                .collect()
        };
        assert_eq!(
            untouched(&first_raw, &first_records),
            untouched(&second_raw, &second_records)
        );
        assert_eq!(first_streams, second_streams);
        assert_eq!(d.materials_old[0].name, "Metal");
        assert_eq!(d.materials_old[1].name, "Rubber");
        assert_eq!(d.materials_size, 2);
        assert_eq!(change_plan::fingerprint(&path)?, before);
        assert_eq!(change_plan::fingerprint(&first)?, f);
        Ok(())
    }
}
