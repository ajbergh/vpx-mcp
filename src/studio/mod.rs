mod build;
mod coordination;
mod graph;
pub(crate) mod inspect;
mod journal;
mod model;
mod reduce;
mod repair;
mod runtime;
mod snapshot;
mod visual;

use std::{ffi::OsString, path::PathBuf};

use anyhow::{Context, Result, bail};

pub fn cli(args: Vec<OsString>) -> u8 {
    match run(args) {
        Ok((report, code)) => {
            println!("{report}");
            code
        }
        Err(error) => {
            eprintln!("VPX_STUDIO_ERROR: {error:#}");
            2
        }
    }
}

fn run(args: Vec<OsString>) -> Result<(String, u8)> {
    let mut args = args.into_iter();
    let Some(command) = args.next() else {
        bail!("usage: --studio <snapshot|assemble|tasks|visual-check|runtime-check|repair> ...");
    };
    if command == "tasks" {
        return coordination::run(args.collect()).map(|report| (report, 0));
    }
    if !matches!(
        command.to_str(),
        Some("snapshot" | "assemble" | "visual-check" | "runtime-check" | "repair")
    ) {
        bail!("unknown Studio command {:?}", command);
    }
    let mut root = None;
    let mut manifest = None;
    let mut proposals = None;
    let mut request = None;
    while let Some(option) = args.next() {
        match option.to_str() {
            Some("--root") if root.is_none() => {
                root = Some(PathBuf::from(args.next().context("--root needs a path")?));
            }
            Some("--manifest") if manifest.is_none() => {
                manifest = Some(
                    args.next()
                        .context("--manifest needs a relative file")?
                        .into_string()
                        .map_err(|_| anyhow::anyhow!("manifest is not Unicode"))?,
                );
            }
            Some("--proposals") if command == "assemble" && proposals.is_none() => {
                proposals = Some(
                    args.next()
                        .context("--proposals needs a relative JSON file")?
                        .into_string()
                        .map_err(|_| anyhow::anyhow!("proposal file is not Unicode"))?,
                );
            }
            Some("--request")
                if matches!(command.to_str(), Some("runtime-check" | "repair"))
                    && request.is_none() =>
            {
                request = Some(
                    args.next()
                        .context("--request needs a relative JSON file")?
                        .into_string()
                        .map_err(|_| anyhow::anyhow!("request file is not Unicode"))?,
                );
            }
            _ => bail!("unknown or repeated Studio option {:?}", option),
        }
    }
    let root = root.context("--root is required")?;
    let manifest = manifest.as_deref().unwrap_or("studio.json");
    if command == "runtime-check" {
        let request = request.context("--request is required")?;
        return Ok((
            serde_json::to_string_pretty(&runtime::check(&root, manifest, &request)?)?,
            0,
        ));
    }
    if command == "repair" {
        let request = request.context("--request is required")?;
        return Ok((
            serde_json::to_string_pretty(&repair::run_driver(&root, manifest, &request)?)?,
            0,
        ));
    }
    if command == "snapshot" {
        return Ok((
            serde_json::to_string_pretty(&snapshot::load(&root, manifest)?)?,
            0,
        ));
    }
    if command == "visual-check" {
        let input = snapshot::load(&root, manifest)?;
        let registration = input
            .manifest
            .scenarios
            .get("visual")
            .context("workspace has no visual registration")?;
        let registration = snapshot::resolve_file(&root, registration)?;
        let (published, candidate) = build::current_candidate(&root, &input)?;
        let report = visual::check(&registration, &candidate)?;
        if report.candidate_sha256 != published.candidate_sha256 {
            bail!("Studio visual evidence does not match the current publication");
        }
        if snapshot::load(&root, manifest)?.revision != input.revision {
            bail!("Studio visual inputs changed during verification");
        }
        let code = if report.status == "pass" { 0 } else { 3 };
        return Ok((serde_json::to_string_pretty(&report)?, code));
    }
    let proposals: Vec<model::Proposal> = match proposals {
        Some(path) => serde_json::from_slice(&snapshot::read_document(&root, &path, 1024 * 1024)?)
            .context("Studio proposals must be a JSON array")?,
        None => Vec::new(),
    };
    if proposals.len() > 64 {
        bail!("Studio accepts at most 64 proposals per build");
    }
    Ok((
        serde_json::to_string_pretty(&build::assemble(&root, manifest, &proposals)?)?,
        0,
    ))
}
