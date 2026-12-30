// Modified by VPX MCP. See ../UPSTREAM.md.
//! Tolerant `GameStg/GameData` reading for tables whose `CODE` record length is
//! a few bytes short of the stored script.
//!
//! Visual Pinball opens such tables, the strict VPin walker does not: after the
//! declared string the reader lands on the residual byte instead of the next
//! record header and reports `Empty tag`. The repair never drops script bytes:
//! the declared length is extended over the residual so the next record header
//! lines up again, and the anomaly is reported as a warning.
use std::fs;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use vpin::vpx;
use vpin::vpx::gamedata::GameData;

/// The stream that carries the BIFF record list of a table.
pub const GAMEDATA_STREAM: &str = "GameStg/GameData";
/// Warning code recorded when the `CODE` length field was extended.
pub const CODE_LENGTH_RESIDUAL: &str = "gamedata.code-length-residual";
/// How far a length-prefixed string may fall short of the next record header.
const MAX_CODE_RESIDUAL: usize = 3;

static COPY_COUNTER: AtomicU64 = AtomicU64::new(0);

/// One anomaly found while reading `GameStg/GameData`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GamedataWarning {
    /// Stable warning code, `gamedata.code-length-residual`.
    pub code: String,
    /// Offset of the first residual byte in the `GameData` stream.
    pub offset: usize,
    /// Number of residual bytes the declared length did not cover.
    pub residual: u32,
}

impl GamedataWarning {
    fn code_length_residual(offset: usize, residual: usize) -> Self {
        Self {
            code: CODE_LENGTH_RESIDUAL.to_string(),
            offset,
            residual: residual as u32,
        }
    }
}

/// Where the `CODE` record sits and how far its length is short.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeLengthResidual {
    /// The reported warning.
    pub warning: GamedataWarning,
    /// Offset of the `strlen` field inside the `CODE` record.
    pub len_offset: usize,
    /// Offset of the first byte after the declared string.
    pub text_end: usize,
    declared: u32,
    residual: u32,
}

/// The record header at `offset`, when `size >= 4` and the tag is a plausible
/// uppercase BIFF tag.
fn record_size(stream: &[u8], offset: usize) -> Option<usize> {
    let header = stream.get(offset..offset + 8)?;
    let size = u32::from_le_bytes(header[..4].try_into().ok()?) as usize;
    if size < 4 {
        return None;
    }
    let tag = &header[4..8];
    if !tag
        .iter()
        .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
    {
        return None;
    }
    if offset + 4 + size > stream.len() {
        return None;
    }
    Some(size)
}

/// True when the record list starting at `from` reaches `ENDB` exactly at the
/// end of the stream.
fn walk_reaches_end(stream: &[u8], from: usize) -> bool {
    let mut offset = from;
    loop {
        let Some(size) = record_size(stream, offset) else {
            return false;
        };
        let is_end = &stream[offset + 4..offset + 8] == b"ENDB";
        offset += 4 + size;
        if is_end {
            return offset == stream.len();
        }
        if offset >= stream.len() {
            return false;
        }
    }
}

/// Reports the `CODE` length residual of a `GameData` stream, if it has one.
///
/// A truncated string (declared length beyond the stream) and a stream whose
/// records are broken for another reason return `None`, so the strict reader
/// keeps failing with its own message.
pub fn code_length_residual(stream: &[u8]) -> Option<CodeLengthResidual> {
    let mut offset = 0usize;
    while let Some(size) = record_size(stream, offset) {
        let tag = &stream[offset + 4..offset + 8];
        if tag == b"ENDB" {
            return None;
        }
        if tag == b"CODE" {
            let declared =
                u32::from_le_bytes(stream.get(offset + 8..offset + 12)?.try_into().ok()?);
            let text_end = offset.checked_add(12)?.checked_add(declared as usize)?;
            if text_end > stream.len() || walk_reaches_end(stream, text_end) {
                return None;
            }
            for residual in 1..=MAX_CODE_RESIDUAL {
                let next = text_end + residual;
                if next >= stream.len() {
                    break;
                }
                if walk_reaches_end(stream, next) {
                    return Some(CodeLengthResidual {
                        warning: GamedataWarning::code_length_residual(text_end, residual),
                        len_offset: offset + 8,
                        text_end,
                        declared,
                        residual: residual as u32,
                    });
                }
            }
            return None;
        }
        offset += 4 + size;
    }
    None
}

