//! Conservative append-only creation. Generate one default item in a private
//! minimal table using the pinned VPin writer; never serialize the source.
use anyhow::{Context,Result,bail};
use schemars::JsonSchema;
use serde::{Deserialize,Serialize};
use std::path::{Path,PathBuf};
use vpin::vpx::{self,gameitem::{GameItemEnum,flipper::Flipper,bumper::Bumper,kicker::Kicker,light::Light,plunger::Plunger,spinner::Spinner,gate::Gate,primitive::Primitive}};
use crate::{apply_plan,apply_property,change_plan::{self,Fingerprint,PlanValidation},table_plan};

#[derive(Debug,Clone,Copy,PartialEq,Eq,Serialize,Deserialize,JsonSchema)]
#[serde(rename_all="snake_case")]
pub enum Kind{Flipper,Bumper,Kicker,Light,Plunger,Spinner,Gate,Primitive}
#[derive(Debug,Clone,Serialize,Deserialize,JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Edit{
    pub expected_source_sha256:String,
    pub kind:Kind,
    pub name:String,
    pub x:f32,
    pub y:f32,
}
#[derive(Debug,Clone,PartialEq,Serialize,Deserialize,JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Plan{
    pub schema_version:u32,
    pub plan_id:String,
    pub operation:String,
    pub source_path:String,
    pub source:Fingerprint,
    pub kind:Kind,
    pub item_name:String,
    pub item_type:String,
    pub x:f32,
    pub y:f32,
    pub new_index:usize,
    pub original_item_count:u32,
    pub version:u32,
    pub new_stream_sha256:String,
    pub new_stream_bytes:usize,
    pub apply_enabled:bool,
}
pub(crate) fn item_path(index:usize)->PathBuf{
    PathBuf::from(std::path::MAIN_SEPARATOR_STR).join("GameStg").join(format!("GameItem{index}"))
}
fn valid_name(s:&str)->bool{
    // Restrictive script-friendly identifier; no claim of VBScript namespace
    // or runtime uniqueness beyond existing stored items and collections.
    !s.is_empty()&&s.len()<=31&&s.as_bytes()[0].is_ascii_alphabetic()
        &&s.bytes().all(|c|c.is_ascii_alphanumeric()||c==b'_')
}
pub(crate) fn generate(kind:Kind,name:&str,x:f32,y:f32)->Result<(u32,String,Vec<u8>)>{
    let dir=tempfile::tempdir()?;
    let path=dir.path().join("template.vpx");
    vpx::new_minimal_vpx(&path)?;
    let mut table=vpx::read(&path)?;
    let item=match kind{
        Kind::Flipper=>{let mut v=Flipper::default();v.name=name.into();v.center.x=x;v.center.y=y;GameItemEnum::Flipper(v)}
        Kind::Bumper=>{let mut v=Bumper::default();v.name=name.into();v.center.x=x;v.center.y=y;GameItemEnum::Bumper(v)}
        Kind::Kicker=>{let mut v=Kicker::default();v.name=name.into();v.center.x=x;v.center.y=y;GameItemEnum::Kicker(v)}
        Kind::Light=>{let mut v=Light::default();v.name=name.into();v.center.x=x;v.center.y=y;GameItemEnum::Light(v)}
        Kind::Plunger=>{let mut v=Plunger::default();v.name=name.into();v.center.x=x;v.center.y=y;GameItemEnum::Plunger(v)}
        Kind::Spinner=>{let mut v=Spinner::default();v.name=name.into();v.center.x=x;v.center.y=y;GameItemEnum::Spinner(v)}
        Kind::Gate=>{let mut v=Gate::default();v.name=name.into();v.center.x=x;v.center.y=y;GameItemEnum::Gate(v)}
        Kind::Primitive=>{let mut v=Primitive::default();v.name=name.into();v.position.x=x;v.position.y=y;GameItemEnum::Primitive(Box::new(v))}
    };
    let item_type=item.type_name();
    table.add_game_item(item);
    vpx::write(&path,&table)?;
    let raw=apply_property::read_item_at(&path,0)?;
    let version=vpx::open(&path)?.read_version()?.u32();
    if !matches_item(&vpx::gameitem::read(&raw)?,kind,name,x,y){bail!("Generated object readback mismatch");}
    Ok((version,item_type,raw))
}
pub(crate) fn matches_item(item:&GameItemEnum,kind:Kind,name:&str,x:f32,y:f32)->bool{
    if item.name()!=name||item.is_locked()!=Some(false){return false;}
    let (cx,cy)=match (kind,item){
        (Kind::Flipper,GameItemEnum::Flipper(v))=>(v.center.x,v.center.y),
        (Kind::Bumper,GameItemEnum::Bumper(v))=>(v.center.x,v.center.y),
        (Kind::Kicker,GameItemEnum::Kicker(v))=>(v.center.x,v.center.y),
        (Kind::Light,GameItemEnum::Light(v))=>(v.center.x,v.center.y),
        (Kind::Plunger,GameItemEnum::Plunger(v))=>(v.center.x,v.center.y),
        (Kind::Spinner,GameItemEnum::Spinner(v))=>(v.center.x,v.center.y),
        (Kind::Gate,GameItemEnum::Gate(v))=>(v.center.x,v.center.y),
        (Kind::Primitive,GameItemEnum::Primitive(v))=>(v.position.x,v.position.y),
        _=>return false,
    };
    cx.to_bits()==x.to_bits()&&cy.to_bits()==y.to_bits()
}
pub fn plan(path:&Path,relative:&str,edit:&Edit)->Result<Plan>{
    if !valid_name(&edit.name)||!edit.x.is_finite()||!edit.y.is_finite(){bail!("Invalid name or position");}
    let source=change_plan::fingerprint(path)?;
    if source.sha256!=edit.expected_source_sha256{bail!("Source fingerprint mismatch");}
    let mut file=vpx::open(path)?;
    let version=file.read_version()?.u32();
    let data=file.read_gamedata()?;
    if data.locked.unwrap_or(0)&1!=0{bail!("Table is editor-locked");}
    if !(data.left..=data.right).contains(&edit.x)||!(data.top..=data.bottom).contains(&edit.y){
        bail!("Object center must be within stored playfield bounds");
    }
    let items=file.read_gameitems()?;
    if items.len()!=data.gameitems_size as usize||items.len()>=10000{bail!("Unsupported game-item count");}
    if items.iter().any(|i|i.name().eq_ignore_ascii_case(&edit.name))
        ||file.read_collections()?.iter().any(|c|c.name.eq_ignore_ascii_case(&edit.name)){
        bail!("Object or collection name already exists");
    }
    let (raw,streams)=apply_plan::snapshot(path)?;
    let prefix=PathBuf::from(std::path::MAIN_SEPARATOR_STR).join("GameStg");
    let slot_count=streams.keys().filter(|p|p.parent()==Some(prefix.as_path())
        &&p.file_name().and_then(|s|s.to_str()).is_some_and(|s|s.to_ascii_lowercase().starts_with("gameitem"))).count();
    if slot_count!=items.len()||(0..items.len()).any(|i|!streams.contains_key(&item_path(i))){
        bail!("Noncanonical game-item stream slots");
    }
    table_plan::patch_u32(&raw,b"SEDT",data.gameitems_size,data.gameitems_size+1)?;
    let (generated_version,item_type,generated)=generate(edit.kind,&edit.name,edit.x,edit.y)?;
    if generated_version!=version{bail!("Source format version differs from pinned default authoring template");}
    if change_plan::fingerprint(path)?!=source{bail!("Source changed during planning");}
    let mut p=Plan{schema_version:1,plan_id:String::new(),operation:"preview_item_append".into(),
        source_path:relative.into(),source,kind:edit.kind,item_name:edit.name.clone(),item_type,
        x:edit.x,y:edit.y,new_index:items.len(),original_item_count:data.gameitems_size,version,
        new_stream_sha256:change_plan::sha(&generated),new_stream_bytes:generated.len(),apply_enabled:false};
    let mut bytes=b"vpx-mcp-item-append-v1\0".to_vec();bytes.extend(serde_json::to_vec(&p)?);
    p.plan_id=change_plan::sha(&bytes);
    Ok(p)
}
pub fn validate_plan(path:&Path,relative:&str,p:&Plan)->Result<PlanValidation>{
    if p.schema_version!=1||p.operation!="preview_item_append"||p.source_path!=relative||p.apply_enabled{
        bail!("Unsupported item append plan");
    }
    let rebuilt=plan(path,relative,&Edit{expected_source_sha256:p.source.sha256.clone(),
        kind:p.kind,name:p.item_name.clone(),x:p.x,y:p.y})?;
    if serde_json::to_vec(&rebuilt)?!=serde_json::to_vec(p)?{bail!("Item append plan differs from recomputed preview");}
    Ok(PlanValidation{schema_version:1,plan_id:rebuilt.plan_id,source:rebuilt.source,
        status:"matches_current_source_preview_only".into(),apply_enabled:false})
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn deterministic_append_preview_for_each_kind()->Result<()>{
        let dir=tempfile::tempdir()?;
        let path=dir.path().join("source.vpx");vpx::new_minimal_vpx(&path)?;
        let source=change_plan::fingerprint(&path)?;
        for kind in [Kind::Flipper,Kind::Bumper,Kind::Kicker,Kind::Light,Kind::Plunger,Kind::Spinner,Kind::Gate,Kind::Primitive]{
            let mut e=Edit{expected_source_sha256:source.sha256.clone(),kind,name:"NewItem".into(),x:100.0,y:200.0};
            let p=plan(&path,"source.vpx",&e)?;
            assert_eq!(validate_plan(&path,"source.vpx",&p)?.plan_id,p.plan_id);
            let mut changed=p.clone();changed.x=200.0;
            assert!(validate_plan(&path,"source.vpx",&changed).is_err());
            e.x=-100000.0;
            assert!(plan(&path,"source.vpx",&e).is_err());
        }
        assert_eq!(change_plan::fingerprint(&path)?,source);
        Ok(())
    }
}
