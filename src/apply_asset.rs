//! Apply an exact reviewed image or PCM replacement to a separate VPX copy.
use crate::{
    apply_plan, asset_patch,
    asset_plan::{self, Format, Kind, Plan, Routing},
    change_plan::{self, Fingerprint},
    structured_audit::{self, AuditQuery, Counts, ScriptParseStatus},
    workspace::Workspace,
};
use anyhow::{Context, Result, bail};
use serde::Serialize;
use std::{
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use vpin::vpx;

const MAX_PAYLOAD: u64 = 32 * 1024 * 1024;
const MAX_STREAM: u64 = MAX_PAYLOAD + 1024 * 1024;

#[derive(Debug, Serialize)]
pub struct Receipt {
    pub schema_version: u32,
    pub operation: String,
    pub plan_id: String,
    pub output_name: String,
    pub source: Fingerprint,
    pub replacement: Fingerprint,
    pub output: Fingerprint,
    pub asset_kind: Kind,
    pub index: usize,
    pub asset_name: String,
    pub old_payload_sha256: String,
    pub new_payload_sha256: String,
    pub old_payload_bytes: usize,
    pub new_payload_bytes: usize,
    pub unchanged_other_streams: usize,
    pub gamedata_unchanged: bool,
    pub mac_verified: bool,
    pub source_unchanged: bool,
    pub script_parse_status: ScriptParseStatus,
    pub audit_counts: Counts,
    pub runtime_tested: bool,
}

pub(crate) fn asset_root(source: &Path, output: &Path, assets: &Path) -> Result<PathBuf> {
    let root = dunce::canonicalize(assets)
        .with_context(|| format!("Cannot resolve VPX_ASSETS_ROOT {}", assets.display()))?;
    let out = apply_plan::output_directory(source, output)?;
    if !root.is_dir() {
        bail!(
            "VPX_ASSETS_ROOT ({}) must be an existing directory",
            root.display()
        );
    }
    if root.starts_with(&out) || out.starts_with(&root) {
        bail!(
            "VPX_ASSETS_ROOT ({}) must be disjoint from VPX_OUTPUT_ROOT ({}); choose a separate directory, for example a sibling vpx-assets folder outside the output root",
            root.display(),
            out.display()
        );
    }
    Ok(root)
}

fn read_limited(mut r: impl Read, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    r.by_ref().take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        bail!("Asset input exceeds size limit");
    }
    Ok(bytes)
}

fn input_bytes(root: &Path, p: &Plan) -> Result<Vec<u8>> {
    reviewed_payload(root, &p.replacement)
}

pub(crate) fn reviewed_payload(
    root: &Path,
    replacement: &asset_plan::Replacement,
) -> Result<Vec<u8>> {
    let resolved = asset_plan::resolve(root, &replacement.path)?;
    let bytes = read_limited(File::open(&resolved)?, MAX_PAYLOAD)?;
    if bytes.len() as u64 != replacement.fingerprint.bytes
        || change_plan::sha(&bytes) != replacement.fingerprint.sha256
    {
        bail!("Replacement no longer matches reviewed fingerprint");
    }
    let payload = match asset_plan::extension(&replacement.path)? {
        Format::PcmWav => asset_plan::wav(&bytes)?.1.to_vec(),
        _ => bytes,
    };
    if payload.len() != replacement.payload_bytes
        || change_plan::sha(&payload) != replacement.payload_sha256
    {
        bail!("Replacement payload mismatch");
    }
    Ok(payload)
}

pub(crate) fn stream_path(p: &Plan) -> PathBuf {
    let prefix = match p.asset_kind {
        Kind::Image => "Image",
        Kind::Sound => "Sound",
    };
    Path::new(std::path::MAIN_SEPARATOR_STR)
        .join("GameStg")
        .join(format!("{prefix}{}", p.index))
}

pub(crate) fn read_stream(path: &Path, stream: &Path) -> Result<Vec<u8>> {
    let mut c = cfb::open(path)?;
    read_limited(c.open_stream(stream)?, MAX_STREAM)
}

