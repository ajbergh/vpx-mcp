//! Canonical top-level BIFF record replacement for simple item streams.
use anyhow::{Context,Result,bail};
use std::ops::Range;
fn u32_at(raw:&[u8],at:usize)->Result<u32>{
    Ok(u32::from_le_bytes(raw.get(at..at+4).context("Truncated BIFF field")?.try_into()?))
}
pub(crate) fn record(raw:&[u8],wanted:&[u8;4])->Result<Range<usize>>{
    u32_at(raw,0)?;
    let mut at=4;let mut found=None;
    while at<raw.len(){
        let size=u32_at(raw,at)? as usize;
        if size<4{bail!("Invalid BIFF size");}
        let end=at.checked_add(4).and_then(|v|v.checked_add(size)).context("BIFF overflow")?;
        let tag=raw.get(at+4..at+8).context("Truncated BIFF tag")?;
        if end>raw.len(){bail!("Truncated record");}
        if tag==b"ENDB"{
            if size!=4||end!=raw.len(){bail!("Noncanonical ENDB");}
            return found.context("Required record absent");
        }
        if tag==wanted{
            if found.is_some(){bail!("Duplicate record");}
            found=Some(at..end);
        }
        at=end;
    }
    bail!("Missing ENDB")
}
fn replace(raw:&[u8],tag:&[u8;4],old:&[u8],new:&[u8])->Result<Vec<u8>>{
    let r=record(raw,tag)?;
    if &raw[r.start+8..r.end]!=old{bail!("Stored record differs from reviewed value");}
    let size=u32::try_from(4+new.len())?;
    let mut out=raw[..r.start].to_vec();out.extend(size.to_le_bytes());out.extend(tag);
    out.extend(new);out.extend(&raw[r.end..]);Ok(out)
}
pub(crate) fn wide_string(raw:&[u8],tag:&[u8;4],old:&str,new:&str)->Result<Vec<u8>>{
    fn encode(s:&str)->Vec<u8>{
        let bytes:Vec<u8>=s.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let mut out=(bytes.len() as u32).to_le_bytes().to_vec();out.extend(bytes);out
    }
    replace(raw,tag,&encode(old),&encode(new))
}
pub(crate) fn narrow_string(raw:&[u8],tag:&[u8;4],old:&str,new:&str)->Result<Vec<u8>>{
    fn encode(s:&str)->Result<Vec<u8>>{
        if s.len()>256||!s.is_ascii()||s.contains('\0'){bail!("Only bounded ASCII references supported");}
        let mut out=(s.len() as u32).to_le_bytes().to_vec();out.extend(s.as_bytes());Ok(out)
    }
    replace(raw,tag,&encode(old)?,&encode(new)?)
}
pub(crate) fn center(raw:&[u8],old:(f32,f32),new:(f32,f32))->Result<Vec<u8>>{
    let bytes=|v:(f32,f32)|[v.0.to_le_bytes(),v.1.to_le_bytes()].concat();
    replace(raw,b"VCEN",&bytes(old),&bytes(new))
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn record_patch_roundtrip_and_rejection()->Result<()>{
        let mut raw=0u32.to_le_bytes().to_vec();
        raw.extend(9u32.to_le_bytes());raw.extend(b"IMAG");raw.extend(1u32.to_le_bytes());raw.push(b'A');
        raw.extend(4u32.to_le_bytes());raw.extend(b"ENDB");
        let changed=narrow_string(&raw,b"IMAG","A","NewTexture")?;
        assert_eq!(narrow_string(&changed,b"IMAG","NewTexture","A")?,raw);
        assert!(narrow_string(&raw,b"IMAG","B","New").is_err());
        let mut duplicate=raw[..17].to_vec();duplicate.extend(&raw[4..]);
        assert!(record(&duplicate,b"IMAG").is_err());
        raw.push(0);assert!(record(&raw,b"IMAG").is_err());Ok(())
    }
}
