mod model;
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
        bail!("usage: --studio snapshot --root <path> [--manifest <relative-json>]");
    };
    if command != "snapshot" {
        bail!("unknown Studio command {:?}", command);
    }
    let mut root = None;
    let mut manifest = None;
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
            _ => bail!("unknown or repeated Studio option {:?}", option),
        }
    }
    let root = root.context("--root is required")?;
    let snapshot = snapshot::load(&root, manifest.as_deref().unwrap_or("studio.json"))?;
    Ok(serde_json::to_string_pretty(&snapshot)?)
}
