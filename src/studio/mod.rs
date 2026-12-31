mod build;
mod coordination;
mod graph;
mod journal;
mod model;
mod reduce;
mod snapshot;

use std::{ffi::OsString, path::PathBuf};

use anyhow::{Context, Result, bail};

pub fn cli(args: Vec<OsString>) -> u8 {
    match run(args) {
        Ok(report) => {
            println!("{report}");
            0
        }
        Err(error) => {
            eprintln!("VPX_STUDIO_ERROR: {error:#}");
            2
        }
    }
}

fn run(args: Vec<OsString>) -> Result<String> {
    let mut args = args.into_iter();
    let Some(command) = args.next() else {
        bail!("usage: --studio <snapshot|assemble|tasks> ...");
    };
    if command == "tasks" {
        return coordination::run(args.collect());
    }
    if command != "snapshot" && command != "assemble" {
        bail!("unknown Studio command {:?}", command);
    }
    let mut root = None;
    let mut manifest = None;
    let mut proposals = None;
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
            _ => bail!("unknown or repeated Studio option {:?}", option),
        }
    }
    let root = root.context("--root is required")?;
    let manifest = manifest.as_deref().unwrap_or("studio.json");
    if command == "snapshot" {
        return Ok(serde_json::to_string_pretty(&snapshot::load(
            &root, manifest,
        )?)?);
    }
    let proposals: Vec<model::Proposal> = match proposals {
        Some(path) => serde_json::from_slice(&snapshot::read_document(&root, &path, 1024 * 1024)?)
            .context("Studio proposals must be a JSON array")?,
        None => Vec::new(),
    };
    if proposals.len() > 64 {
        bail!("Studio accepts at most 64 proposals per build");
    }
    Ok(serde_json::to_string_pretty(&build::assemble(
        &root, manifest, &proposals,
    )?)?)
}
