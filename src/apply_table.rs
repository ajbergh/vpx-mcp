//! Apply one reviewed global table physics property to a staging copy.
use crate::{
    apply_plan,
    change_plan::{self, Fingerprint},
    structured_audit::{self, AuditQuery, Counts, ScriptParseStatus},
    table_plan::{self, Plan, Property},
    workspace::Workspace,
};
use anyhow::{Context, Result, bail};
use serde::Serialize;
use std::{
    fs::File,
    io::{self, Write},
    path::Path,
};
use vpin::vpx;

#[derive(Debug, Serialize)]
pub struct Receipt {
    pub schema_version: u32,
    pub operation: String,
    pub plan_id: String,
    pub output_name: String,
    pub source: Fingerprint,
    pub output: Fingerprint,
    pub property: Property,
    pub old_value: f32,
    pub new_value: f32,
    pub changed_biff_tag: String,
    pub unchanged_other_streams: usize,
    pub mac_verified: bool,
    pub source_unchanged: bool,
    pub script_unchanged: bool,
    pub script_parse_status: ScriptParseStatus,
    pub audit_counts: Counts,
    pub runtime_tested: bool,
}

pub(crate) fn matches_plan(path: &Path, p: &Plan) -> Result<bool> {
    let data = vpx::open(path)?.read_gamedata()?;
    Ok(p.property.read(&data).to_bits() == p.new_value.to_bits())
}

pub(crate) fn apply(
    source_root: &Path,
    output_root: &Path,
    name: &str,
    p: &Plan,
    before_publish: impl FnOnce(&Fingerprint) -> Result<()>,
) -> Result<Receipt> {
    let source = Workspace::new(source_root)?.resolve(&p.source_path)?;
    let root = apply_plan::output_directory(source_root, output_root)?;
    let target = apply_plan::output_path(&root, name)?;
    table_plan::validate_plan(&source, &p.source_path, p)?;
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
    let expected = table_plan::patch(&raw, p.property, p.old_value, p.new_value)?;
    let original_script = vpx::open(stage.path())?.read_gamedata()?.code.string;
    {
        let mut compound = cfb::open_rw(stage.path())?;
        compound
            .create_stream("/GameStg/GameData")?
            .write_all(&expected)?;
        compound.flush()?;
    }
    let mac = vpx::open(stage.path())?.compute_mac()?;
    {
        let mut compound = cfb::open_rw(stage.path())?;
        compound.create_stream("/GameStg/MAC")?.write_all(&mac)?;
        compound.flush()?;
    }
    apply_plan::require_mac(stage.path())?;
    let (after, after_streams) = apply_plan::snapshot(stage.path())?;
    if after != expected || streams != after_streams {
        bail!("Unexpected non-property stream or GameData change");
    }
    if !matches_plan(stage.path(), p)? {
        bail!("Typed property readback mismatch");
    }
    if vpx::open(stage.path())?.read_gamedata()?.code.string != original_script {
        bail!("Script changed during property edit");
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
    Ok(Receipt {
        schema_version: 1,
        operation: "table_property_replace".into(),
        plan_id: p.plan_id.clone(),
        output_name: name.into(),
        source: p.source.clone(),
        output,
        property: p.property,
        old_value: p.old_value,
        new_value: p.new_value,
        changed_biff_tag: String::from_utf8_lossy(p.property.tag()).into_owned(),
        unchanged_other_streams: streams.len(),
        mac_verified: true,
        source_unchanged: true,
        script_unchanged: true,
        script_parse_status: audit.script_parse_status,
        audit_counts: audit.total_counts,
        runtime_tested: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn verified_global_copy_preserves_source_and_refuses_collision() -> Result<()> {
        let source = tempfile::tempdir()?;
        let output = tempfile::tempdir()?;
        let path = source.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        table.gamedata.friction = 0.3;
        table.set_script("Option Explicit\r\nConst Value = 1\r\n".into());
        vpx::write(&path, &table)?;
        let before = change_plan::fingerprint(&path)?;
        let p = table_plan::plan(
            &path,
            "source.vpx",
            &table_plan::Edit {
                expected_source_sha256: before.sha256.clone(),
                property: Property::Friction,
                expected_value: 0.3,
                new_value: 0.5,
            },
        )?;
        let receipt = apply(source.path(), output.path(), "edited.vpx", &p, |_| Ok(()))?;
        let target = output.path().join("edited.vpx");
        assert!(receipt.mac_verified && receipt.script_unchanged && matches_plan(&target, &p)?);
        assert_eq!(change_plan::fingerprint(&path)?, before);
        assert!(apply(source.path(), output.path(), "edited.vpx", &p, |_| Ok(())).is_err());
        assert_eq!(change_plan::fingerprint(&target)?, receipt.output);
        assert!(
            apply(source.path(), output.path(), "blocked.vpx", &p, |_| bail!(
                "Cancelled"
            ))
            .is_err()
        );
        assert!(!output.path().join("blocked.vpx").exists());
        Ok(())
    }
}
