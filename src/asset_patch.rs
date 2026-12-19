//! Exact replacement of a single embedded image or PCM payload. The caller
//! supplies independently parsed/hashed old bytes. All other bytes are retained.
use anyhow::{Context, Result, bail};
use std::ops::Range;

fn u32_at(data: &[u8], at: usize) -> Result<usize> {
    let end = at.checked_add(4).context("Offset overflow")?;
    Ok(u32::from_le_bytes(data.get(at..end).context("Truncated record")?.try_into()?) as usize)
}
fn le_len(n: usize) -> Result<[u8; 4]> {
    Ok(u32::try_from(n)?.to_le_bytes())
}

struct Record<'a> {
    tag: &'a [u8],
    payload: Range<usize>,
    end: usize,
}
fn record(data: &[u8], at: usize) -> Result<Record<'_>> {
    let size = u32_at(data, at)?;
    if size < 4 {
        bail!("Invalid BIFF record size");
    }
    let tag = at.checked_add(4).context("Offset overflow")?;
    let start = tag.checked_add(4).context("Offset overflow")?;
    let end = tag.checked_add(size).context("Record overflow")?;
    if end > data.len() {
        bail!("Truncated BIFF record");
    }
    Ok(Record {
        tag: data.get(tag..start).context("Truncated tag")?,
        payload: start..end,
        end,
    })
}

/// JPEG is an unsized outer marker followed by a nested PinBinary record
/// sequence. Do not search for tag strings inside payloads. Refuse hashed,
/// linked, bitmap, duplicate or noncanonical layouts.
pub(crate) fn image(raw: &[u8], old: &[u8], new: &[u8]) -> Result<Vec<u8>> {
    let mut at = 0;
    let mut size_field = None;
    let mut data_field: Option<(usize, Range<usize>)> = None;
    let mut nested_seen = false;
    let mut ended = false;
    while at < raw.len() {
        let r = record(raw, at)?;
        match r.tag {
            b"MD5H" | b"LINK" | b"BITS" => {
                bail!("Hashed, linked or bitmap images are not supported for selective replacement")
            }
            b"JPEG" => {
                if nested_seen || !r.payload.is_empty() {
                    bail!("Ambiguous or sized JPEG marker");
                }
                nested_seen = true;
                at = r.end;
                loop {
                    let child_at = at;
                    let child = record(raw, at)?;
                    at = child.end;
                    match child.tag {
                        b"SIZE" => {
                            if size_field.is_some()
                                || child.payload.len() != 4
                                || u32_at(raw, child.payload.start)? != old.len()
                            {
                                bail!("Invalid or repeated nested SIZE");
                            }
                            size_field = Some(child.payload.start);
                        }
                        b"DATA" => {
                            if size_field.is_none()
                                || data_field.is_some()
                                || &raw[child.payload.clone()] != old
                            {
                                bail!("Ambiguous or unexpected nested image data");
                            }
                            data_field = Some((child_at, child.payload));
                        }
                        b"ENDB" => {
                            if !child.payload.is_empty() {
                                bail!("Invalid nested ENDB");
                            }
                            break;
                        }
                        _ => {} // Sized unknown records are retained.
                    }
                }
                continue;
            }
            b"ENDB" => {
                if !r.payload.is_empty() || r.end != raw.len() {
                    bail!("Invalid outer ENDB");
                }
                ended = true;
                break;
            }
            _ => {}
        }
        at = r.end;
    }
    if !ended {
        bail!("Missing image ENDB");
    }
    let size = size_field.context("Missing nested SIZE")?;
    let (field, payload) = data_field.context("Missing nested DATA")?;
    let mut out = raw.to_vec();
    out[size..size + 4].copy_from_slice(&le_len(new.len())?);
    out[field..field + 4].copy_from_slice(&le_len(
        new.len().checked_add(4).context("Record overflow")?,
    )?);
    out.splice(payload, new.iter().copied());
    Ok(out)
}

/// Pinned VPin sound layout: three length-prefixed strings, 18-byte PCM
/// waveform, length-prefixed samples, one routing byte and (>=1031) four
/// 32-bit offsets. The duplicate volume field is preserved verbatim.
pub(crate) fn sound(raw: &[u8], old: &[u8], new: &[u8], modern: bool) -> Result<Vec<u8>> {
    let mut at = 0usize;
    for _ in 0..3 {
        let n = u32_at(raw, at)?;
        at = at
            .checked_add(4)
            .and_then(|v| v.checked_add(n))
            .context("String length overflow")?;
        if at > raw.len() {
            bail!("Truncated sound string");
        }
    }
    at = at.checked_add(18).context("Waveform offset overflow")?;
    let len = u32_at(raw, at)?;
    let start = at.checked_add(4).context("Sample offset overflow")?;
    let end = start.checked_add(len).context("Sample size overflow")?;
    if raw.get(start..end) != Some(old)
        || len != old.len()
        || raw.len().checked_sub(end) != Some(if modern { 17 } else { 1 })
    {
        bail!("Unexpected sound payload or routing layout");
    }
    let mut out = raw.to_vec();
    out[at..start].copy_from_slice(&le_len(new.len())?);
    out.splice(start..end, new.iter().copied());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rec(tag: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut b = ((data.len() + 4) as u32).to_le_bytes().to_vec();
        b.extend(tag);
        b.extend(data);
        b
    }
    fn image_stream(payload: &[u8]) -> Vec<u8> {
        let mut b = rec(b"NAME", b"outer");
        b.extend(rec(b"JPEG", b""));
        b.extend(rec(b"NAME", b"inner"));
        b.extend(rec(b"SIZE", &(payload.len() as u32).to_le_bytes()));
        b.extend(rec(b"DATA", payload));
        b.extend(rec(b"ENDB", b""));
        b.extend(rec(b"ALTV", &[0, 0, 0, 0]));
        b.extend(rec(b"ENDB", b""));
        b
    }
    #[test]
    fn image_preserves_nested_metadata_and_ignores_tags_in_payload() -> Result<()> {
        let old = b"SIZE DATA ENDB JPEG";
        let new = b"replacement";
        let raw = image_stream(old);
        assert_eq!(image(&raw, old, new)?, image_stream(new));
        assert!(image(&raw, b"wrong", new).is_err());
        assert!(image(&raw[..raw.len() - 1], old, new).is_err());
        let mut hashed = raw[..raw.len() - 8].to_vec();
        hashed.extend(rec(b"MD5H", &[0; 16]));
        hashed.extend(rec(b"ENDB", b""));
        assert!(image(&hashed, old, new).is_err());
        Ok(())
    }
    #[test]
    fn sound_preserves_header_and_all_routing_bytes() -> Result<()> {
        let mut raw = vec![];
        for s in [b"name".as_slice(), b"path.wav", b""] {
            raw.extend((s.len() as u32).to_le_bytes());
            raw.extend(s);
        }
        raw.extend([0; 18]);
        let at = raw.len();
        raw.extend(4u32.to_le_bytes());
        raw.extend([1, 2, 3, 4]);
        raw.extend(0u8..17);
        let out = sound(&raw, &[1, 2, 3, 4], &[5, 6], true)?;
        assert_eq!(&raw[..at], &out[..at]);
        assert_eq!(&out[at..at + 6], &[2, 0, 0, 0, 5, 6]);
        assert_eq!(&raw[at + 8..], &out[at + 6..]);
        assert!(sound(&raw, &[1, 2, 3, 4], &[5, 6], false).is_err());
        assert!(sound(&raw, &[0; 4], &[5, 6], true).is_err());
        Ok(())
    }
}
