//! Exact, bounded GameData record traversal including unsized CODE.
use anyhow::{Context, Result, bail};
use std::ops::Range;
pub(crate) struct Record {
    pub tag: [u8; 4],
    pub full: Range<usize>,
    pub payload: Range<usize>,
}
fn u32_at(raw: &[u8], at: usize) -> Result<u32> {
    let end = at.checked_add(4).context("Record offset overflow")?;
    Ok(u32::from_le_bytes(
        raw.get(at..end).context("Truncated GameData")?.try_into()?,
    ))
}
pub(crate) fn records(raw: &[u8]) -> Result<Vec<Record>> {
    let mut result = Vec::new();
    let mut at = 0usize;
    let mut code = false;
    while at < raw.len() {
        if result.len() >= 100000 {
            bail!("Too many GameData records");
        }
        let size = u32_at(raw, at)? as usize;
        if size < 4 {
            bail!("Invalid GameData record size");
        }
        let start = at.checked_add(4).context("Record overflow")?;
        let payload = start.checked_add(4).context("Record overflow")?;
        let tag: [u8; 4] = raw
            .get(start..payload)
            .context("Truncated tag")?
            .try_into()?;
        let mut end = start.checked_add(size).context("Record overflow")?;
        if &tag == b"CODE" {
            if code || size != 4 {
                bail!("Unsupported CODE framing");
            }
            code = true;
            let length = u32_at(raw, end)? as usize;
            end = end
                .checked_add(4)
                .and_then(|n| n.checked_add(length))
                .context("CODE overflow")?;
        }
        if end > raw.len() {
            bail!("Truncated GameData record");
        }
        result.push(Record {
            tag,
            full: at..end,
            payload: payload..end,
        });
        if &tag == b"ENDB" {
            if size != 4 || end != raw.len() {
                bail!("Noncanonical ENDB");
            }
            return Ok(result);
        }
        at = end;
    }
    bail!("Missing ENDB")
}
pub(crate) fn unique<'a>(records: &'a [Record], tag: &[u8; 4]) -> Result<Option<&'a Record>> {
    let mut found = records.iter().filter(|r| &r.tag == tag);
    let first = found.next();
    if found.next().is_some() {
        bail!("Duplicate GameData record");
    }
    Ok(first)
}
pub(crate) fn sized(tag: &[u8; 4], payload: &[u8]) -> Result<Vec<u8>> {
    let mut result = u32::try_from(payload.len().checked_add(4).context("Size overflow")?)?
        .to_le_bytes()
        .to_vec();
    result.extend(tag);
    result.extend(payload);
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn code_payload_is_not_a_record() -> Result<()> {
        let mut raw = sized(b"MASI", &0u32.to_le_bytes())?;
        raw.extend(4u32.to_le_bytes());
        raw.extend(b"CODE");
        let code = sized(b"MASI", &1u32.to_le_bytes())?;
        raw.extend((code.len() as u32).to_le_bytes());
        raw.extend(code);
        raw.extend(sized(b"ENDB", &[])?);
        let list = records(&raw)?;
        assert_eq!(list.len(), 3);
        assert!(unique(&list, b"MASI")?.is_some());
        raw.push(0);
        assert!(records(&raw).is_err());
        Ok(())
    }
}
