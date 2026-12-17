//! Selective nested DPNT edits; no whole-item reserialization.
use anyhow::{Context,Result,bail};
use serde::{Serialize,Deserialize};
use schemars::JsonSchema;
use std::{path::Path,fs::File,io::{self,Write},ops::Range};
use vpin::vpx::{self,gameitem::{GameItemEnum,dragpoint::DragPoint}};
use crate::{apply_plan,apply_property,item_create,item_patch,geometry::{self,Point},
    change_plan::{self,Fingerprint,PlanValidation},structured_audit::{self,AuditQuery,ScriptParseStatus},workspace::Workspace};

#[derive(Debug,Clone,Copy,PartialEq,Serialize,Deserialize,JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Value{pub x:f32,pub y:f32,pub z:f32,pub smooth:bool}
impl Value{
    fn read(p:&DragPoint)->Self{Self{x:p.x,y:p.y,z:p.z,smooth:p.smooth}}
    fn same(self,o:Self)->bool{self.x.to_bits()==o.x.to_bits()&&self.y.to_bits()==o.y.to_bits()
        &&self.z.to_bits()==o.z.to_bits()&&self.smooth==o.smooth}
}
#[derive(Debug,Clone,PartialEq,Serialize,Deserialize,JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Change{pub point_index:usize,pub expected:Value,pub proposed:Value}
#[derive(Debug,Clone,PartialEq,Serialize,Deserialize,JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Edit{pub expected_source_sha256:String,pub index:usize,pub expected_name:String,pub changes:Vec<Change>}
#[derive(Debug,Clone,PartialEq,Serialize,Deserialize,JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Plan{
    pub schema_version:u32,pub plan_id:String,pub operation:String,pub source_path:String,pub source:Fingerprint,
    pub index:usize,pub item_name:String,pub item_type:String,pub changes:Vec<Change>,
    pub original_stream_sha256:String,pub proposed_stream_sha256:String,pub proposed_stream_bytes:usize,
    pub apply_enabled:bool,
}
fn points(item:&GameItemEnum)->Result<(&[DragPoint],bool)>{
    Ok(match item{
        GameItemEnum::Wall(v)=>(&v.drag_points,true),
        GameItemEnum::Ramp(v)=>(&v.drag_points,false),
        GameItemEnum::Rubber(v)=>(&v.drag_points,true),
        GameItemEnum::Trigger(v) if matches!(v.shape,vpin::vpx::gameitem::trigger::TriggerShape::None)&&!v.is_visible=>(&v.drag_points,true),
        _=>bail!("Point editing supports walls, ramps, rubbers and invisible polygon triggers"),

    })
}
/// Walls, ramps and rubbers use PNTS. Polygon triggers store a contiguous
/// DPNT suffix without that marker.
fn point_ranges(raw:&[u8],require_marker:bool)->Result<Vec<Range<usize>>>{
    let mut ranges=Vec::new();let mut marker=false;let mut in_points=false;
    item_patch::walk(raw,|tag,r|{
        match &tag{
            b"PNTS"=>{if !require_marker||marker||in_points||r.len()!=8{bail!("Invalid point marker");}marker=true;in_points=true;}
            b"DPNT"=>{if (require_marker&&!marker)||r.len()<=8||ranges.len()>=128{bail!("Unsupported point framing or count");}
                in_points=true;ranges.push(r.start+8..r.end);}
            _=>{if in_points{bail!("Unknown point section record");}}
        }
        Ok(())
    })?;
    if (require_marker&&!marker)||ranges.is_empty(){bail!("Missing point section");}
    Ok(ranges)
}
fn payload(raw:&[u8],r:&Range<usize>,tag:&[u8;4])->Result<Range<usize>>{
    // item_patch expects a four-byte item type prefix; use a synthetic prefix
    // solely for scanning the nested stream, never for publication.
    let mut framed=vec![0;4];framed.extend_from_slice(&raw[r.clone()]);
    let rec=item_patch::record(&framed,tag)?;
    Ok(r.start+rec.start+4..r.start+rec.end-4)
}
fn replace(raw:&mut [u8],r:Range<usize>,old:&[u8],new:&[u8])->Result<()>{
    if raw.get(r.clone())!=Some(old)||old.len()!=new.len(){bail!("Nested record differs from expected canonical value");}
    raw[r].copy_from_slice(new);Ok(())
}
fn mean(points:&[Point])->Result<(f32,f32)>{
    if points.is_empty(){bail!("Empty polygon");}
    let n=points.len() as f64;
    Ok(((points.iter().map(|p|p.x as f64).sum::<f64>()/n) as f32,
        (points.iter().map(|p|p.y as f64).sum::<f64>()/n) as f32))
}
fn trigger_center(item:&GameItemEnum,points:&[Point])->Result<Option<(f32,f32)>>{
    if let GameItemEnum::Trigger(v)=item{
        let expected=mean(points)?;
        if v.center.x.to_bits()!=expected.0.to_bits()||v.center.y.to_bits()!=expected.1.to_bits(){
            bail!("Stored trigger center does not equal the canonical control-point mean");
        }
        return Ok(Some(expected));
    }
    Ok(None)
}
/// Translate a canonical control-point item without regenerating any other
/// record. Destination x/y denotes the new first point, or the stored
/// polygon trigger center for triggers.
pub(crate) fn translate(raw:&[u8],x:f32,y:f32,bounds:(f32,f32,f32,f32))->Result<Vec<u8>>{
    let item=vpx::gameitem::read(raw)?;
    if item.is_locked()!=Some(false){bail!("Geometry object locked");}
    let (stored,closed)=points(&item)?;
    let ranges=point_ranges(raw,!matches!(&item,GameItemEnum::Trigger(_)))?;
    if ranges.len()!=stored.len()||stored.is_empty(){bail!("Geometry point count mismatch");}
    let initial:Vec<Point>=stored.iter().map(|p|Point{x:p.x,y:p.y}).collect();
    geometry::validate_points(&initial,closed)?;
    let center=trigger_center(&item,&initial)?;
    let anchor=center.unwrap_or((stored[0].x,stored[0].y));
    let dx=x as f64-anchor.0 as f64;let dy=y as f64-anchor.1 as f64;
    let mut out=raw.to_vec();let mut proposed=Vec::new();
    for (i,(p,r)) in stored.iter().zip(&ranges).enumerate(){
        if p.is_locked{bail!("Geometry contains locked point");}
        let next=if i==0&&center.is_none(){Point{x,y}}else{Point{x:(p.x as f64+dx) as f32,y:(p.y as f64+dy) as f32}};
        if !(bounds.0..=bounds.1).contains(&next.x)||!(bounds.2..=bounds.3).contains(&next.y){
            bail!("Translated point outside playfield bounds");
        }
        let xy=|a:f32,b:f32|[a.to_le_bytes(),b.to_le_bytes()].concat();
        replace(&mut out,payload(raw,r,b"VCEN")?,&xy(p.x,p.y),&xy(next.x,next.y))?;
        proposed.push(next);
    }
    geometry::validate_points(&proposed,closed)?;
    if let Some(old)=center{
        let new=mean(&proposed)?;
        if new.0.to_bits()!=x.to_bits()||new.1.to_bits()!=y.to_bits(){bail!("Translated trigger mean differs from requested center after rounding");}
        out=item_patch::center(&out,old,new)?;
    }
    let after=vpx::gameitem::read(&out)?;let (readback,_)=points(&after)?;
    trigger_center(&after,&proposed)?;
    if after.name()!=item.name()||after.type_name()!=item.type_name()||after.is_locked()!=Some(false)
        ||readback.len()!=proposed.len()||readback.iter().zip(&proposed).any(|(p,q)|p.x.to_bits()!=q.x.to_bits()||p.y.to_bits()!=q.y.to_bits()){
        bail!("Translated point readback mismatch");
    }
    Ok(out)
}
fn patch(raw:&[u8],p:&Plan)->Result<Vec<u8>>{
    let item=vpx::gameitem::read(raw)?;
    if item.name()!=p.item_name||item.type_name()!=p.item_type||item.is_locked()!=Some(false){bail!("Object identity or lock mismatch");}
    let (stored,closed)=points(&item)?;
    let ranges=point_ranges(raw,!matches!(&item,GameItemEnum::Trigger(_)))?;
    if ranges.len()!=stored.len()||p.changes.is_empty()||p.changes.len()>128{bail!("Point count mismatch");}
    let mut out=raw.to_vec();
    let initial:Vec<Point>=stored.iter().map(|p|Point{x:p.x,y:p.y}).collect();
    let center=trigger_center(&item,&initial)?;
    let mut proposed:Vec<Value>=stored.iter().map(Value::read).collect();
    let mut seen=std::collections::HashSet::new();
    for c in &p.changes{
        if !seen.insert(c.point_index){bail!("Duplicate point index");}
        let old=stored.get(c.point_index).context("Point index out of range")?;
        if old.is_locked||!Value::read(old).same(c.expected)||c.expected.same(c.proposed){bail!("Locked, stale or unchanged point");}
        if !(-1000.0..=10000.0).contains(&c.proposed.z){bail!("Point Z outside policy");}
        // Only ramps expose Z editing initially; other types keep stored Z.
        if !matches!(&item,GameItemEnum::Ramp(_))&&c.expected.z.to_bits()!=c.proposed.z.to_bits(){bail!("Z editing restricted to ramps");}
        let r=&ranges[c.point_index];
        let xy=|v:Value|[v.x.to_le_bytes(),v.y.to_le_bytes()].concat();
        let pos=payload(raw,r,b"VCEN")?;
        replace(&mut out,pos,&xy(c.expected),&xy(c.proposed))?;
        let pos=payload(raw,r,b"POSZ")?;
        replace(&mut out,pos,&c.expected.z.to_le_bytes(),&c.proposed.z.to_le_bytes())?;
        let pos=payload(raw,r,b"SMTH")?;
        replace(&mut out,pos,&u32::from(c.expected.smooth).to_le_bytes(),&u32::from(c.proposed.smooth).to_le_bytes())?;
        proposed[c.point_index]=c.proposed;
    }
    let proposed_points:Vec<Point>=proposed.iter().map(|v|Point{x:v.x,y:v.y}).collect();
    geometry::validate_points(&proposed_points,closed)?;
    if let Some(old)=center{out=item_patch::center(&out,old,mean(&proposed_points)?)?;}
    let after=vpx::gameitem::read(&out)?;
    trigger_center(&after,&proposed_points)?;
    let (readback,_)=points(&after)?;
    if after.name()!=p.item_name||after.type_name()!=p.item_type||after.is_locked()!=Some(false)
        ||readback.len()!=proposed.len()||readback.iter().zip(&proposed).any(|(a,b)|!Value::read(a).same(*b)){
        bail!("Point typed readback mismatch");
    }
    Ok(out)
}
pub fn plan(path:&Path,relative:&str,e:&Edit)->Result<Plan>{
    let source=change_plan::fingerprint(path)?;
    if source.sha256!=e.expected_source_sha256{bail!("Source fingerprint mismatch");}
    let mut f=vpx::open(path)?;let d=f.read_gamedata()?;
    if d.locked.unwrap_or(0)&1!=0{bail!("Table editor-locked");}
    let items=f.read_gameitems()?;let item=items.get(e.index).context("Object index out of range")?;
    if item.name()!=e.expected_name||item.is_locked()!=Some(false)
        ||items.iter().filter(|i|i.name().eq_ignore_ascii_case(&e.expected_name)).count()!=1{bail!("Object identity ambiguous or locked");}
    if e.changes.iter().any(|c|!(d.left..=d.right).contains(&c.proposed.x)||!(d.top..=d.bottom).contains(&c.proposed.y)){
        bail!("Proposed point outside playfield bounds");
    }
    let raw=apply_property::read_item_at(path,e.index)?;
    let mut p=Plan{schema_version:1,plan_id:String::new(),operation:"preview_control_point_edit".into(),source_path:relative.into(),
        source,index:e.index,item_name:e.expected_name.clone(),item_type:item.type_name(),changes:e.changes.clone(),
        original_stream_sha256:change_plan::sha(&raw),proposed_stream_sha256:String::new(),proposed_stream_bytes:0,apply_enabled:false};
    let changed=patch(&raw,&p)?;
    // Center-coupled trigger edits must leave the entire polygon in bounds.
    if let GameItemEnum::Trigger(v)=vpx::gameitem::read(&changed)?{
        if v.drag_points.iter().any(|q|!(d.left..=d.right).contains(&q.x)||!(d.top..=d.bottom).contains(&q.y)){
            bail!("Trigger polygon outside playfield bounds");
        }
    }
    p.proposed_stream_sha256=change_plan::sha(&changed);p.proposed_stream_bytes=changed.len();
    let mut bytes=b"vpx-mcp-control-point-edit-v1\0".to_vec();bytes.extend(serde_json::to_vec(&p)?);p.plan_id=change_plan::sha(&bytes);
    if change_plan::fingerprint(path)?!=p.source{bail!("Source changed during planning");}Ok(p)
}
pub fn validate_plan(path:&Path,relative:&str,p:&Plan)->Result<PlanValidation>{
    let rebuilt=plan(path,relative,&Edit{expected_source_sha256:p.source.sha256.clone(),index:p.index,
        expected_name:p.item_name.clone(),changes:p.changes.clone()})?;
    if serde_json::to_vec(&rebuilt)?!=serde_json::to_vec(p)?{bail!("Point manifest differs from recomputed preview");}
    Ok(PlanValidation{schema_version:1,plan_id:rebuilt.plan_id,source:rebuilt.source,status:"matches_current_source_preview_only".into(),apply_enabled:false})
}
pub(crate) fn matches_plan(path:&Path,p:&Plan)->Result<bool>{
    let raw=apply_property::read_item_at(path,p.index)?;let item=vpx::gameitem::read(&raw)?;
    let (stored,_)=points(&item)?;
    Ok(raw.len()==p.proposed_stream_bytes&&change_plan::sha(&raw)==p.proposed_stream_sha256
        &&item.name()==p.item_name&&item.type_name()==p.item_type
        &&p.changes.iter().all(|c|stored.get(c.point_index).is_some_and(|v|Value::read(v).same(c.proposed))))
}
pub(crate) fn apply(source_root:&Path,output_root:&Path,name:&str,p:&Plan,
    before_publish:impl FnOnce(&Fingerprint)->Result<()>)->Result<serde_json::Value>{
    let source=Workspace::new(source_root)?.resolve(&p.source_path)?;
    let root=apply_plan::output_directory(source_root,output_root)?;
    let target=apply_plan::output_path(&root,name)?;
    validate_plan(&source,&p.source_path,p)?;
    apply_plan::require_mac(&source)?;
    let mut stage=tempfile::Builder::new().prefix(".vpx-mcp-stage-").suffix(".vpx").tempfile_in(&root)?;
    {let mut input=File::open(&source)?;io::copy(&mut input,stage.as_file_mut())?;stage.as_file_mut().flush()?;}
    if change_plan::fingerprint(stage.path())?!=p.source{bail!("Staging source mismatch");}
    let (data,mut streams)=apply_plan::snapshot(stage.path())?;
    let slot=item_create::item_path(p.index);
    let raw=apply_property::read_item_at(stage.path(),p.index)?;
    if streams.remove(&slot)!=Some((raw.len() as u64,p.original_stream_sha256.clone()))
        ||change_plan::sha(&raw)!=p.original_stream_sha256{bail!("Original stream hash mismatch");}
    let expected=patch(&raw,p)?;
    if expected.len()!=p.proposed_stream_bytes||change_plan::sha(&expected)!=p.proposed_stream_sha256{
        bail!("Patched stream differs from reviewed manifest");
    }
    {let mut c=cfb::open_rw(stage.path())?;c.create_stream(&slot)?.write_all(&expected)?;c.flush()?;}
    let mac=vpx::open(stage.path())?.compute_mac()?;
    {let mut c=cfb::open_rw(stage.path())?;c.create_stream("/GameStg/MAC")?.write_all(&mac)?;c.flush()?;}
    apply_plan::require_mac(stage.path())?;
    let (after,mut after_streams)=apply_plan::snapshot(stage.path())?;
    if after_streams.remove(&slot)!=Some((expected.len() as u64,p.proposed_stream_sha256.clone()))
        ||after!=data||after_streams!=streams||!matches_plan(stage.path(),p)?{bail!("Unexpected control-point edit side effects");}
    let audit=structured_audit::audit(stage.path(),&AuditQuery{limit:Some(1),..Default::default()})?;
    if audit.script_parse_status==ScriptParseStatus::ParserErrorReported{bail!("Staged script parser error");}
    stage.as_file().sync_all()?;
    let output=change_plan::fingerprint(stage.path())?;
    if change_plan::fingerprint(&source)?!=p.source{bail!("Source changed before publication");}
    before_publish(&output)?;
    stage.persist_noclobber(&target).map_err(|e|e.error).context("Cannot publish without overwrite")?;
    Ok(serde_json::json!({"schema_version":1,"operation":"control_point_edit","plan_id":p.plan_id,
        "output_name":name,"source":p.source,"output":output,"index":p.index,"item_name":p.item_name,
        "changes":p.changes,
        "unchanged_other_streams":streams.len(),"gamedata_unchanged":true,"source_unchanged":true,
        "mac_verified":true,"runtime_tested":false}))
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn trigger_edit_and_translation_keep_center_coupled()->Result<()>{
        let src=tempfile::tempdir()?;let out=tempfile::tempdir()?;
        let path=src.path().join("source.vpx");vpx::new_minimal_vpx(&path)?;
        let mut t=vpx::read(&path)?;
        let shape=geometry::Shape::Trigger{points:vec![Point{x:100.0,y:100.0},Point{x:200.0,y:100.0},
            Point{x:200.0,y:200.0},Point{x:100.0,y:200.0}],hit_height:50.0,enabled:true};
        t.add_game_item(shape.item("TriggerOne"));vpx::write(&path,&t)?;
        let before=change_plan::fingerprint(&path)?;
        let e=Edit{expected_source_sha256:before.sha256.clone(),index:0,expected_name:"TriggerOne".into(),
            changes:vec![Change{point_index:0,expected:Value{x:100.0,y:100.0,z:0.0,smooth:false},
                proposed:Value{x:120.0,y:100.0,z:0.0,smooth:false}}]};
        let raw=apply_property::read_item_at(&path,0)?;let p=plan(&path,"source.vpx",&e)?;
        let changed=patch(&raw,&p)?;
        let GameItemEnum::Trigger(v)=vpx::gameitem::read(&changed)? else {bail!("Unexpected type")};
        assert_eq!((v.center.x,v.center.y),(155.0,150.0));
        let mut reverse=p.clone();let c=&mut reverse.changes[0];std::mem::swap(&mut c.expected,&mut c.proposed);
        assert_eq!(patch(&changed,&reverse)?,raw);
        apply(src.path(),out.path(),"edited.vpx",&p,|_|Ok(()))?;
        assert!(matches_plan(&out.path().join("edited.vpx"),&p)?);
        let dup=item_create::plan_duplicate(&path,"source.vpx",&item_create::DuplicateEdit{
            expected_source_sha256:before.sha256.clone(),index:0,expected_name:"TriggerOne".into(),
            name:"TriggerClone".into(),x:350.0,y:450.0})?;
        let (_,_,cloned)=item_create::generate_for_plan(&path,&dup)?;
        let GameItemEnum::Trigger(v)=vpx::gameitem::read(&cloned)? else {bail!("Unexpected clone type")};
        assert_eq!((v.center.x,v.center.y),(350.0,450.0));assert_eq!((v.drag_points[0].x,v.drag_points[0].y),(300.0,400.0));
        let restored=item_patch::wide_string(&cloned,b"NAME","TriggerClone","TriggerOne")?;
        assert_eq!(translate(&restored,150.0,150.0,(0.0,1000.0,0.0,2000.0))?,raw);
        assert_eq!(change_plan::fingerprint(&path)?,before);Ok(())
    }
    #[test]
    fn point_edit_preserves_other_bytes_and_refuses_invalid_polygon()->Result<()>{
        let src=tempfile::tempdir()?;let out=tempfile::tempdir()?;
        let path=src.path().join("source.vpx");vpx::new_minimal_vpx(&path)?;
        let mut t=vpx::read(&path)?;
        let shape=geometry::Shape::Wall{points:vec![Point{x:100.0,y:100.0},Point{x:200.0,y:100.0},
            Point{x:200.0,y:200.0},Point{x:100.0,y:200.0}],height_bottom:0.0,height_top:50.0,collidable:true};
        t.add_game_item(shape.item("WallOne"));vpx::write(&path,&t)?;
        let before=change_plan::fingerprint(&path)?;
        let mut e=Edit{expected_source_sha256:before.sha256.clone(),index:0,expected_name:"WallOne".into(),
            changes:vec![Change{point_index:0,expected:Value{x:100.0,y:100.0,z:0.0,smooth:false},
                proposed:Value{x:110.0,y:100.0,z:0.0,smooth:true}}]};
        let raw=apply_property::read_item_at(&path,0)?;
        let p=plan(&path,"source.vpx",&e)?;
        let changed=patch(&raw,&p)?;
        let mut reverse=p.clone();let c=&mut reverse.changes[0];std::mem::swap(&mut c.expected,&mut c.proposed);
        assert_eq!(patch(&changed,&reverse)?,raw);
        apply(src.path(),out.path(),"edited.vpx",&p,|_|Ok(()))?;
        assert!(matches_plan(&out.path().join("edited.vpx"),&p)?);
        e.changes[0].proposed.x=200.0;assert!(plan(&path,"source.vpx",&e).is_err());
        assert_eq!(change_plan::fingerprint(&path)?,before);Ok(())
    }
}