/// The stream with the declared length extended over the residual bytes. The
/// script handed to callers is `text[..declared + residual]`.
fn length_included(stream: &[u8], residual: &CodeLengthResidual) -> Vec<u8> {
    let mut repaired = stream.to_vec();
    let length = residual.declared + residual.residual;
    repaired[residual.len_offset..residual.len_offset + 4].copy_from_slice(&length.to_le_bytes());
    repaired
}

/// The stream with the residual bytes removed and the declared length kept.
fn length_removed(stream: &[u8], residual: &CodeLengthResidual) -> Vec<u8> {
    let mut repaired = Vec::with_capacity(stream.len() - residual.residual as usize);
    repaired.extend_from_slice(&stream[..residual.text_end]);
    repaired.extend_from_slice(&stream[residual.text_end + residual.residual as usize..]);
    repaired
}

/// Reads the raw `GameStg/GameData` stream of a table.
pub fn read_gamedata_stream(path: &Path) -> io::Result<Vec<u8>> {
    let mut compound = cfb::open(path)?;
    let mut stream = compound.open_stream(GAMEDATA_STREAM)?;
    let mut data = Vec::with_capacity(stream.len() as usize);
    stream.read_to_end(&mut data)?;
    Ok(data)
}

/// Reads the game data of a table, extending a short `CODE` length instead of
/// failing. The warning list is empty for a canonical table.
pub fn read_gamedata(path: &Path) -> io::Result<(GameData, Vec<GamedataWarning>)> {
    let version = vpx::open(path)?.read_version()?;
    let stream = read_gamedata_stream(path)?;
    let mut warnings = Vec::new();
    let stream = match code_length_residual(&stream) {
        Some(residual) => {
            warnings.push(residual.warning.clone());
            length_included(&stream, &residual)
        }
        None => stream,
    };
    let gamedata = vpx::gamedata::read_all_gamedata_records(&stream, &version)?;
    Ok((gamedata, warnings))
}

/// Reads the embedded script of a table without executing it.
pub fn read_script(path: &Path) -> io::Result<(String, Vec<GamedataWarning>)> {
    let (gamedata, warnings) = read_gamedata(path)?;
    Ok((gamedata.code.string, warnings))
}

/// The decoded script text, its stored byte encoding and the exact stored bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptWithEncoding {
    /// Decoded text as Visual Pinball reads it.
    pub text: String,
    /// `utf-8` or `latin-1` (the encoding the stored bytes had in the table).
    pub encoding: &'static str,
    /// Exact bytes the table stores for the script (the round-trip form).
    pub stored_bytes: Vec<u8>,
}

/// Reads the embedded script together with its stored encoding and bytes.
/// Read-only: a table with a short `CODE` length is read from a repaired copy.
pub fn read_script_with_encoding(
    path: &Path,
) -> io::Result<(ScriptWithEncoding, Vec<GamedataWarning>)> {
    let (gamedata, warnings) = read_gamedata(path)?;
    let encoding = match gamedata.code.encoding {
        vpx::model::StringEncoding::Utf8 => "utf-8",
        vpx::model::StringEncoding::Latin1 => "latin-1",
    };
    let stored_bytes: Vec<u8> = gamedata.code.clone().into();
    Ok((
        ScriptWithEncoding {
            text: gamedata.code.string,
            encoding,
            stored_bytes,
        },
        warnings,
    ))
}

/// A temporary copy of a table whose `GameData` stream was repaired.
#[derive(Debug)]
pub struct RepairedCopy {
    path: PathBuf,
}

impl RepairedCopy {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for RepairedCopy {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Copies a table and overwrites its `GameStg/GameData` stream with `stream`.
pub fn repaired_copy(source: &Path, stream: &[u8]) -> io::Result<RepairedCopy> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    let counter = COPY_COUNTER.fetch_add(1, Ordering::Relaxed);
    let name = format!("vpx-repaired-{}-{stamp}-{counter}.vpx", std::process::id());
    let path = std::env::temp_dir().join(name);
    fs::File::options()
        .write(true)
        .create_new(true)
        .open(&path)?;
    let copy = RepairedCopy { path };
    fs::copy(source, copy.path())?;
    let mut compound = cfb::open_rw(copy.path())?;
    {
        let mut target = compound.open_stream(GAMEDATA_STREAM)?;
        target.seek(SeekFrom::Start(0))?;
        target.write_all(stream)?;
        target.set_len(stream.len() as u64)?;
        target.flush()?;
    }
    compound.flush()?;
    Ok(copy)
}

/// A table path that the strict VPin reader accepts, plus any repair warning.
/// The original path is used unchanged when no repair is needed, so no
/// temporary file exists for a canonical table.
pub struct ReadableTable {
    path: PathBuf,
    warnings: Vec<GamedataWarning>,
    copy: Option<RepairedCopy>,
}

impl ReadableTable {
    /// The path to read: the original table or a repaired temporary copy.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Repairs applied to reach this path; empty for a canonical table.
    pub fn warnings(&self) -> &[GamedataWarning] {
        &self.warnings
    }

