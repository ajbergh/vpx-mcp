//! Conservative batch publication: private alternating intermediate copies
//! reuse the existing per-operation verification gates. Only final output is
//! published to the requested destination. No partial public outputs.
use anyhow::{Context,Result,bail};
use crate::{apply_plan,apply_property,apply_table,apply_asset,asset_plan,
    batch_plan::{self,Operation,Plan},change_plan::{self,Fingerprint},property_plan,table_plan,
    workspace::Workspace};
use serde::Serialize;
use serde_json::Value;
use std::{fs::{self,File},io::{self,Write},path::Path};
use vpin::vpx;

#[derive(Debug,Serialize)]
pub struct Step {
    pub reviewed_plan_id:String,
    pub operation:String,
    pub receipt:Value,
}

#[derive(Debug,Serialize)]
pub struct Receipt {
    pub schema_version:u32,
    pub operation:String,
    pub plan_id:String,
    pub output_name:String,
    pub source:Fingerprint,
    pub output:Fingerprint,
    pub steps:Vec<Step>,
    pub all_operations_readback:bool,
    pub mac_verified:bool,
    pub source_unchanged:bool,
    pub runtime_tested:bool,
}

// Rebasing changes only source identity/path and the derived ID. Compare
// every other manifest field, not merely the intended new value.
fn semantic(value:&impl Serialize)->Result<Value> {
    let mut v=serde_json::to_value(value)?;
    let object=v.as_object_mut().context("Expected plan object")?;
    for k in ["source","source_path","plan_id"] {object.remove(k);}
    Ok(v)
}
fn equal_intent(original:&impl Serialize,rebased:&impl Serialize)->Result<()> {
    if semantic(original)?!=semantic(rebased)? {bail!("Operation meaning changed after an earlier edit");}
    Ok(())
}

pub(crate) fn matches_plan(path:&Path,p:&Plan)->Result<bool> {
    for o in &p.operations {
        let matches=match o {
            Operation::Script(s)=>{
                let data=vpx::open(path)?.read_gamedata()?;
                change_plan::sha(data.code.string.as_bytes())==s.proposed_script_sha256 &&
                    data.code.string.len()==s.proposed_script_bytes
            }
            Operation::ObjectProperty(s)=>apply_property::matches_plan(path,s)?,
            Operation::TableProperty(s)=>apply_table::matches_plan(path,s)?,
            Operation::Asset(s)=>apply_asset::matches_plan(path,s)?,
        };
        if !matches {return Ok(false);}
    }
    Ok(true)
}

