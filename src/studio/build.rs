//! Staged specialist builds and atomic promotion of a candidate reference.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{
    model::{Proposal, Snapshot},
    reduce, snapshot,
};
use crate::{
    build_receipt::{
        self, BuildReceipt, CandidateDigest, FileDigest, InputDigest, Stage, StageStatus,
    },
    change_plan, design, layout_check, project,
};

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Published {
    pub schema_version: u32,
    pub snapshot_revision: String,
    pub run: String,
    pub normalized_design_sha256: String,
    pub semantic_snapshot_sha256: String,
    pub candidate_sha256: String,
    pub tool_sha256: String,
    pub receipt_sha256: String,
}

pub(crate) fn assemble(root: &Path, manifest: &str, proposals: &[Proposal]) -> Result<Published> {
    let root = std::path::absolute(root)?;
    let inputs = snapshot::load(&root, manifest)?;
    let normalized = serde_json::to_vec_pretty(&reduce::reduce(&inputs, proposals)?)?;
    let machine = design::parse(&normalized)?;
    let layout = layout_check::analyse(&machine, None)?;
    let blockers: Vec<_> = layout
        .issues
        .iter()
        .filter(|issue| issue.code != "crossing_at_separate_elevations")
        .map(|issue| format!("{} ({})", issue.code, issue.ids.join(", ")))
        .collect();
    if !blockers.is_empty() {
        bail!("Studio layout blocked by {}", blockers.join("; "));
    }
    if !layout.shot_graph.complete || !layout.shot_graph.cycle {
        bail!("Studio layout is missing required static shot stages");
    }

    let run_root = root.join(&inputs.manifest.run_root);
    fs::create_dir_all(&run_root)?;
    studio_directory(&run_root)?;
    let lock_path = run_root.join("publish.lock");
    let lock = match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&lock_path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            require_regular(&lock_path)?;
            fs::OpenOptions::new().write(true).open(&lock_path)?
        }
        Err(error) => return Err(error.into()),
    };
    lock.lock()
        .context("cannot lock Studio candidate publication")?;
    recheck(&root, manifest, &inputs)?;

    let staging = studio_directory(&run_root.join("staging"))?;
    let revisions = studio_directory(&run_root.join("revisions"))?;
    let stage = tempfile::Builder::new()
        .prefix("run-")
        .tempdir_in(staging)?;
    let design_path = stage.path().join("machine.json");
    fs::write(&design_path, &normalized)?;
    let build_root = stage.path().join("build");
    let compiled = match texture(&root, &inputs)? {
        Some(image) => design::compile_with_texture(&design_path, &build_root, image)?,
        None => design::compile(&design_path, &build_root)?,
    };
    if compiled.status != "compiled" {
        let details: Vec<_> = compiled
            .issues
            .iter()
            .map(|issue| format!("{}: {}", issue.code, issue.message))
            .collect();
        bail!("Studio compile failed: {}", details.join("; "));
    }
    let candidate = compiled
        .candidate
        .as_ref()
        .context("Studio compile returned no candidate")?;
    if !candidate.mac_verified {
        bail!("Studio candidate failed container verification");
    }
    let layout_json = serde_json::to_vec_pretty(&layout)?;
    let compile_json = serde_json::to_vec_pretty(&compiled)?;
    let design_sha = change_plan::sha(&normalized);
    let tool_sha = change_plan::fingerprint(&std::env::current_exe()?)?.sha256;
    let receipt = make_receipt(
        &inputs,
        proposals,
        &layout,
        &layout_json,
        &compile_json,
        candidate,
        &design_sha,
        &tool_sha,
    )?;
    fs::write(stage.path().join("layout-report.json"), layout_json)?;
    fs::write(stage.path().join("compile-report.json"), compile_json)?;
    fs::write(
        stage.path().join("receipt.json"),
        serde_json::to_vec_pretty(&receipt)?,
    )?;

    let name = stage
        .path()
        .file_name()
        .and_then(|part| part.to_str())
        .context("invalid generated run name")?
        .to_owned();
    let published = Published {
        schema_version: 1,
        snapshot_revision: inputs.revision.clone(),
        run: name.clone(),
        normalized_design_sha256: design_sha,
        semantic_snapshot_sha256: compiled
            .semantic_snapshot_sha256
            .context("Studio compile returned no semantic digest")?,
        candidate_sha256: candidate.sha256.clone(),
        tool_sha256: tool_sha,
        receipt_sha256: receipt
            .receipt_sha256
            .context("Studio build returned no receipt digest")?,
    };
    fs::write(
        stage.path().join("publication.json"),
        serde_json::to_vec_pretty(&published)?,
    )?;
    for file in [
        "machine.json",
        "layout-report.json",
        "compile-report.json",
        "receipt.json",
        "publication.json",
        "build/candidate.vpx",
        "build/ownership.json",
    ] {
        fs::OpenOptions::new()
            .write(true)
            .open(stage.path().join(file))?
            .sync_all()?;
    }
    sync_directory(&stage.path().join("build"))?;
    sync_directory(stage.path())?;
    let pointer = run_root.join("current.json");
    match fs::symlink_metadata(&pointer) {
        Ok(_) => require_regular(&pointer)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
        Err(error) => return Err(error.into()),
    }
    let mut pending = tempfile::NamedTempFile::new_in(&run_root)?;
    serde_json::to_writer_pretty(&mut pending, &published)?;
    pending.flush()?;
    pending.as_file().sync_all()?;
    recheck(&root, manifest, &inputs)?;
    project::require_absent(&revisions.join(&name), "Studio revision")?;
    fs::rename(stage.path(), revisions.join(&name))?;
    sync_directory(&revisions)?;
    pending
        .persist(pointer)
        .context("cannot replace current Studio publication reference")?;
    sync_directory(&run_root).context("Studio pointer was replaced but directory sync failed")?;
    Ok(published)
}

