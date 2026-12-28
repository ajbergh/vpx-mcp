// Modified by VPX MCP. See ../UPSTREAM.md.
//! Bounded, read-only inventory of the CFB streams in a VPX table.
//!
//! Stream paths are the absolute compound-file paths (for example
//! `/GameStg/GameData`), sorted lexicographically so repeated runs over the
//! same bytes return the same rows. The reader never writes, repairs or parses
//! the stream payloads; digests cover the stored bytes exactly as they are.
use sha2::{Digest, Sha256};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

/// Maximum number of stream rows returned in one inventory.
pub const MAX_STREAMS: usize = 4096;
/// Maximum number of stream entries inspected before refusing the container.
pub const MAX_ENUMERATED_STREAMS: usize = 100_000;
/// Maximum printed path length in bytes; longer paths are shortened on a
/// character boundary and flagged with `path_truncated`.
pub const MAX_PATH_BYTES: usize = 512;
/// Maximum total stream bytes hashed in one inventory.
pub const MAX_BYTES_READ: u64 = 256 * 1024 * 1024;
/// Maximum serialized JSON size of the returned rows, leaving headroom for the
/// inventory envelope under the 4 MiB native-worker response limit.
const MAX_SERIALIZED_ROW_BYTES: usize = 3_000_000;

/// Limits applied to one stream inventory.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StreamLimits {
    pub max_streams: usize,
    pub max_enumerated_streams: usize,
    pub max_path_bytes: usize,
    pub max_bytes_read: u64,
}

impl Default for StreamLimits {
    fn default() -> Self {
        Self {
            max_streams: MAX_STREAMS,
            max_enumerated_streams: MAX_ENUMERATED_STREAMS,
            max_path_bytes: MAX_PATH_BYTES,
            max_bytes_read: MAX_BYTES_READ,
        }
    }
}

/// One stream row: its compound-file path, stored size and SHA-256 digest.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StreamEntry {
    pub path: String,
    /// True when `path` was shortened to `limits.max_path_bytes`.
    pub path_truncated: bool,
    /// Size from the CFB directory entry, before any reading.
    pub stored_bytes: u64,
    /// Lowercase hex SHA-256 of the stored stream bytes.
    pub sha256: String,
}

/// Result of a bounded stream inventory.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StreamInventory {
    pub schema_version: u32,
    /// Streams found in the container (before the return limit).
    pub total_streams: usize,
    /// Streams included in `streams`.
    pub returned_streams: usize,
    /// Stream bytes hashed for the returned rows.
    pub bytes_read: u64,
    /// True when a limit stopped the inventory before all streams were listed.
    pub truncated: bool,
    /// `stream_count`, `response_budget` or `byte_budget` when `truncated`;
    /// otherwise null.
    pub truncation_reason: Option<String>,
    /// True when at least one returned path was shortened.
    pub path_truncated: bool,
    pub limits: StreamLimits,
    pub streams: Vec<StreamEntry>,
}

/// Lists every CFB stream of a VPX table with default limits.
pub fn list_streams(path: &Path) -> io::Result<StreamInventory> {
    list_streams_with_limits(path, &StreamLimits::default())
}

struct Discovered {
    display: String,
    path: PathBuf,
    stored_bytes: u64,
}

fn bounded_path(path: &str, max: usize) -> (String, bool) {
    let mut end = path.len().min(max);
    while !path.is_char_boundary(end) {
        end -= 1;
    }
    (path[..end].to_owned(), end < path.len())
}

/// Lists the CFB streams of a VPX table with explicit bounds.
///
/// Refuses files that are not compound files and compound files without a
/// `/GameStg` storage. A table whose `GameStg/GameData` is malformed still
/// lists; the stored bytes are hashed without parsing or repair.
pub fn list_streams_with_limits(path: &Path, limits: &StreamLimits) -> io::Result<StreamInventory> {
    list_streams_with_budget(path, limits, MAX_SERIALIZED_ROW_BYTES)
}