    /// True when the table needed a repaired copy.
    pub fn repaired(&self) -> bool {
        self.copy.is_some()
    }
}

/// Opens a table for reading, repairing a short `CODE` length on a temporary
/// copy when the table has the anomaly. Read-only: the source is never written.
pub fn readable_table(path: &Path) -> io::Result<ReadableTable> {
    let unchanged = |path: &Path| ReadableTable {
        path: path.to_path_buf(),
        warnings: Vec::new(),
        copy: None,
    };
    let stream = match read_gamedata_stream(path) {
        Ok(stream) => stream,
        // Not a table this reader can help with; the caller reports its error.
        Err(_) => return Ok(unchanged(path)),
    };
    let Some(residual) = code_length_residual(&stream) else {
        return Ok(unchanged(path));
    };
    let copy = repaired_copy(path, &length_included(&stream, &residual))?;
    Ok(ReadableTable {
        path: copy.path().to_path_buf(),
        warnings: vec![residual.warning],
        copy: Some(copy),
    })
}

/// How the stored MAC was compared with the table content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MacBasis {
    /// The stored length was used as is (a canonical table).
    AsStored,
    /// The `CODE` length was extended over the residual bytes.
    ResidualIncluded,
    /// The residual bytes were removed and the stored length kept.
    ResidualRemoved,
    /// No comparison was possible.
    Unavailable,
}

impl MacBasis {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AsStored => "as-stored",
            Self::ResidualIncluded => "code-length-residual-included",
            Self::ResidualRemoved => "code-length-residual-removed",
            Self::Unavailable => "unavailable",
        }
    }
}

/// The result of comparing a table's stored MAC with its content.
#[derive(Debug, Clone)]
pub struct MacVerification {
    /// The MAC stored in the table, when it has one.
    pub stored: Option<Vec<u8>>,
    /// The MAC the content signs to, when it could be computed.
    pub computed: Option<Vec<u8>>,
    /// True only when a stored MAC equals the computed one.
    pub valid: bool,
    /// How the comparison was reached.
    pub basis: MacBasis,
    /// Repairs needed before the content could be read.
    pub warnings: Vec<GamedataWarning>,
    /// Why no comparison was possible.
    pub error: Option<String>,
}

