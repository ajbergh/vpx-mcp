//! Reviewed assignment of existing table-level image and rendering material references.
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
use vpin::vpx::{self, gamedata::GameData};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    PlayfieldImage,
    BackglassDesktopImage,
    BackglassFullscreenImage,
    BackglassSingleScreenImage,
    ColorGradeImage,
    BallImage,
    BallFrontImage,
    EnvironmentImage,
    PlayfieldMaterial,
}
impl Field {
    fn tag(self) -> &'static [u8; 4] {
        match self {
            Self::PlayfieldImage => b"IMAG",
            Self::BackglassDesktopImage => b"BIMG",
            Self::BackglassFullscreenImage => b"BIMF",
            Self::BackglassSingleScreenImage => b"BIMS",
            Self::ColorGradeImage => b"IMCG",
            Self::BallImage => b"BLIM",
            Self::BallFrontImage => b"BLIF",
            Self::EnvironmentImage => b"EIMG",
            Self::PlayfieldMaterial => b"PLMA",
        }
    }
    fn read(self, d: &GameData) -> Result<&str> {
        Ok(match self {
            Self::PlayfieldImage => &d.image,
            Self::BackglassDesktopImage => &d.backglass_image_full_desktop,
            Self::BackglassFullscreenImage => &d.backglass_image_full_fullscreen,
            Self::BackglassSingleScreenImage => d
                .backglass_image_full_single_screen
                .as_deref()
                .context("Optional table reference absent")?,
            Self::ColorGradeImage => &d.image_color_grade,
            Self::BallImage => &d.ball_image,
            Self::BallFrontImage => &d.ball_image_front,
            Self::EnvironmentImage => d
                .env_image
                .as_deref()
                .context("Optional table reference absent")?,
            Self::PlayfieldMaterial => &d.playfield_material,
        })
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub expected_source_sha256: String,
    pub field: Field,
    pub expected_value: String,
    pub new_value: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub schema_version: u32,
    pub operation: String,
    pub plan_id: String,
    pub source_path: String,
    pub source: Fingerprint,
    pub field: Field,
    pub old_reference: String,
    pub new_reference: String,
    pub original_gamedata_sha256: String,
    pub proposed_gamedata_sha256: String,
    pub apply_enabled: bool,
}
fn encode(s: &str) -> Result<Vec<u8>> {
    if s.len() > 256 || !s.is_ascii() || s.contains('\0') {
        bail!("Only bounded ASCII table references supported");
    }
    let mut out = (s.len() as u32).to_le_bytes().to_vec();
    out.extend(s.as_bytes());
    Ok(out)
}
pub(crate) fn patched(raw: &[u8], field: Field, old: &str, new: &str) -> Result<Vec<u8>> {
    let list = records::records(raw)?;
    let record =
        records::unique(&list, field.tag())?.context("Explicit table reference record missing")?;
    if raw[record.payload.clone()] != encode(old)? {
        bail!("Raw table reference differs from expected stored value");
    }
    let mut out = raw[..record.full.start].to_vec();
    out.extend(records::sized(field.tag(), &encode(new)?)?);
    out.extend(&raw[record.full.end..]);
    Ok(out)
}
pub fn plan(path: &Path, relative: &str, e: &Edit) -> Result<Plan> {
    if e.new_value.is_empty() || e.expected_value == e.new_value {
        bail!("Expected distinct nonempty destination reference");
    }
    encode(&e.expected_value)?;
    encode(&e.new_value)?;
    let source = change_plan::fingerprint(path)?;
    if source.sha256 != e.expected_source_sha256 {
        bail!("Source fingerprint mismatch");
    }
    let mut f = vpx::open(path)?;
    let d = f.read_gamedata()?;
    if d.locked.unwrap_or(0) & 1 != 0 {
        bail!("Table editor-locked");
    }
    if e.field.read(&d)? != e.expected_value {
        bail!("Stored table reference differs from expected value");
    }
    let names: Vec<String> = if e.field == Field::PlayfieldMaterial {
        if let Some(modern) = &d.materials {
            modern.iter().map(|m| m.name.clone()).collect()
        } else {
            d.materials_old.iter().map(|m| m.name.clone()).collect()
        }
    } else {
        f.read_images()?.into_iter().map(|i| i.name).collect()
    };
    if names
        .iter()
        .filter(|n| n.eq_ignore_ascii_case(&e.new_value))
        .count()
        != 1
        || !names.iter().any(|n| n == &e.new_value)
    {
        bail!("Destination must match exactly one existing catalog entry");
    }
    let (raw, _) = apply_plan::snapshot(path)?;
    let after = patched(&raw, e.field, &e.expected_value, &e.new_value)?;
    let mut p = Plan {
        schema_version: 1,
        operation: "preview_table_reference_assignment".into(),
        plan_id: String::new(),
        source_path: relative.into(),
        source,
        field: e.field,
        old_reference: e.expected_value.clone(),
        new_reference: e.new_value.clone(),
        original_gamedata_sha256: change_plan::sha(&raw),
        proposed_gamedata_sha256: change_plan::sha(&after),
        apply_enabled: false,
    };
    let mut bytes = b"vpx-mcp-table-reference-v1\0".to_vec();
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
            field: p.field,
            expected_value: p.old_reference.clone(),
            new_value: p.new_reference.clone(),
        },
    )?;
    if &rebuilt != p {
        bail!("Table reference plan differs from recomputed preview");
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
    Ok(d.locked.unwrap_or(0) & 1 == 0
        && p.field.read(&d)? == p.new_reference
        && change_plan::sha(&raw) == p.proposed_gamedata_sha256)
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
    let expected = patched(&raw, p.field, &p.old_reference, &p.new_reference)?;
    if change_plan::sha(&expected) != p.proposed_gamedata_sha256 {
        bail!("Proposed table reference bytes differ");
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
        bail!("Unexpected table reference changes");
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
        serde_json::json!({"schema_version":1,"operation":"table_reference_assignment","plan_id":p.plan_id,
        "output_name":name,"source":p.source,"output":output,"field":p.field,"old_reference":p.old_reference,"new_reference":p.new_reference,
        "unchanged_other_streams":streams.len(),
        "script_unchanged":true,"source_unchanged":true,"mac_verified":true,"runtime_tested":false}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use vpin::vpx::{
        image::ImageData,
        material::{SaveMaterial, SavePhysicsMaterial},
        pinbinary::PinBinary,
    };
    #[test]
    fn table_reference_copy_preserves_code_and_other_records() -> Result<()> {
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let next = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut t = vpx::read(&path)?;
        t.set_script("Option Explicit\r\nConst X = 1\r\n".into());
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(2, 2, image::Rgb([1, 2, 3])))
            .write_to(&mut png, image::ImageFormat::Png)?;
        t.add_or_replace_image(ImageData {
            name: "Texture".into(),
            path: "texture.png".into(),
            width: 2,
            height: 2,
            jpeg: Some(PinBinary {
                name: "Texture".into(),
                path: "texture.png".into(),
                internal_name: None,
                data: png.into_inner(),
            }),
            ..Default::default()
        });
        t.gamedata.materials_size = 1;
        t.gamedata.materials_old = vec![SaveMaterial {
            name: "Surface".into(),
            ..Default::default()
        }];
        t.gamedata.materials_physics_old = Some(vec![SavePhysicsMaterial {
            name: "Surface".into(),
            ..Default::default()
        }]);
        vpx::write(&path, &t)?;
        let before = change_plan::fingerprint(&path)?;
        let mut e = Edit {
            expected_source_sha256: before.sha256.clone(),
            field: Field::PlayfieldImage,
            expected_value: t.gamedata.image.clone(),
            new_value: "texture".into(),
        };
        assert!(plan(&path, "source.vpx", &e).is_err());
        e.new_value = "Texture".into();
        let p = plan(&path, "source.vpx", &e)?;
        apply(src.path(), out.path(), "first.vpx", &p, |_| Ok(()))?;
        let first = out.path().join("first.vpx");
        assert!(matches_plan(&first, &p)?);
        assert!(validate_plan(&first, "first.vpx", &p).is_err());
        let fp = change_plan::fingerprint(&first)?;
        let e = Edit {
            expected_source_sha256: fp.sha256.clone(),
            field: Field::PlayfieldMaterial,
            expected_value: t.gamedata.playfield_material.clone(),
            new_value: "Surface".into(),
        };
        let p2 = plan(&first, "first.vpx", &e)?;
        apply(out.path(), next.path(), "second.vpx", &p2, |_| Ok(()))?;
        let second = next.path().join("second.vpx");
        assert!(matches_plan(&second, &p2)?);
        let (old, old_streams) = apply_plan::snapshot(&path)?;
        let (new, new_streams) = apply_plan::snapshot(&second)?;
        assert_eq!(old_streams, new_streams);
        let untouched = |raw: &[u8]| -> Result<Vec<u8>> {
            Ok(records::records(raw)?
                .iter()
                .filter(|r| !matches!(&r.tag, b"IMAG" | b"PLMA"))
                .flat_map(|r| raw[r.full.clone()].iter().copied())
                .collect())
        };
        assert_eq!(untouched(&old)?, untouched(&new)?);
        assert_eq!(change_plan::fingerprint(&path)?, before);
        assert_eq!(change_plan::fingerprint(&first)?, fp);
        Ok(())
    }
}
