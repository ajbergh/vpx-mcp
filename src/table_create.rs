//! Create a new minimal VPX without replacing any existing file.
use crate::{
    apply_plan,
    change_plan::{self, Fingerprint},
    source_write,
};
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::Path;
use vpin::vpx;

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub confirm_create: bool,
}
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Receipt {
    pub schema_version: u32,
    pub operation: String,
    pub path: String,
    pub output: Fingerprint,
    pub version: u32,
    pub game_items: u32,
    pub mac_verified: bool,
    pub runtime_tested: bool,
}
pub(crate) fn create_at(root: &Path, name: &str, req: &Request) -> Result<Receipt> {
    if !req.confirm_create {
        bail!("Explicit creation confirmation required");
    }
    let root = dunce::canonicalize(root)?;
    if !root.is_dir() {
        bail!("Table root must exist");
    }
    let target = apply_plan::output_path(&root, name)?;
    // Windows reserved basenames are rejected on every platform for portability.
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    ) {
        bail!("Reserved destination filename");
    }
    // Generate into a unique private directory, then copy to an adjacent
    // publication file. The upstream constructor truncates its input path.
    let scratch = tempfile::Builder::new()
        .prefix(".vpx-mcp-new-")
        .tempdir_in(&root)?;
    let generated = scratch.path().join("blank.vpx");
    vpx::new_minimal_vpx(&generated)?;
    apply_plan::require_mac(&generated)?;
    let (version, count) = {
        let mut f = vpx::open(&generated)?;
        let version = f.read_version()?.u32();
        let d = f.read_gamedata()?;
        if d.gameitems_size != 0
            || !f.read_gameitems()?.is_empty()
            || !d.code.string.trim().is_empty()
        {
            bail!("Generated template is not an empty table");
        }
        (version, d.gameitems_size)
    };
    let mut stage = tempfile::Builder::new()
        .prefix(".vpx-mcp-new-")
        .suffix(".tmp")
        .tempfile_in(&root)?;
    source_write::copy_sync(&generated, stage.as_file_mut())?;
    let output = change_plan::fingerprint(stage.path())?;
    if output != change_plan::fingerprint(&generated)? {
        bail!("Publication copy differs from generated template");
    }
    stage
        .persist_noclobber(&target)
        .map_err(|e| e.error)
        .context("Cannot create without overwrite")?;
    Ok(Receipt {
        schema_version: 1,
        operation: "create_minimal_table".into(),
        path: name.into(),
        output,
        version,
        game_items: count,
        mac_verified: true,
        runtime_tested: false,
    })
}
pub fn create(root: &Path, name: &str, req: &Request) -> Result<Receipt> {
    if !source_write::enabled() {
        bail!("MCP source writes disabled");
    }
    source_write::output_root(root)?;
    create_at(root, name, req)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn minimal_creation_is_no_clobber_and_confined() -> Result<()> {
        let root = tempfile::tempdir()?;
        let yes = Request {
            confirm_create: true,
        };
        assert!(
            create_at(
                root.path(),
                "no.vpx",
                &Request {
                    confirm_create: false
                }
            )
            .is_err()
        );
        for name in ["../escape.vpx", "folder/new.vpx", "CON.vpx", "not.txt"] {
            assert!(create_at(root.path(), name, &yes).is_err());
        }
        let receipt = create_at(root.path(), "New.vpx", &yes)?;
        assert_eq!(receipt.game_items, 0);
        assert_eq!(
            change_plan::fingerprint(&root.path().join("New.vpx"))?,
            receipt.output
        );
        assert!(create_at(root.path(), "New.vpx", &yes).is_err());
        assert_eq!(
            change_plan::fingerprint(&root.path().join("New.vpx"))?,
            receipt.output
        );
        assert_eq!(std::fs::read_dir(root.path())?.count(), 1);
        Ok(())
    }
}