fn texture(root: &Path, inputs: &Snapshot) -> Result<Option<vpin::vpx::image::ImageData>> {
    use crate::asset_plan::{Format, Media, image_media};
    use vpin::vpx::{image::ImageData, pinbinary::PinBinary};

    let Some(file) = inputs
        .manifest
        .assets
        .get("playfield")
        .filter(|path| path.ends_with(".png"))
    else {
        return Ok(None);
    };
    let data = snapshot::read_document(root, file, 32 * 1024 * 1024)?;
    if inputs.input_digests.get("asset:playfield") != Some(&change_plan::sha(&data)) {
        bail!("Studio playfield texture changed during assembly");
    }
    let Media::Image {
        width,
        height,
        transparent_pixels,
        ..
    } = image_media(&data, Format::Png)?
    else {
        bail!("Studio playfield must be a supported PNG image");
    };
    let name = "StudioPlayfield";
    let path = "StudioPlayfield.png";
    Ok(Some(ImageData {
        name: name.into(),
        path: path.into(),
        width,
        height,
        is_opaque: Some(!transparent_pixels),
        jpeg: Some(PinBinary {
            name: name.into(),
            path: path.into(),
            internal_name: None,
            data,
        }),
        ..Default::default()
    }))
}

pub(crate) fn current_candidate(root: &Path, inputs: &Snapshot) -> Result<(Published, PathBuf)> {
    let directory = &inputs.manifest.run_root;
    let published: Published = serde_json::from_slice(&snapshot::read_document(
        root,
        &format!("{directory}/current.json"),
        16 * 1024,
    )?)?;
    if published.schema_version != 1 || published.snapshot_revision != inputs.revision {
        bail!("Studio publication does not match the current snapshot");
    }
    let name = project::safe_relative_path(&published.run, "Studio published run")?;
    if name.components().count() != 1 {
        bail!("Studio published run must be one directory name");
    }
    let candidate = snapshot::resolve_file(
        root,
        &format!(
            "{directory}/revisions/{}/build/candidate.vpx",
            published.run
        ),
    )?;
    Ok((published, candidate))
}

fn sync_directory(path: &Path) -> Result<()> {
    #[cfg(unix)]
    fs::File::open(path)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn recheck(root: &Path, manifest: &str, expected: &Snapshot) -> Result<()> {
    if snapshot::load(root, manifest)?.revision != expected.revision {
        bail!("Studio inputs changed before candidate publication");
    }
    Ok(())
}

fn studio_directory(path: &Path) -> Result<PathBuf> {
    match fs::create_dir(path) {
        Ok(()) => (),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => (),
        Err(error) => return Err(error.into()),
    }
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_dir() || project::is_reparse(&metadata) {
        bail!("Studio run directory must be an unlinked directory");
    }
    Ok(path.to_path_buf())
}

fn require_regular(path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || project::is_reparse(&metadata) {
        bail!("Studio run state must be an unlinked regular file");
    }
    Ok(())
}

fn make_receipt(
    inputs: &Snapshot,
    proposals: &[Proposal],
    layout: &layout_check::Report,
    layout_json: &[u8],
    compile_json: &[u8],
    candidate: &design::CandidateReport,
    design_sha: &str,
    tool_sha: &str,
) -> Result<BuildReceipt> {
    let mut digests: Vec<_> = inputs
        .input_digests
        .iter()
        .map(|(key, sha256)| InputDigest {
            id: key.replace(':', "."),
            kind: key.split(':').next().unwrap_or("layout").to_owned(),
            sha256: sha256.clone(),
        })
        .collect();
    digests.push(InputDigest {
        id: "tool".into(),
        kind: "executable".into(),
        sha256: tool_sha.into(),
    });
    for proposal in proposals {
        digests.push(InputDigest {
            id: format!("proposal.{}", proposal.task_id),
            kind: "proposal".into(),
            sha256: change_plan::sha(&serde_json::to_vec(proposal)?),
        });
    }
    let receipt = BuildReceipt {
        schema_version: 1,
        inputs: digests,
        design: FileDigest {
            file: "machine.json".into(),
            sha256: design_sha.into(),
        },
        candidate: Some(CandidateDigest {
            file: candidate.file_name.clone(),
            sha256: candidate.sha256.clone(),
            bytes: candidate.bytes,
            mac_verified: candidate.mac_verified,
        }),
        stages: vec![
            Stage {
                name: "layout".into(),
                status: if layout.issues.is_empty() {
                    StageStatus::Passed
                } else {
                    StageStatus::NeedsEvidence
                },
                report_sha256: Some(change_plan::sha(layout_json)),
            },
            Stage {
                name: "shot_stage_presence".into(),
                status: StageStatus::Passed,
                report_sha256: Some(change_plan::sha(layout_json)),
            },
            Stage {
                name: "compile_and_container".into(),
                status: StageStatus::Passed,
                report_sha256: Some(change_plan::sha(compile_json)),
            },
            Stage {
                name: "extracted_tree".into(),
                status: StageStatus::Skipped,
                report_sha256: None,
            },
        ],
        runtime: None,
        remaining_unknowns: vec![
            "Gameplay and rendering pending".into(),
            "Physical shot connectivity and ball return pending".into(),
            "Extracted-tree preflight requires an extracted tree".into(),
        ],
        receipt_sha256: None,
    };
    build_receipt::normalize(&receipt)
}
