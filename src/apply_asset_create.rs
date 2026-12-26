//! Selective asset append publication. Only count, new stream and MAC change.
use crate::{
    apply_asset, apply_plan,
    asset_create::{self, Plan},
    asset_plan::{self, Kind},
    change_plan::{self, Fingerprint},
    structured_audit::{self, AuditQuery, ScriptParseStatus},
    table_plan,
    workspace::Workspace,
};
use anyhow::{Context, Result, bail};
use std::{
    fs::File,
    io::{self, Write},
    path::Path,
};
use vpin::vpx;

pub(crate) fn matches_plan(path: &Path, p: &Plan) -> Result<bool> {
    matches_at(path, p, p.new_index, p.original_asset_count + 1)
}
pub(crate) fn matches_at(path: &Path, p: &Plan, index: usize, final_count: u32) -> Result<bool> {
    let mut f = vpx::open(path)?;
    if f.read_version()?.u32() != p.version {
        return Ok(false);
    }
    let d = f.read_gamedata()?;
    let count = match p.asset_kind {
        Kind::Image => d.images_size,
        Kind::Sound => d.sounds_size,
    };
    if count != final_count || index >= final_count as usize {
        return Ok(false);
    }
    let raw = apply_asset::read_stream(path, &asset_create::slot(p.asset_kind, index))?;
    Ok(raw.len() == p.new_stream_bytes
        && change_plan::sha(&raw) == p.new_stream_sha256
        && asset_create::matches_payload(path, p.asset_kind, index, &p.asset_name, &p.media_input)?)
}

