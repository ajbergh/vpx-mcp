//! Bounded local backup catalog and integrity inspection. No binary content
//! or script fragments are exposed. Evidence is not authenticated provenance.
use anyhow::{Context,Result,bail};
use schemars::JsonSchema;
use serde::{Deserialize,Serialize};
use std::{fs::{self,File},io::Read,path::{Path,PathBuf}};
use crate::{change_plan::{self,Fingerprint},apply_plan,source_write,workspace::Workspace};

const MAX_RECORD:u64=256*1024;
const MAX_DIRS:usize=10000;

#[derive(Debug,Deserialize,Serialize)]
pub(crate) struct Evidence {
    pub schema_version:u32,
    pub source_path:String,
    #[serde(default)]
    pub source_root:Option<PathBuf>,
    pub plan_id:String,
    pub original:Fingerprint,
    pub candidate:Fingerprint,
}

#[derive(Debug,Clone,Default,Deserialize,Serialize,JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Query {
    pub start_index:Option<usize>,
    pub limit:Option<usize>,
}
#[derive(Debug,Deserialize,Serialize,JsonSchema)]
pub struct Entry {
    pub backup_directory:String,
    pub plan_id:String,
    pub original:Fingerprint,
    pub candidate:Fingerprint,
    pub root_bound:bool,
}
#[derive(Debug,Deserialize,Serialize,JsonSchema)]
pub struct Page {
    pub schema_version:u32,
    pub total_matching:usize,
    pub skipped_invalid_records:usize,
    pub entries:Vec<Entry>,
    pub next_index:Option<usize>,
}
#[derive(Debug,Deserialize,Serialize,JsonSchema)]
pub struct Inspection {
    pub schema_version:u32,
    pub entry:Entry,
    pub original_matches_record:bool,
    pub candidate_matches_record:bool,
    pub original_mac_verified:bool,
    pub candidate_mac_verified:bool,
    pub current:Fingerprint,
    pub current_relation:String,
    pub restore_eligible:bool,
}