fn stored_and_computed(path: &Path) -> io::Result<(Option<Vec<u8>>, Vec<u8>)> {
    let mut table = vpx::open(path)?;
    let stored = match table.read_mac() {
        Ok(mac) => Some(mac),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    Ok((stored, table.compute_mac()?))
}

fn unavailable(error: impl ToString, warnings: Vec<GamedataWarning>) -> MacVerification {
    MacVerification {
        stored: None,
        computed: None,
        valid: false,
        basis: MacBasis::Unavailable,
        warnings,
        error: Some(error.to_string()),
    }
}

/// Compares the stored MAC of a table with its content, repairing a short
/// `CODE` length on a temporary copy when needed.
///
/// A table with the length residual is compared twice: with the residual bytes
/// counted (the script Visual Pinball holds) and with them removed (the length
/// field as stored). Which basis matched is reported.
pub fn verify_mac(path: &Path) -> MacVerification {
    let stream = match read_gamedata_stream(path) {
        Ok(stream) => stream,
        Err(error) => return unavailable(error, Vec::new()),
    };
    let Some(residual) = code_length_residual(&stream) else {
        return match stored_and_computed(path) {
            Ok((stored, computed)) => MacVerification {
                valid: stored.as_deref() == Some(computed.as_slice()),
                stored,
                computed: Some(computed),
                basis: MacBasis::AsStored,
                warnings: Vec::new(),
                error: None,
            },
            Err(error) => unavailable(error, Vec::new()),
        };
    };
    let mut verification = MacVerification {
        stored: None,
        computed: None,
        valid: false,
        basis: MacBasis::Unavailable,
        warnings: vec![residual.warning.clone()],
        error: None,
    };
    for (basis, repaired) in [
        (
            MacBasis::ResidualIncluded,
            length_included(&stream, &residual),
        ),
        (
            MacBasis::ResidualRemoved,
            length_removed(&stream, &residual),
        ),
    ] {
        let copy = match repaired_copy(path, &repaired) {
            Ok(copy) => copy,
            Err(error) => {
                verification.error = Some(error.to_string());
                continue;
            }
        };
        match stored_and_computed(copy.path()) {
            Ok((stored, computed)) => {
                let matched = stored.as_deref() == Some(computed.as_slice());
                verification.stored = stored;
                verification.computed = Some(computed);
                verification.basis = basis;
                verification.valid = matched;
                verification.error = None;
                if matched {
                    break;
                }
            }
            Err(error) => verification.error = Some(error.to_string()),
        }
    }
    verification
}

/// Renders warning text for diagnostics on stderr.
pub fn warning_line(warning: &GamedataWarning) -> String {
    format!(
        "VPX_GAMEDATA_WARNING: {} at offset {} ({} residual byte{})",
        warning.code,
        warning.offset,
        warning.residual,
        if warning.residual == 1 { "" } else { "s" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(tag: &str, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&(4 + data.len() as u32).to_le_bytes());
        out.extend_from_slice(tag.as_bytes());
        out.extend_from_slice(data);
        out
    }

    fn code_record(script: &[u8], declared: usize) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&4u32.to_le_bytes());
        out.extend_from_slice(b"CODE");
        out.extend_from_slice(&(declared as u32).to_le_bytes());
        out.extend_from_slice(script);
        out
    }

    /// A `GameData`-shaped stream: `NAME`, `CODE`, residual bytes, `TLCK`, `ENDB`.
    fn stream(script: &[u8], declared: usize, residual: &[u8]) -> Vec<u8> {
        let mut out = record("NAME", &[1, 0, 0, 0, b'A', 0]);
        out.extend_from_slice(&code_record(script, declared));
        out.extend_from_slice(residual);
        out.extend_from_slice(&record("TLCK", &[0, 0, 0, 0]));
        out.extend_from_slice(&record("ENDB", &[]));
        out
    }

    #[test]
    fn canonical_stream_has_no_residual() {
        let data = stream(b"x = 1\r\n", 8, b"");
        assert_eq!(code_length_residual(&data), None);
    }

    #[test]
    fn one_byte_residual_is_reported_at_the_text_end() {
        let script = b"x = 1\r\n";
        let data = stream(&script[..6], 6, &script[6..]);
        let found = code_length_residual(&data).expect("residual");
        assert_eq!(found.warning.code, CODE_LENGTH_RESIDUAL);
        assert_eq!(found.warning.residual, 1);
        assert_eq!(found.declared, 6);
        // NAME record is 14 bytes; CODE header/declared length is 12 more.
        assert_eq!(found.text_end, 14 + 4 + 4 + 4 + 6);
        assert_eq!(found.warning.offset, found.text_end);
        let repaired = length_included(&data, &found);
        assert_eq!(code_length_residual(&repaired), None);
        assert_eq!(
            u32::from_le_bytes(
                repaired[found.len_offset..found.len_offset + 4]
                    .try_into()
                    .unwrap()
            ),
            7
        );
        let shortened = length_removed(&data, &found);
        assert_eq!(code_length_residual(&shortened), None);
        assert_eq!(shortened.len(), data.len() - 1);
    }

    #[test]
    fn a_truncated_string_is_not_repaired() {
        let data = stream(b"x = 1", 99, b"");
        assert_eq!(code_length_residual(&data), None);
    }

    #[test]
    fn more_than_three_residual_bytes_are_not_repaired() {
        let script = b"x = 1\r\nabcdef";
        let data = stream(&script[..7], 7, &script[7..]);
        assert_eq!(code_length_residual(&data), None);
    }

    #[test]
    fn warning_line_names_the_code_and_offset() {
        let warning = GamedataWarning::code_length_residual(160_983, 1);
        let line = warning_line(&warning);
        assert!(line.starts_with("VPX_GAMEDATA_WARNING: gamedata.code-length-residual"));
        assert!(line.contains("160983"));
    }
}