pub(crate) fn apply(source_root:&Path,output_root:&Path,assets:Option<&Path>,name:&str,p:&Plan,
    before_publish:impl FnOnce(&Fingerprint)->Result<()>)->Result<Receipt> {
    let source=Workspace::new(source_root)?.resolve(&p.source_path)?;
    let root=apply_plan::output_directory(source_root,output_root)?;
    let target=apply_plan::output_path(&root,name)?;
    let assets=if p.needs_assets() {
        Some(apply_asset::asset_root(source_root,output_root,assets.context("Asset root required")?)?)
    } else {None};
    batch_plan::validate_at(&source,&p.source_path,p,assets.as_deref())?;
    apply_plan::require_mac(&source)?;
    let scratch=tempfile::Builder::new().prefix(".vpx-mcp-batch-").tempdir_in(&root)?;
    let mut current=scratch.path().join("a");
    let mut next=scratch.path().join("b");
    fs::create_dir(&current)?;
    fs::create_dir(&next)?;
    let relative="stage.vpx";
    {
        let mut input=File::open(&source)?;
        let mut copy=File::create(current.join(relative))?;
        io::copy(&mut input,&mut copy)?;
        copy.sync_all()?;
    }
    if change_plan::fingerprint(&current.join(relative))?!=p.source {bail!("Private copy differs from reviewed source");}
    let mut steps=Vec::new();
    for o in &p.operations {
        let path=current.join(relative);
        let fingerprint=change_plan::fingerprint(&path)?;
        let hash=fingerprint.sha256;
        let (operation,receipt)=match o {
            Operation::Script(s)=>{
                let b=change_plan::plan(&path,relative,&change_plan::Edit {
                    expected_source_sha256:hash,old_text:s.old_text.clone(),new_text:s.new_text.clone()})?;
                equal_intent(s,&b)?;
                ("script",serde_json::to_value(apply_plan::apply(&current,&next,relative,&b,|_|Ok(()))?)?)
            }
            Operation::ObjectProperty(s)=>{
                let b=property_plan::plan(&path,relative,&property_plan::Edit {
                    expected_source_sha256:hash,index:s.index,expected_name:s.item_name.clone(),
                    property:s.property,expected_value:s.old_value,new_value:s.new_value})?;
                equal_intent(s,&b)?;
                ("object_property",serde_json::to_value(apply_property::apply(&current,&next,relative,&b,|_|Ok(()))?)?)
            }
            Operation::TableProperty(s)=>{
                let b=table_plan::plan(&path,relative,&table_plan::Edit {
                    expected_source_sha256:hash,property:s.property,expected_value:s.old_value,new_value:s.new_value})?;
                equal_intent(s,&b)?;
                ("table_property",serde_json::to_value(apply_table::apply(&current,&next,relative,&b,|_|Ok(()))?)?)
            }
            Operation::Asset(s)=>{
                let assets=assets.as_deref().context("Asset root required")?;
                let b=asset_plan::plan_at(&path,relative,assets,s.asset_kind,&asset_plan::Edit {
                    expected_source_sha256:hash,index:s.index,expected_name:s.asset_name.clone(),
                    replacement_path:s.replacement.path.clone(),
                    expected_replacement_sha256:s.replacement.fingerprint.sha256.clone()})?;
                equal_intent(s,&b)?;
                ("asset",serde_json::to_value(apply_asset::apply(&current,&next,assets,relative,&b,|_|Ok(()))?)?)
            }
        };
        steps.push(Step {reviewed_plan_id:o.id().into(),operation:operation.into(),receipt});
        fs::remove_file(path)?;
        std::mem::swap(&mut current,&mut next);
    }
    let final_path=current.join(relative);
    if !matches_plan(&final_path,p)? {bail!("Final cumulative readback failed");}
    apply_plan::require_mac(&final_path)?;
    // Verify all original input files again before public publication.
    batch_plan::validate_at(&source,&p.source_path,p,assets.as_deref())?;
    let mut stage=tempfile::Builder::new().prefix(".vpx-mcp-stage-").suffix(".vpx").tempfile_in(&root)?;
    let mut input=File::open(&final_path)?;
    io::copy(&mut input,stage.as_file_mut())?;
    stage.as_file_mut().flush()?;
    stage.as_file().sync_all()?;
    let output=change_plan::fingerprint(stage.path())?;
    if output!=change_plan::fingerprint(&final_path)? {bail!("Final publication copy mismatch");}
    if change_plan::fingerprint(&source)?!=p.source {bail!("Source changed before publication");}
    for o in &p.operations {
        if let Operation::Asset(s)=o {
            let path=asset_plan::resolve(assets.as_deref().context("Asset root required")?,&s.replacement.path)?;
            if change_plan::fingerprint(&path)?!=s.replacement.fingerprint {bail!("Replacement changed before publication");}
        }
    }
    before_publish(&output)?;
    stage.persist_noclobber(&target).map_err(|e|e.error).context("Cannot publish batch without overwrite")?;
    Ok(Receipt {schema_version:1,operation:"batch_replace".into(),plan_id:p.plan_id.clone(),
        output_name:name.into(),source:p.source.clone(),output,steps,all_operations_readback:true,
        mac_verified:true,source_unchanged:true,runtime_tested:false})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cumulative_script_and_physics_with_no_partial_output() -> Result<()> {
        let source=tempfile::tempdir()?;
        let output=tempfile::tempdir()?;
        let path=source.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table=vpx::read(&path)?;
        table.gamedata.friction=0.3;
        table.set_script("Option Explicit\r\nConst Value = 1\r\n".into());
        vpx::write(&path,&table)?;
        let before=change_plan::fingerprint(&path)?;
        let script=Operation::Script(change_plan::plan(&path,"source.vpx",&change_plan::Edit {
            expected_source_sha256:before.sha256.clone(),old_text:"Value = 1".into(),new_text:"Value = 2".into()})?);
        let physics=Operation::TableProperty(table_plan::plan(&path,"source.vpx",&table_plan::Edit {
            expected_source_sha256:before.sha256.clone(),property:table_plan::Property::Friction,
            expected_value:0.3,new_value:0.5})?);
        let p=batch_plan::plan_at(&path,"source.vpx",&[script,physics],None)?;
        assert!(apply(source.path(),output.path(),None,"blocked.vpx",&p,|_|bail!("Cancelled")).is_err());
        assert_eq!(fs::read_dir(output.path())?.count(),0);
        let r=apply(source.path(),output.path(),None,"new.vpx",&p,|_|Ok(()))?;
        assert_eq!(r.steps.len(),2);
        assert!(matches_plan(&output.path().join("new.vpx"),&p)?);
        assert_eq!(change_plan::fingerprint(&path)?,before);
        assert!(apply(source.path(),output.path(),None,"new.vpx",&p,|_|Ok(())).is_err());
        assert_eq!(fs::read_dir(output.path())?.count(),1);
        Ok(())
    }
}