fn valid_id(id:&str)->bool {
    id.starts_with("source-write-") && (15..=80).contains(&id.len())
        && id.bytes().all(|c|c.is_ascii_alphanumeric()||c==b'-')
}
pub(crate) fn regular(path:&Path)->Result<()> {
    let m=fs::symlink_metadata(path)?;
    if !m.file_type().is_file(){bail!("Expected regular backup file");}
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes()&0x400!=0 {bail!("Backup reparse point refused");}
    }
    if dunce::canonicalize(path)?!=path {bail!("Backup path alias refused");}
    Ok(())
}
pub(crate) fn directory(output:&Path,id:&str)->Result<PathBuf> {
    if !valid_id(id){bail!("Invalid backup directory ID");}
    let path=output.join(id);
    if !fs::symlink_metadata(&path)?.file_type().is_dir()||dunce::canonicalize(&path)?!=path {
        bail!("Invalid backup directory");
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if fs::symlink_metadata(&path)?.file_attributes()&0x400!=0 {bail!("Backup reparse point refused");}
    }
    Ok(path)
}
fn hash_ok(s:&str)->bool {
    s.len()==64&&s.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))
}
pub(crate) fn evidence(dir:&Path)->Result<Evidence> {
    let path=dir.join("prepublication.json");
    regular(&path)?;
    let mut bytes=Vec::new();
    File::open(&path)?.take(MAX_RECORD+1).read_to_end(&mut bytes)?;
    if bytes.len() as u64>MAX_RECORD{bail!("Backup evidence too large");}
    let e:Evidence=serde_json::from_slice(&bytes)?;
    if e.schema_version!=1||!hash_ok(&e.plan_id)||!hash_ok(&e.original.sha256)||!hash_ok(&e.candidate.sha256)
        ||e.original.schema_version!=1||e.candidate.schema_version!=1 {
        bail!("Invalid backup evidence");
    }
    Ok(e)
}
fn matches_source(e:&Evidence,root:&Path,relative:&str)->bool {
    e.source_path==relative&&e.source_root.as_deref().is_none_or(|r|r==root)
}
fn entry(id:&str,e:&Evidence)->Entry {
    Entry{backup_directory:id.into(),plan_id:e.plan_id.clone(),original:e.original.clone(),
        candidate:e.candidate.clone(),root_bound:e.source_root.is_some()}
}
pub(crate) fn list_at(root:&Path,output:&Path,relative:&str,q:&Query)->Result<Page> {
    let root=dunce::canonicalize(root)?;
    let output=apply_plan::output_directory(&root,output)?;
    Workspace::new(&root)?.resolve(relative)?;
    let limit=q.limit.unwrap_or(25);
    if !(1..=100).contains(&limit){bail!("limit must be 1–100");}
    let start=q.start_index.unwrap_or(0);
    let mut matching=Vec::new();
    let mut skipped=0;
    for (index,item) in fs::read_dir(&output)?.enumerate(){
        if index>=MAX_DIRS{bail!("Backup catalog exceeds 10000 directory entries");}
        let item=item?;
        let Some(id)=item.file_name().to_str().map(str::to_owned) else{continue;};
        if !valid_id(&id){continue;}
        match directory(&output,&id).and_then(|d|evidence(&d)){
            Ok(e) if matches_source(&e,&root,relative)=>matching.push(entry(&id,&e)),
            Ok(_)=>{},
            Err(_)=>skipped+=1,
        }
    }
    matching.sort_by(|a,b|a.backup_directory.cmp(&b.backup_directory));
    let total=matching.len();
    let entries=matching.into_iter().skip(start).take(limit).collect::<Vec<_>>();
    let end=start.saturating_add(entries.len());
    Ok(Page{schema_version:1,total_matching:total,skipped_invalid_records:skipped,entries,
        next_index:(end<total).then_some(end)})
}
pub(crate) fn inspect_at(root:&Path,output:&Path,relative:&str,id:&str)->Result<Inspection>{
    let root=dunce::canonicalize(root)?;
    let output=apply_plan::output_directory(&root,output)?;
    let source=Workspace::new(&root)?.resolve(relative)?;
    let dir=directory(&output,id)?;
    let e=evidence(&dir)?;
    if !matches_source(&e,&root,relative){bail!("Backup does not belong to requested source");}
    let current=change_plan::fingerprint(&source)?;
    let verify=|name:&str,expected:&Fingerprint|->(bool,bool){
        let path=dir.join(name);
        if regular(&path).is_err(){return (false,false);}
        let hash=change_plan::fingerprint(&path).ok().as_ref()==Some(expected);
        let mac=hash&&apply_plan::require_mac(&path).is_ok();
        (hash,mac)
    };
    let (original_matches_record,original_mac_verified)=verify("original.vpx",&e.original);
    let (candidate_matches_record,candidate_mac_verified)=verify("candidate.vpx",&e.candidate);
    if change_plan::fingerprint(&source)?!=current {bail!("Source changed during inspection");}
    let relation=if current==e.original{"matches_original"}else if current==e.candidate{"matches_candidate"}else{"different_revision"};
    let restore_eligible=e.source_root.is_some()&&relation=="matches_candidate"&&original_mac_verified&&candidate_mac_verified;
    Ok(Inspection{schema_version:1,entry:entry(id,&e),original_matches_record,candidate_matches_record,
        original_mac_verified,candidate_mac_verified,current,current_relation:relation.into(),restore_eligible})
}
pub fn list(root:&Path,relative:&str,q:&Query)->Result<Page>{
    list_at(root,&source_write::output_root(root)?,relative,q)
}
pub fn inspect(root:&Path,relative:&str,id:&str)->Result<Inspection>{
    inspect_at(root,&source_write::output_root(root)?,relative,id)
}