/// Lists the CFB streams with an explicit serialized-row budget. The native
/// worker rejects responses above 4 MiB, so the default budget leaves headroom
/// for the inventory envelope.
pub fn list_streams_with_budget(
    path: &Path,
    limits: &StreamLimits,
    serialized_budget: usize,
) -> io::Result<StreamInventory> {
    if limits.max_streams == 0 || limits.max_enumerated_streams == 0 || limits.max_path_bytes == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "stream inventory limits must be positive",
        ));
    }
    let mut compound = match crate::open_with_retry(path, |path| cfb::open(path)) {
        Ok(compound) => compound,
        // Keep the lock conflict kind so the CLI can report exit 2.
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Err(error),
        Err(error) => {
            return Err(io::Error::new(
                error.kind(),
                format!("Cannot open {} as a compound file: {error}", path.display()),
            ));
        }
    };
    if !compound.is_storage("/GameStg") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Not a VPX table: missing /GameStg storage",
        ));
    }

    let mut discovered = Vec::new();
    {
        for entry in compound.walk_storage("/")? {
            if !entry.is_stream() {
                continue;
            }
            if discovered.len() >= limits.max_enumerated_streams {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "VPX has more than {} streams",
                        limits.max_enumerated_streams
                    ),
                ));
            }
            let display = entry.path().to_string_lossy().replace('\\', "/");
            discovered.push(Discovered {
                display,
                path: entry.path().to_path_buf(),
                stored_bytes: entry.len(),
            });
        }
    }
    discovered.sort_by(|left, right| left.display.cmp(&right.display));
    let total_streams = discovered.len();

    let mut streams = Vec::new();
    let mut bytes_read = 0u64;
    let mut serialized_rows = 0usize;
    let mut truncation_reason = None;
    for (index, entry) in discovered.iter().enumerate() {
        if index >= limits.max_streams {
            truncation_reason = Some("stream_count".to_string());
            break;
        }
        let next_read = bytes_read
            .checked_add(entry.stored_bytes)
            .filter(|total| *total <= limits.max_bytes_read);
        if next_read.is_none() {
            truncation_reason = Some("byte_budget".to_string());
            break;
        }
        let (display, path_truncated) = bounded_path(&entry.display, limits.max_path_bytes);
        let probe = StreamEntry {
            path: display.clone(),
            path_truncated,
            stored_bytes: entry.stored_bytes,
            sha256: "0".repeat(64),
        };
        let serialized_len = serde_json::to_vec(&probe)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))?
            .len()
            + usize::from(!streams.is_empty());
        if serialized_rows.saturating_add(serialized_len) > serialized_budget {
            truncation_reason = Some("response_budget".to_string());
            break;
        }
        let mut stream = compound.open_stream(&entry.path)?;
        let mut hasher = Sha256::new();
        let mut read_total = 0u64;
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let read = stream.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            read_total = read_total.checked_add(read as u64).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "stream length overflow")
            })?;
            if read_total > entry.stored_bytes {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("Stream {} grew while reading", entry.display),
                ));
            }
            hasher.update(&buffer[..read]);
        }
        if read_total != entry.stored_bytes {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Stream {} length changed while reading", entry.display),
            ));
        }
        bytes_read += read_total;
        serialized_rows += serialized_len;
        let digest: String = hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        streams.push(StreamEntry {
            path: display,
            path_truncated,
            stored_bytes: entry.stored_bytes,
            sha256: digest,
        });
    }
    let returned_streams = streams.len();
    let path_truncated = streams.iter().any(|entry| entry.path_truncated);
    Ok(StreamInventory {
        schema_version: 1,
        total_streams,
        returned_streams,
        bytes_read,
        truncated: truncation_reason.is_some(),
        truncation_reason,
        path_truncated,
        limits: limits.clone(),
        streams,
    })
}
