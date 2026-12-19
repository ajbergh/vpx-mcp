//! Canonical top-level BIFF record replacement for simple item streams.
use anyhow::{Context, Result, bail};
use std::ops::Range;
fn u32_at(raw: &[u8], at: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        raw.get(at..at + 4)
            .context("Truncated BIFF field")?
            .try_into()?,
    ))
}
/// Read a single explicitly sized record, including its header.
fn sized(raw: &[u8], at: usize) -> Result<([u8; 4], Range<usize>)> {
    let size = u32_at(raw, at)? as usize;
    if size < 4 {
        bail!("Invalid BIFF size");
    }
    let end = at
        .checked_add(4)
        .and_then(|v| v.checked_add(size))
        .context("BIFF overflow")?;
    let tag = raw
        .get(at + 4..at + 8)
        .context("Truncated BIFF tag")?
        .try_into()?;
    if end > raw.len() {
        bail!("Truncated record");
    }
    Ok((tag, at..end))
}
/// VPin 0.42 emits DPNT with a tag-only size followed by a separately
/// terminated child stream. Accept explicit payload lengths too, only if the
/// nested ENDB exactly matches that boundary. Never scan for magic bytes.
fn point_end(raw: &[u8], start: usize, declared_end: usize) -> Result<usize> {
    let mut at = start;
    let limit = if start == declared_end {
        raw.len()
    } else {
        declared_end
    };
    while at < limit {
        let (tag, r) = sized(raw, at)?;
        if r.end > limit {
            bail!("Point record crosses declared boundary");
        }
        if &tag == b"ENDB" {
            if r.len() != 8 || (start != declared_end && r.end != declared_end) {
                bail!("Noncanonical nested ENDB");
            }
            return Ok(r.end);
        }
        if &tag == b"DPNT" || &tag == b"PNTS" {
            bail!("Unexpected nested point framing");
        }
        at = r.end;
    }
    bail!("Missing nested ENDB")
}
/// Walk an item stream with bounded nested DPNT handling. Other records
/// remain opaque, and malformed/unsupported framing fails closed.
pub(crate) fn walk(
    raw: &[u8],
    mut visit: impl FnMut([u8; 4], Range<usize>) -> Result<()>,
) -> Result<()> {
    let item_type = u32_at(raw, 0)?;
    let mut at = 4;
    while at < raw.len() {
        let (tag, mut r) = sized(raw, at)?;
        if &tag == b"DPNT" {
            r.end = point_end(raw, r.start + 8, r.end)?;
        }
        // Decal and TextBox FONT are tag-only OLE font descriptors:
        // version, charset, attributes, weight, size, one-byte name length.
        // Preserve all bytes and reject unknown versions or framing.
        if &tag == b"FONT" {
            if !matches!(item_type, 4 | 9) || r.len() != 8 {
                bail!("Unsupported FONT framing");
            }
            let at = r.end;
            let header = raw.get(at..at + 11).context("Truncated font descriptor")?;
            if header[0] != 1 {
                bail!("Unsupported font descriptor version");
            }
            r.end = at
                .checked_add(11 + header[10] as usize)
                .context("Font descriptor overflow")?;
            if r.end > raw.len() {
                bail!("Truncated font name");
            }
        }
        if &tag == b"ENDB" {
            if r.len() != 8 || r.end != raw.len() {
                bail!("Noncanonical ENDB");
            }
            return Ok(());
        }
        at = r.end;
        visit(tag, r)?;
    }
    bail!("Missing ENDB")
}
pub(crate) fn record(raw: &[u8], wanted: &[u8; 4]) -> Result<Range<usize>> {
    let mut found = None;
    walk(raw, |tag, r| {
        if &tag == wanted {
            if found.is_some() {
                bail!("Duplicate record");
            }
            found = Some(r);
        }
        Ok(())
    })?;
    found.context("Required record absent")
}
fn replace(raw: &[u8], tag: &[u8; 4], old: &[u8], new: &[u8]) -> Result<Vec<u8>> {
    let r = record(raw, tag)?;
    if &raw[r.start + 8..r.end] != old {
        bail!("Stored record differs from reviewed value");
    }
    let size = u32::try_from(4 + new.len())?;
    let mut out = raw[..r.start].to_vec();
    out.extend(size.to_le_bytes());
    out.extend(tag);
    out.extend(new);
    out.extend(&raw[r.end..]);
    Ok(out)
}
pub(crate) fn wide_string(raw: &[u8], tag: &[u8; 4], old: &str, new: &str) -> Result<Vec<u8>> {
    fn encode(s: &str) -> Vec<u8> {
        let bytes: Vec<u8> = s.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let mut out = (bytes.len() as u32).to_le_bytes().to_vec();
        out.extend(bytes);
        out
    }
    replace(raw, tag, &encode(old), &encode(new))
}
pub(crate) fn narrow_string(raw: &[u8], tag: &[u8; 4], old: &str, new: &str) -> Result<Vec<u8>> {
    fn encode(s: &str) -> Result<Vec<u8>> {
        if s.len() > 256 || !s.is_ascii() || s.contains('\0') {
            bail!("Only bounded ASCII references supported");
        }
        let mut out = (s.len() as u32).to_le_bytes().to_vec();
        out.extend(s.as_bytes());
        Ok(out)
    }
    replace(raw, tag, &encode(old)?, &encode(new)?)
}
pub(crate) fn center(raw: &[u8], old: (f32, f32), new: (f32, f32)) -> Result<Vec<u8>> {
    let bytes = |v: (f32, f32)| [v.0.to_le_bytes(), v.1.to_le_bytes()].concat();
    replace(raw, b"VCEN", &bytes(old), &bytes(new))
}
/// Primitive VPOS has three f32 coordinates plus four reserved bytes.
pub(crate) fn position_xy(raw: &[u8], old: (f32, f32, f32), new: (f32, f32)) -> Result<Vec<u8>> {
    let r = record(raw, b"VPOS")?;
    if r.len() != 24 {
        bail!("Unsupported primitive VPOS layout");
    }
    let at = r.start + 8;
    let expected = [
        old.0.to_le_bytes(),
        old.1.to_le_bytes(),
        old.2.to_le_bytes(),
    ]
    .concat();
    if raw[at..at + 12] != expected {
        bail!("Stored primitive position differs from decoded value");
    }
    let mut out = raw.to_vec();
    out[at..at + 4].copy_from_slice(&new.0.to_le_bytes());
    out[at + 4..at + 8].copy_from_slice(&new.1.to_le_bytes());
    Ok(out)
}
pub(crate) fn textbox_origin(raw: &[u8], old: (f32, f32), new: (f32, f32)) -> Result<Vec<u8>> {
    let first = record(raw, b"VER1")?;
    let second = record(raw, b"VER2")?;
    if first.len() != 16 || second.len() != 16 {
        bail!("Unsupported text-box vertex layout");
    }
    let read_xy = |range: &Range<usize>| -> Result<(f32, f32)> {
        let at = range.start + 8;
        Ok((
            f32::from_le_bytes(raw[at..at + 4].try_into()?),
            f32::from_le_bytes(raw[at + 4..at + 8].try_into()?),
        ))
    };
    let first_xy = read_xy(&first)?;
    let second_xy = read_xy(&second)?;
    if first_xy.0.to_bits() != old.0.to_bits()
        || first_xy.1.to_bits() != old.1.to_bits()
        || [
            first_xy.0,
            first_xy.1,
            second_xy.0,
            second_xy.1,
            new.0,
            new.1,
        ]
        .iter()
        .any(|v| !v.is_finite())
    {
        bail!("Stored text-box origin differs from the reviewed position");
    }
    let delta = (new.0 - first_xy.0, new.1 - first_xy.1);
    let translated_second = (second_xy.0 + delta.0, second_xy.1 + delta.1);
    if [delta.0, delta.1, translated_second.0, translated_second.1]
        .iter()
        .any(|v| !v.is_finite())
    {
        bail!("Translated text-box coordinates are not finite");
    }
    let mut out = raw.to_vec();
    for (range, xy) in [(first, new), (second, translated_second)] {
        let at = range.start + 8;
        out[at..at + 4].copy_from_slice(&xy.0.to_le_bytes());
        out[at + 4..at + 8].copy_from_slice(&xy.1.to_le_bytes());
    }
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_marker_and_sized_point_framing_are_bounded() -> Result<()> {
        let mut raw = 0u32.to_le_bytes().to_vec();
        raw.extend(4u32.to_le_bytes());
        raw.extend(b"PNTS");
        let start = raw.len();
        raw.extend(4u32.to_le_bytes());
        raw.extend(b"DPNT");
        raw.extend(12u32.to_le_bytes());
        raw.extend(b"VCEN");
        raw.extend([0u8; 8]);
        raw.extend(4u32.to_le_bytes());
        raw.extend(b"ENDB");
        let end = raw.len();
        raw.extend(4u32.to_le_bytes());
        raw.extend(b"ENDB");
        assert_eq!(record(&raw, b"DPNT")?, start..end);
        assert!(record(&raw, b"VCEN").is_err());
        let mut sized = raw.clone();
        sized[start..start + 4].copy_from_slice(&((end - start - 4) as u32).to_le_bytes());
        assert_eq!(record(&sized, b"DPNT")?, start..end);
        sized[start..start + 4].copy_from_slice(&((end - start - 5) as u32).to_le_bytes());
        assert!(record(&sized, b"DPNT").is_err());
        raw.truncate(end);
        assert!(record(&raw, b"DPNT").is_err());
        Ok(())
    }
    #[test]
    fn record_patch_roundtrip_and_rejection() -> Result<()> {
        let mut raw = 0u32.to_le_bytes().to_vec();
        raw.extend(9u32.to_le_bytes());
        raw.extend(b"IMAG");
        raw.extend(1u32.to_le_bytes());
        raw.push(b'A');
        raw.extend(4u32.to_le_bytes());
        raw.extend(b"ENDB");
        let changed = narrow_string(&raw, b"IMAG", "A", "NewTexture")?;
        assert_eq!(narrow_string(&changed, b"IMAG", "NewTexture", "A")?, raw);
        assert!(narrow_string(&raw, b"IMAG", "B", "New").is_err());
        let mut duplicate = raw[..17].to_vec();
        duplicate.extend(&raw[4..]);
        assert!(record(&duplicate, b"IMAG").is_err());
        raw.push(0);
        assert!(record(&raw, b"IMAG").is_err());
        Ok(())
    }
}