pub(crate) fn payload(path: &Path, p: &Plan, replacement: bool) -> Result<Vec<u8>> {
    let mut f = vpx::open(path)?;
    let expected = if replacement {
        &p.replacement.media
    } else {
        &p.existing_media
    };
    let data = match p.asset_kind {
        Kind::Image => {
            let images = f.read_images()?;
            let i = images.get(p.index).context("Image index missing")?;
            if i.name != p.asset_name
                || i.link.is_some()
                || i.bits.is_some()
                || i.md5_hash.is_some()
                || images
                    .iter()
                    .filter(|v| v.name.eq_ignore_ascii_case(&i.name))
                    .count()
                    != 1
            {
                bail!("Image identity or storage mismatch");
            }
            let bin = i.jpeg.as_ref().context("Inline image missing")?;
            let format = asset_plan::extension(&i.path)?;
            if asset_plan::extension(&bin.path)? != format {
                bail!("Image path format mismatch");
            }
            let actual = asset_plan::image_media(&bin.data, format)?;
            if &actual != expected {
                bail!("Decoded image metadata mismatch");
            }
            if let asset_plan::Media::Image {
                width,
                height,
                transparent_pixels,
                ..
            } = actual
            {
                if width != i.width
                    || height != i.height
                    || i.is_opaque.is_some_and(|o| o == transparent_pixels)
                {
                    bail!("Stored image metadata mismatch");
                }
            }
            bin.data.clone()
        }
        Kind::Sound => {
            let sounds = f.read_sounds()?;
            let s = sounds.get(p.index).context("Sound index missing")?;
            if s.name != p.asset_name
                || sounds
                    .iter()
                    .filter(|v| v.name.eq_ignore_ascii_case(&s.name))
                    .count()
                    != 1
                || asset_plan::extension(&s.path)? != Format::PcmWav
                || &asset_plan::stored_pcm(s)? != expected
            {
                bail!("Sound identity or PCM metadata mismatch");
            }
            let routing = Routing {
                output_target: u8::from(&s.output_target),
                volume_offset: s.volume,
                balance_offset: s.balance,
                fade_offset: s.fade,
            };
            if p.sound_routing.as_ref() != Some(&routing) {
                bail!("Sound routing mismatch");
            }
            s.data.clone()
        }
    };
    let (hash, len) = if replacement {
        (&p.replacement.payload_sha256, p.replacement.payload_bytes)
    } else {
        (&p.existing_payload_sha256, p.existing_payload_bytes)
    };
    if data.len() != len || &change_plan::sha(&data) != hash {
        bail!("Embedded payload fingerprint mismatch");
    }
    Ok(data)
}

pub(crate) fn matches_plan(path: &Path, p: &Plan) -> Result<bool> {
    Ok(payload(path, p, true).is_ok())
}

pub(crate) fn apply(
    source_root: &Path,
    output_root: &Path,
    assets: &Path,
    name: &str,
    p: &Plan,
    before_publish: impl FnOnce(&Fingerprint) -> Result<()>,
) -> Result<Receipt> {
    let source = Workspace::new(source_root)?.resolve(&p.source_path)?;
    let root = apply_plan::output_directory(source_root, output_root)?;
    let assets = asset_root(source_root, output_root, assets)?;
    let target = apply_plan::output_path(&root, name)?;
    asset_plan::validate_at(&source, &p.source_path, &assets, p)?;
    apply_plan::require_mac(&source)?;
    let replacement = input_bytes(&assets, p)?;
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
    let (before_data, mut before_streams) = apply_plan::snapshot(stage.path())?;
    let stream = stream_path(p);
    let raw = read_stream(stage.path(), &stream)?;
    let old = payload(stage.path(), p, false)?;
    if before_streams.remove(&stream) != Some((raw.len() as u64, change_plan::sha(&raw))) {
        bail!("Original stream fingerprint mismatch");
    }
    let patched = match p.asset_kind {
        Kind::Image => asset_patch::image(&raw, &old, &replacement)?,
        Kind::Sound => {
            let version = vpx::open(stage.path())?.read_version()?.u32();
            asset_patch::sound(&raw, &old, &replacement, version >= 1031)?
        }
    };
    {
        let mut compound = cfb::open_rw(stage.path())?;
        compound.create_stream(&stream)?.write_all(&patched)?;
        compound.flush()?;
    }
    let mac = vpx::open(stage.path())?.compute_mac()?;
    {
        let mut compound = cfb::open_rw(stage.path())?;
        compound.create_stream("/GameStg/MAC")?.write_all(&mac)?;
        compound.flush()?;
    }
    apply_plan::require_mac(stage.path())?;
    let (after_data, mut after_streams) = apply_plan::snapshot(stage.path())?;
    if after_streams.remove(&stream) != Some((patched.len() as u64, change_plan::sha(&patched)))
        || read_stream(stage.path(), &stream)? != patched
        || before_data != after_data
        || before_streams != after_streams
    {
        bail!("Unexpected asset stream or unrelated data change");
    }
    if !matches_plan(stage.path(), p)? {
        bail!("Typed replacement readback failed");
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
        || change_plan::fingerprint(&asset_plan::resolve(&assets, &p.replacement.path)?)?
            != p.replacement.fingerprint
    {
        bail!("Source or replacement changed before publication");
    }
    before_publish(&output)?;
    stage
        .persist_noclobber(&target)
        .map_err(|e| e.error)
        .context("Cannot publish without overwrite")?;
    Ok(Receipt {
        schema_version: 1,
        operation: "asset_replacement".into(),
        plan_id: p.plan_id.clone(),
        output_name: name.into(),
        source: p.source.clone(),
        replacement: p.replacement.fingerprint.clone(),
        output,
        asset_kind: p.asset_kind,
        index: p.index,
        asset_name: p.asset_name.clone(),
        old_payload_sha256: p.existing_payload_sha256.clone(),
        new_payload_sha256: p.replacement.payload_sha256.clone(),
        old_payload_bytes: p.existing_payload_bytes,
        new_payload_bytes: p.replacement.payload_bytes,
        unchanged_other_streams: before_streams.len(),
        gamedata_unchanged: true,
        mac_verified: true,
        source_unchanged: true,
        script_parse_status: audit.script_parse_status,
        audit_counts: audit.total_counts,
        runtime_tested: false,
    })
}
