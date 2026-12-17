//! Bounded, self-contained triangle OBJ ingestion. No material libraries,
//! external paths, executable directives, or implicit triangulation.
use anyhow::{Context,Result,bail};
use schemars::JsonSchema;
use serde::{Deserialize,Serialize};
use std::{collections::{BTreeMap,BTreeSet},fs::File,io::Read,path::Path};
use crate::{asset_plan,change_plan::{self,Fingerprint}};

const MAX_BYTES:u64=8*1024*1024;
const MAX_VERTICES:usize=65535;
const MAX_FACES:usize=100000;
const MAX_COORD:f32=10000.0;
#[derive(Debug,Clone,PartialEq,Serialize,Deserialize,JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Summary{
    pub path:String,pub fingerprint:Fingerprint,
    pub positions:usize,pub texture_coordinates:usize,pub normals:usize,
    pub vertices:usize,pub triangles:usize,
    pub vpx_min:[f32;3],pub vpx_max:[f32;3],
    pub vertex_bytes_sha256:String,pub index_bytes_sha256:String,
    pub coordinate_policy:String,
}
pub(crate) struct Mesh{
    pub summary:Summary,
    pub vertex_bytes:Vec<u8>,
    pub index_bytes:Vec<u8>,
}
fn extension(p:&Path)->bool{p.extension().and_then(|s|s.to_str()).is_some_and(|s|s.eq_ignore_ascii_case("obj"))}
pub(crate) fn resolve(root:&Path,relative:&str)->Result<std::path::PathBuf>{
    let path=asset_plan::resolve_file(root,relative)?;
    if !extension(Path::new(relative))||!extension(&path){bail!("Only rooted OBJ files supported");}
    Ok(path)
}
fn values<const N:usize>(fields:&[&str])->Result<[f32;N]>{
    if fields.len()!=N{bail!("Unexpected OBJ component count");}
    let mut result=[0.0;N];
    for (i,s) in fields.iter().enumerate(){
        let v=s.parse::<f32>().context("Invalid OBJ number")?;
        if !v.is_finite()||v.abs()>MAX_COORD{bail!("OBJ component outside finite bounds");}
        result[i]=v;
    }
    Ok(result)
}
fn index(s:&str,len:usize)->Result<usize>{
    // Require positive absolute references to already-declared data.
    let i=s.parse::<usize>().context("Expected positive absolute OBJ index")?;
    if i==0||i>len{bail!("OBJ index out of range");}
    Ok(i-1)
}
fn corner(s:&str,p:usize,t:usize,n:usize)->Result<(usize,usize,usize)>{
    let fields:Vec<_>=s.split('/').collect();
    if fields.len()!=3{bail!("Each OBJ corner must use v/vt/vn");}
    Ok((index(fields[0],p)?,index(fields[1],t)?,index(fields[2],n)?))
}
fn validate_triangle(a:[f32;3],b:[f32;3],c:[f32;3])->Result<()>{
    let u=std::array::from_fn::<_,3,_>(|i|b[i] as f64-a[i] as f64);
    let v=std::array::from_fn::<_,3,_>(|i|c[i] as f64-a[i] as f64);
    let cross=[u[1]*v[2]-u[2]*v[1],u[2]*v[0]-u[0]*v[2],u[0]*v[1]-u[1]*v[0]];
    if cross.iter().map(|v|v*v).sum::<f64>()<=1e-16{bail!("Degenerate OBJ triangle");}
    Ok(())
}
fn parse(relative:&str,fp:Fingerprint,bytes:&[u8])->Result<Mesh>{
    let text=std::str::from_utf8(bytes).context("OBJ must be UTF-8")?;
    let mut positions=Vec::<[f32;3]>::new();let mut uv=Vec::<[f32;2]>::new();let mut normals=Vec::<[f32;3]>::new();
    let mut unique=BTreeMap::<(usize,usize,usize),u16>::new();
    let mut faces=BTreeSet::new();
    let mut vertex_bytes=Vec::new();let mut index_bytes=Vec::new();
    let mut min=[f32::INFINITY;3];let mut max=[f32::NEG_INFINITY;3];
    for (line_no,line) in text.lines().enumerate(){
        if line.len()>4096{bail!("OBJ line {} exceeds policy",line_no+1);}
        let code=line.split('#').next().unwrap_or("");
        let mut fields=code.split_ascii_whitespace();
        let Some(kind)=fields.next()else{continue;};
        let args:Vec<_>=fields.collect();
        match kind{
            "v"=>{if positions.len()>=MAX_VERTICES{bail!("Too many positions");}positions.push(values(&args)?);}
            "vt"=>{if uv.len()>=MAX_VERTICES{bail!("Too many UV coordinates");}uv.push(values(&args)?);}
            "vn"=>{
                if normals.len()>=MAX_VERTICES{bail!("Too many normals");}
                let n:[f32;3]=values(&args)?;
                let norm=n.iter().map(|v|(*v as f64).powi(2)).sum::<f64>().sqrt();
                if !(0.999..=1.001).contains(&norm){bail!("OBJ normals must already be unit length");}
                normals.push(n);
            }
            "o"|"g"|"s"=>{if args.is_empty(){bail!("Empty OBJ metadata directive");}}
            "f"=>{
                if args.len()!=3||faces.len()>=MAX_FACES{bail!("Only bounded pre-triangulated OBJ faces supported");}
                let corners=[corner(args[0],positions.len(),uv.len(),normals.len())?,
                    corner(args[1],positions.len(),uv.len(),normals.len())?,
                    corner(args[2],positions.len(),uv.len(),normals.len())?];
                validate_triangle(positions[corners[0].0],positions[corners[1].0],positions[corners[2].0])?;
                let mut key=[corners[0].0,corners[1].0,corners[2].0];key.sort_unstable();
                if !faces.insert(key){bail!("Duplicate geometric face");}
                // Match VPin OBJ convention: reflect Z, flip V and reverse
                // triangle winding. Deduplicate complete position/UV/normal tuples.
                for c in corners.into_iter().rev(){
                    let id=if let Some(id)=unique.get(&c){*id}else{
                        if unique.len()>=MAX_VERTICES{bail!("Too many expanded mesh vertices");}
                        let id=u16::try_from(unique.len())?;
                        unique.insert(c,id);
                        let [x,y,z]=positions[c.0];let [nx,ny,nz]=normals[c.2];let [u,v]=uv[c.1];
                        let p=[x,y,-z];
                        for i in 0..3{min[i]=min[i].min(p[i]);max[i]=max[i].max(p[i]);}
                        for f in [x,y,-z,nx,ny,-nz,u,1.0-v]{vertex_bytes.extend(f.to_le_bytes());}
                        id
                    };
                    index_bytes.extend(id.to_le_bytes());
                }
            }
            _=>bail!("Unsupported OBJ directive at line {}: {}",line_no+1,kind),
        }
    }
    if faces.is_empty()||unique.len()<3{bail!("OBJ has no supported triangles");}
    let summary=Summary{path:relative.into(),fingerprint:fp,positions:positions.len(),texture_coordinates:uv.len(),
        normals:normals.len(),vertices:unique.len(),triangles:faces.len(),vpx_min:min,vpx_max:max,
        vertex_bytes_sha256:change_plan::sha(&vertex_bytes),index_bytes_sha256:change_plan::sha(&index_bytes),
        coordinate_policy:"obj_to_vpx_reflect_z_flip_v_reverse_winding".into()};
    Ok(Mesh{summary,vertex_bytes,index_bytes})
}
pub(crate) fn load(root:&Path,relative:&str)->Result<Mesh>{
    let path=resolve(root,relative)?;
    let len=std::fs::metadata(&path)?.len();
    if len==0||len>MAX_BYTES{bail!("OBJ size outside 8 MiB policy");}
    let mut bytes=Vec::new();File::open(&path)?.take(MAX_BYTES+1).read_to_end(&mut bytes)?;
    if bytes.len() as u64!=len{bail!("OBJ changed or exceeds size policy");}
    let fp=change_plan::fingerprint(&path)?;
    if fp.bytes!=len||fp.sha256!=change_plan::sha(&bytes){bail!("OBJ changed during read");}
    parse(relative,fp,&bytes)
}
pub fn inspect(relative:&str)->Result<Summary>{
    Ok(load(&asset_plan::configured_root()?,relative)?.summary)
}
#[cfg(test)]
pub(crate) mod tests{
    use super::*;
    pub(crate) const TRIANGLE:&str="v 0 0 1\nv 1 0 1\nv 0 1 1\nvt 0 0\nvt 1 0\nvt 0 1\nvn 0 0 1\nf 1/1/1 2/2/1 3/3/1\n";
    #[test]
    fn strict_obj_ingestion_and_native_encoding()->Result<()>{
        let d=tempfile::tempdir()?;let p=d.path().join("triangle.obj");
        std::fs::write(&p,TRIANGLE)?;
        let m=load(d.path(),"triangle.obj")?;
        assert_eq!(m.summary.vertices,3);assert_eq!(m.summary.triangles,1);
        assert_eq!(m.summary.vpx_min,[0.0,0.0,-1.0]);assert_eq!(m.summary.vpx_max,[1.0,1.0,-1.0]);
        assert_eq!(m.vertex_bytes.len(),96);assert_eq!(m.index_bytes,[0,0,1,0,2,0]);
        // First native vertex corresponds to the last OBJ corner.
        let floats:Vec<_>=m.vertex_bytes[..32].chunks_exact(4).map(|b|f32::from_le_bytes(b.try_into().unwrap())).collect();
        assert_eq!(floats,vec![0.0,1.0,-1.0,0.0,0.0,-1.0,0.0,0.0]);
        for bad in [format!("mtllib other.mtl\n{TRIANGLE}"),TRIANGLE.replace("3/3/1","4/3/1"),
            TRIANGLE.replace("v 0 1 1","v 2 0 1"),TRIANGLE.replace("vn 0 0 1","vn 0 0 NaN"),
            format!("{TRIANGLE}f 3/3/1 2/2/1 1/1/1\n")]{
            std::fs::write(&p,bad)?;assert!(load(d.path(),"triangle.obj").is_err());
        }
        assert!(load(d.path(),"../triangle.obj").is_err());Ok(())
    }
}
