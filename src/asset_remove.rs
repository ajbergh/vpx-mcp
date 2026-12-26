//! Tail-only embedded asset removal, with conservative dependency refusal.
use crate::{
    apply_asset, apply_plan, asset_create,
    asset_plan::Kind,
    change_plan::{self, Fingerprint, PlanValidation},
    structured_audit::{self, AuditQuery, ScriptParseStatus},
    table_plan,
    workspace::Workspace,
};
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{self, Write},
    path::{Path, PathBuf},
};
use vpin::vpx::{self, gameitem::GameItemEnum};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub expected_source_sha256: String,
    pub asset_kind: Kind,
    pub index: usize,
    pub expected_name: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub schema_version: u32,
    pub plan_id: String,
    pub operation: String,
    pub source_path: String,
    pub source: Fingerprint,
    pub asset_kind: Kind,
    pub index: usize,
    pub asset_name: String,
    pub version: u32,
    pub original_asset_count: u32,
    pub removed_stream_sha256: String,
    pub removed_stream_bytes: usize,
    pub original_gamedata_sha256: String,
    pub proposed_gamedata_sha256: String,
    pub dependency_policy: String,
    pub apply_enabled: bool,
}
fn contains_folded(raw: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && raw
            .windows(needle.len())
            .any(|w| w.eq_ignore_ascii_case(needle))
}
pub(crate) fn contains_name(raw: &[u8], name: &str) -> bool {
    let wide: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
    contains_folded(raw, name.as_bytes()) || contains_folded(raw, &wide)
}
pub fn plan(path: &Path, relative: &str, e: &Edit) -> Result<Plan> {
    if e.expected_name.is_empty()
        || e.expected_name.len() > 64
        || !e.expected_name.is_ascii()
        || e.expected_name.contains('\0')
    {
        bail!("Only bounded ASCII asset names supported");
    }
    let source = change_plan::fingerprint(path)?;
    if source.sha256 != e.expected_source_sha256 {
        bail!("Source fingerprint mismatch");
    }
    let mut f = vpx::open(path)?;
    let version = f.read_version()?.u32();
    if version != 1072 && version != 1080 {
        bail!("Unsupported asset removal format");
    }
    let d = f.read_gamedata()?;
    if d.locked.unwrap_or(0) & 1 != 0 {
        bail!("Table editor-locked");
    }
    if !d.code.string.trim().is_empty() {
        bail!("Initial asset removal requires an empty script");
    }
    if d.images_size > 10000 || d.sounds_size > 10000 || d.gameitems_size > 10000 {
        bail!("Catalog exceeds removal limits");
    }
    let items = f.read_gameitems()?;
    if items.len() != d.gameitems_size as usize
        || items
            .iter()
            .any(|i| matches!(i, GameItemEnum::Generic(_, _)))
    {
        bail!("Unknown or noncanonical item catalog prevents dependency review");
    }
    let images = f.read_images()?;
    if images.len() != d.images_size as usize || images.iter().any(|i| i.link.is_some()) {
        bail!("Linked or noncanonical image catalog prevents dependency review");
    }
    let (count, names): (u32, Vec<String>) = match e.asset_kind {
        Kind::Image => (d.images_size, images.into_iter().map(|i| i.name).collect()),
        Kind::Sound => (
            d.sounds_size,
            f.read_sounds()?.into_iter().map(|s| s.name).collect(),
        ),
    };
    if count == 0 || names.len() != count as usize || e.index != names.len() - 1 {
        bail!("Only the final canonical asset slot can be removed");
    }
    let name = &names[e.index];
    if name != &e.expected_name
        || names
            .iter()
            .filter(|n| n.eq_ignore_ascii_case(name))
            .count()
            != 1
    {
        bail!("Asset identity ambiguous or mismatched");
    }
    if e.asset_kind == Kind::Image {
        let table_refs = [
            d.image.as_str(),
            &d.backglass_image_full_desktop,
            &d.backglass_image_full_fullscreen,
            d.backglass_image_full_single_screen
                .as_deref()
                .unwrap_or(""),
            &d.image_color_grade,
            &d.ball_image,
            &d.ball_image_front,
            d.env_image.as_deref().unwrap_or(""),
            &d.screen_shot,
        ];
        if table_refs.iter().any(|s| s.eq_ignore_ascii_case(name))
            || items
                .iter()
                .any(|i| i.images().iter().any(|s| s.eq_ignore_ascii_case(name)))
        {
            bail!("Stored table or object image reference blocks removal");
        }
    }
    let (raw, streams) = apply_plan::snapshot(path)?;
    let prefix = PathBuf::from(std::path::MAIN_SEPARATOR_STR).join("GameStg");
    let pre = asset_create::prefix(e.asset_kind).to_ascii_lowercase();
    let slots = streams
        .keys()
        .filter(|p| {
            p.parent() == Some(prefix.as_path())
                && p.file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.to_ascii_lowercase().starts_with(&pre))
        })
        .count();
    if slots != names.len()
        || (0..names.len()).any(|i| !streams.contains_key(&asset_create::slot(e.asset_kind, i)))
    {
        bail!("Noncanonical asset slots");
    }
    let slot = asset_create::slot(e.asset_kind, e.index);
    // Conservative supplementary check, including unknown record payloads,
    // metadata and other asset streams. False positives are intentional.
    // This is not a proof about encoded, external or runtime references.
    if contains_name(&raw, name) {
        bail!("Asset name occurs in stored GameData bytes");
    }
    for (p, (size, _)) in &streams {
        if p == &slot {
            continue;
        }
        if *size > 128 * 1024 * 1024 {
            bail!("Dependency scan stream exceeds policy");
        }
        if contains_name(&apply_asset::read_stream(path, p)?, name) {
            bail!("Asset name occurs in another stored stream");
        }
    }
    let removed = apply_asset::read_stream(path, &slot)?;
    let expected = table_plan::patch_u32(
        &raw,
        asset_create::count_tag(e.asset_kind),
        count,
        count - 1,
    )?;
    let mut p = Plan {
        schema_version: 1,
        plan_id: String::new(),
        operation: "preview_asset_remove_tail".into(),
        source_path: relative.into(),
        source,
        asset_kind: e.asset_kind,
        index: e.index,
        asset_name: name.clone(),
        version,
        original_asset_count: count,
        removed_stream_sha256: change_plan::sha(&removed),
        removed_stream_bytes: removed.len(),
        original_gamedata_sha256: change_plan::sha(&raw),
        proposed_gamedata_sha256: change_plan::sha(&expected),
        dependency_policy:
            "empty_script_known_items_no_linked_images_no_stored_name_occurrence_tail_only".into(),
        apply_enabled: false,
    };
    if change_plan::fingerprint(path)? != p.source {
        bail!("Source changed during planning");
    }
    let mut bytes = b"vpx-mcp-asset-remove-v1\0".to_vec();
    bytes.extend(serde_json::to_vec(&p)?);
    p.plan_id = change_plan::sha(&bytes);
    Ok(p)
}
pub fn validate_plan(path: &Path, relative: &str, p: &Plan) -> Result<PlanValidation> {
    let rebuilt = plan(
        path,
        relative,
        &Edit {
            expected_source_sha256: p.source.sha256.clone(),
            asset_kind: p.asset_kind,
            index: p.index,
            expected_name: p.asset_name.clone(),
        },
    )?;
    if &rebuilt != p {
        bail!("Asset removal manifest differs from recomputed preview");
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
    let d = f.read_gamedata()?;
    let (count, names): (u32, Vec<String>) = match p.asset_kind {
        Kind::Image => (
            d.images_size,
            f.read_images()?.into_iter().map(|i| i.name).collect(),
        ),
        Kind::Sound => (
            d.sounds_size,
            f.read_sounds()?.into_iter().map(|s| s.name).collect(),
        ),
    };
    let (raw, streams) = apply_plan::snapshot(path)?;
    Ok(f.read_version()?.u32() == p.version
        && count.checked_add(1) == Some(p.original_asset_count)
        && names.len() == p.index
        && !names.iter().any(|n| n.eq_ignore_ascii_case(&p.asset_name))
        && !streams.contains_key(&asset_create::slot(p.asset_kind, p.index))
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
    let (raw, mut streams) = apply_plan::snapshot(stage.path())?;
    if change_plan::sha(&raw) != p.original_gamedata_sha256 {
        bail!("GameData hash mismatch");
    }
    let expected = table_plan::patch_u32(
        &raw,
        asset_create::count_tag(p.asset_kind),
        p.original_asset_count,
        p.original_asset_count - 1,
    )?;
    if change_plan::sha(&expected) != p.proposed_gamedata_sha256 {
        bail!("Proposed GameData hash mismatch");
    }
    let slot = asset_create::slot(p.asset_kind, p.index);
    if streams.remove(&slot)
        != Some((
            p.removed_stream_bytes as u64,
            p.removed_stream_sha256.clone(),
        ))
    {
        bail!("Removed stream fingerprint mismatch");
    }
    {
        let mut c = cfb::open_rw(stage.path())?;
        c.create_stream("/GameStg/GameData")?.write_all(&expected)?;
        c.remove_stream(&slot)?;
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
    if after != expected || after_streams != streams || !matches_plan(stage.path(), p)? {
        bail!("Unexpected removal side effects");
    }
    let audit = structured_audit::audit(
        stage.path(),
        &AuditQuery {
            limit: Some(1),
            ..Default::default()
        },
    )?;
    if audit.script_parse_status == ScriptParseStatus::ParserErrorReported {
        bail!("Staged parser error");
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
        .context("Cannot publish removal without overwrite")?;
    Ok(
        serde_json::json!({"schema_version":1,"operation":"asset_remove_tail","plan_id":p.plan_id,
        "output_name":name,"source":p.source,"output":output,"removed_index":p.index,"asset_name":p.asset_name,"asset_kind":p.asset_kind,
        "new_asset_count":p.original_asset_count-1,"removed_stream_sha256":p.removed_stream_sha256,
        "unchanged_other_streams":streams.len(),"script_unchanged":true,"source_unchanged":true,"mac_verified":true,"runtime_tested":false}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use vpin::vpx::{image::ImageData, pinbinary::PinBinary};
    #[test]
    fn image_tail_removal_refuses_references_and_preserves_prior_slot() -> Result<()> {
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut t = vpx::read(&path)?;
        for name in ["FirstTexture", "UnusedTexture"] {
            let mut png = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
                2,
                2,
                image::Rgb([1, 2, 3]),
            ))
            .write_to(&mut png, image::ImageFormat::Png)?;
            t.add_or_replace_image(ImageData {
                name: name.into(),
                path: format!("{name}.png"),
                width: 2,
                height: 2,
                jpeg: Some(PinBinary {
                    name: name.into(),
                    path: format!("{name}.png"),
                    internal_name: None,
                    data: png.into_inner(),
                }),
                ..Default::default()
            });
        }
        t.gamedata.backglass_image_full_desktop = "UnusedTexture".into();
        vpx::write(&path, &t)?;
        let mut e = Edit {
            expected_source_sha256: change_plan::fingerprint(&path)?.sha256,
            asset_kind: Kind::Image,
            index: 1,
            expected_name: "UnusedTexture".into(),
        };
        assert!(plan(&path, "source.vpx", &e).is_err());
        t.gamedata.backglass_image_full_desktop.clear();
        vpx::write(&path, &t)?;
        let before = change_plan::fingerprint(&path)?;
        e.expected_source_sha256 = before.sha256.clone();
        let old = apply_asset::read_stream(&path, &asset_create::slot(Kind::Image, 0))?;
        let p = plan(&path, "source.vpx", &e)?;
        apply(src.path(), out.path(), "removed.vpx", &p, |_| Ok(()))?;
        let target = out.path().join("removed.vpx");
        assert!(matches_plan(&target, &p)?);
        assert_eq!(
            apply_asset::read_stream(&target, &asset_create::slot(Kind::Image, 0))?,
            old
        );
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }
    #[test]
    fn raw_name_check_is_ascii_case_insensitive_and_wide() {
        assert!(contains_name(b"XUnUsEdY", "unused"));
        let wide: Vec<u8> = "UNUSED".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert!(contains_name(&wide, "unused"));
        assert!(!contains_name(b"other", "unused"));
    }
}