pub(crate) fn apply(
    source_root: &Path,
    output_root: &Path,
    assets: &Path,
    name: &str,
    p: &Plan,
    before_publish: impl FnOnce(&Fingerprint) -> Result<()>,
) -> Result<serde_json::Value> {
    let source = Workspace::new(source_root)?.resolve(&p.source_path)?;
    let root = apply_plan::output_directory(source_root, output_root)?;
    let assets = apply_asset::asset_root(source_root, output_root, assets)?;
    let target = apply_plan::output_path(&root, name)?;
    asset_create::validate_at(&source, &p.source_path, &assets, p)?;
    apply_plan::require_mac(&source)?;
    let (version, kind, new_stream) =
        asset_create::generate(&assets, &p.asset_name, &p.media_input, p.version)?;
    if version != p.version
        || kind != p.asset_kind
        || new_stream.len() != p.new_stream_bytes
        || change_plan::sha(&new_stream) != p.new_stream_sha256
    {
        bail!("Generated stream differs from reviewed manifest");
    }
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
    let slot = asset_create::slot(kind, p.new_index);
    if streams.contains_key(&slot) {
        bail!("Asset slot already exists");
    }
    let expected = table_plan::patch_u32(
        &raw,
        asset_create::count_tag(kind),
        p.original_asset_count,
        p.original_asset_count + 1,
    )?;
    {
        let mut c = cfb::open_rw(stage.path())?;
        c.create_stream("/GameStg/GameData")?.write_all(&expected)?;
        c.create_new_stream(&slot)?.write_all(&new_stream)?;
        c.flush()?;
    }
    let mac = vpx::open(stage.path())?.compute_mac()?;
    {
        let mut c = cfb::open_rw(stage.path())?;
        c.create_stream("/GameStg/MAC")?.write_all(&mac)?;
        c.flush()?;
    }
    apply_plan::require_mac(stage.path())?;
    let (after, mut after_streams) = apply_plan::snapshot(stage.path())?;
    if after_streams.remove(&slot) != Some((new_stream.len() as u64, p.new_stream_sha256.clone()))
        || after != expected
        || after_streams != streams
        || apply_asset::read_stream(stage.path(), &slot)? != new_stream
        || !matches_plan(stage.path(), p)?
    {
        bail!("Unexpected asset insertion side effects");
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
    if change_plan::fingerprint(&source)? != p.source
        || change_plan::fingerprint(&asset_plan::resolve(&assets, &p.media_input.path)?)?
            != p.media_input.fingerprint
    {
        bail!("Source or media changed before publication");
    }
    before_publish(&output)?;
    stage
        .persist_noclobber(&target)
        .map_err(|e| e.error)
        .context("Cannot publish asset without overwrite")?;
    Ok(
        serde_json::json!({"schema_version":1,"operation":"asset_append","plan_id":p.plan_id,
        "output_name":name,"source":p.source,"output":output,"asset_kind":kind,"asset_name":p.asset_name,
        "media_input":p.media_input.fingerprint,"new_index":p.new_index,"new_asset_count":p.original_asset_count+1,
        "new_stream_sha256":p.new_stream_sha256,"new_payload_sha256":p.media_input.payload_sha256,
        "unchanged_other_streams":streams.len(),"script_unchanged":true,"source_unchanged":true,
        "mac_verified":true,"runtime_tested":false}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn format_1080_image_append_preserves_version_and_source() -> Result<()> {
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let assets = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut t = vpx::read(&path)?;
        t.version = vpx::version::Version::new(1080);
        vpx::write(&path, &t)?;
        let image_path = assets.path().join("new.png");
        image::RgbImage::from_pixel(2, 2, image::Rgb([1, 2, 3])).save(&image_path)?;
        let before = change_plan::fingerprint(&path)?;
        let p = asset_create::plan_at(
            &path,
            "source.vpx",
            assets.path(),
            &asset_create::Edit {
                expected_source_sha256: before.sha256.clone(),
                asset_name: "Texture1080".into(),
                asset_path: "new.png".into(),
                expected_asset_sha256: change_plan::fingerprint(&image_path)?.sha256,
            },
        )?;
        assert_eq!(p.version, 1080);
        apply(
            src.path(),
            out.path(),
            assets.path(),
            "result.vpx",
            &p,
            |_| Ok(()),
        )?;
        let target = out.path().join("result.vpx");
        assert!(matches_plan(&target, &p)?);
        assert_eq!(vpx::open(&target)?.read_version()?.u32(), 1080);
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }
    #[test]
    fn png_jpeg_and_pcm_append_preserve_source_and_refuse_stale_media() -> Result<()> {
        use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let assets = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let before = change_plan::fingerprint(&path)?;
        for (filename, format) in [
            ("new.png", ImageFormat::Png),
            ("new.jpg", ImageFormat::Jpeg),
        ] {
            let mut bytes = std::io::Cursor::new(Vec::new());
            DynamicImage::ImageRgb8(RgbImage::from_pixel(2, 2, Rgb([200, 0, 0])))
                .write_to(&mut bytes, format)?;
            std::fs::write(assets.path().join(filename), bytes.into_inner())?;
        }
        let mut wav = b"RIFF".to_vec();
        wav.extend(40u32.to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(44100u32.to_le_bytes());
        wav.extend(88200u32.to_le_bytes());
        wav.extend(2u16.to_le_bytes());
        wav.extend(16u16.to_le_bytes());
        wav.extend(b"data");
        wav.extend(4u32.to_le_bytes());
        wav.extend([1, 0, 2, 0]);
        std::fs::write(assets.path().join("new.wav"), wav)?;
        for (i, filename) in ["new.png", "new.jpg", "new.wav"].iter().enumerate() {
            let e = asset_create::Edit {
                expected_source_sha256: before.sha256.clone(),
                asset_name: "NewAsset".into(),
                asset_path: (*filename).into(),
                expected_asset_sha256: change_plan::fingerprint(&assets.path().join(filename))?
                    .sha256,
            };
            let p = asset_create::plan_at(&path, "source.vpx", assets.path(), &e)?;
            let name = format!("output{i}.vpx");
            let receipt = apply(src.path(), out.path(), assets.path(), &name, &p, |_| Ok(()))?;
            assert_eq!(receipt["mac_verified"], true);
            assert!(matches_plan(&out.path().join(&name), &p)?);
            assert_eq!(change_plan::fingerprint(&path)?, before);
            assert!(apply(src.path(), out.path(), assets.path(), &name, &p, |_| Ok(())).is_err());
            std::fs::write(assets.path().join(filename), b"changed")?;
            assert!(
                apply(
                    src.path(),
                    out.path(),
                    assets.path(),
                    "stale.vpx",
                    &p,
                    |_| Ok(())
                )
                .is_err()
            );
            assert!(!out.path().join("stale.vpx").exists());
        }
        Ok(())
    }
}
