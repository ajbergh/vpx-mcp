//! Read-only, bounded inventory of the raw CFB streams in a VPX table.
//!
//! The reader lives in the embedded VPXTool crate so the MCP tool and
//! `ls --streams` share one implementation; see
//! `vendor/vpxtool/src/streams.rs`. Digests cover the stored stream bytes
//! without parsing, repairing or writing the table.
use anyhow::{Context, Result};
use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Bounds applied to a stream inventory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StreamLimits {
    /// Maximum stream rows returned.
    pub max_streams: usize,
    /// Maximum stream entries inspected before refusing the container.
    pub max_enumerated_streams: usize,
    /// Maximum path length in bytes; longer paths are shortened on a
    /// character boundary.
    pub max_path_bytes: usize,
    /// Maximum total stream bytes hashed.
    pub max_bytes_read: u64,
}

/// One CFB stream: its path, stored size and SHA-256 digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StreamEntry {
    /// Absolute compound-file path, for example `/GameStg/GameData`.
    pub path: String,
    /// True when `path` was shortened to `limits.max_path_bytes`.
    pub path_truncated: bool,
    /// Size from the CFB directory entry, before any reading.
    pub stored_bytes: u64,
    /// Lowercase hex SHA-256 of the stored stream bytes.
    pub sha256: String,
}

/// Bounded stream inventory of one table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StreamInventory {
    pub schema_version: u32,
    /// Streams found in the container, before the return limit.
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

impl From<vpxtool::streams::StreamLimits> for StreamLimits {
    fn from(limits: vpxtool::streams::StreamLimits) -> Self {
        Self {
            max_streams: limits.max_streams,
            max_enumerated_streams: limits.max_enumerated_streams,
            max_path_bytes: limits.max_path_bytes,
            max_bytes_read: limits.max_bytes_read,
        }
    }
}

impl From<vpxtool::streams::StreamEntry> for StreamEntry {
    fn from(entry: vpxtool::streams::StreamEntry) -> Self {
        Self {
            path: entry.path,
            path_truncated: entry.path_truncated,
            stored_bytes: entry.stored_bytes,
            sha256: entry.sha256,
        }
    }
}

impl From<vpxtool::streams::StreamInventory> for StreamInventory {
    fn from(inventory: vpxtool::streams::StreamInventory) -> Self {
        Self {
            schema_version: inventory.schema_version,
            total_streams: inventory.total_streams,
            returned_streams: inventory.returned_streams,
            bytes_read: inventory.bytes_read,
            truncated: inventory.truncated,
            truncation_reason: inventory.truncation_reason,
            path_truncated: inventory.path_truncated,
            limits: inventory.limits.into(),
            streams: inventory
                .streams
                .into_iter()
                .map(StreamEntry::from)
                .collect(),
        }
    }
}

/// Lists the raw CFB streams of a table with the default bounds.
pub fn list(path: &Path) -> Result<StreamInventory> {
    list_with_limits(path, &vpxtool::streams::StreamLimits::default())
}

pub(crate) fn list_with_limits(
    path: &Path,
    limits: &vpxtool::streams::StreamLimits,
) -> Result<StreamInventory> {
    let inventory = vpxtool::streams::list_streams_with_limits(path, limits)
        .with_context(|| format!("Cannot list CFB streams in {}", path.display()))?;
    Ok(inventory.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;
    use sha2::{Digest, Sha256};
    use std::collections::BTreeMap;
    use std::io::Read;

    fn minimal_table(name: &str) -> Result<std::path::PathBuf> {
        let dir = tempfile::tempdir()?;
        let path = dir.keep().join(name);
        vpin::vpx::new_minimal_vpx(&path)?;
        // Add one game item so a slot stream is present besides the core ones.
        let mut table = vpin::vpx::read(&path)?;
        let mut trigger = vpin::vpx::gameitem::trigger::Trigger::default();
        trigger.name = "StreamTestTrigger".to_string();
        table.add_game_item(vpin::vpx::gameitem::GameItemEnum::Trigger(trigger));
        vpin::vpx::write(&path, &table)?;
        Ok(path)
    }

    fn stream_digests(path: &Path) -> Result<BTreeMap<String, (u64, String)>> {
        let mut compound = cfb::open(path)?;
        let mut paths = Vec::new();
        for entry in compound.walk_storage("/")? {
            if entry.is_stream() {
                paths.push(entry.path().to_path_buf());
            }
        }
        let mut result = BTreeMap::new();
        for path in paths {
            let display = path.to_string_lossy().replace('\\', "/");
            let mut stream = compound.open_stream(&path)?;
            let mut bytes = Vec::new();
            stream.read_to_end(&mut bytes)?;
            result.insert(
                display,
                (bytes.len() as u64, format!("{:x}", Sha256::digest(&bytes))),
            );
        }
        Ok(result)
    }

    #[test]
    fn inventory_lists_sorted_streams_with_exact_stored_digests() -> Result<()> {
        let path = minimal_table("Streams.vpx")?;
        let before = std::fs::read(&path)?;
        let inventory = list(&path)?;
        assert_eq!(inventory.schema_version, 1);
        assert!(!inventory.truncated);
        assert_eq!(inventory.truncation_reason, None);
        assert!(!inventory.path_truncated);
        assert_eq!(inventory.total_streams, inventory.returned_streams);
        assert_eq!(inventory.returned_streams, inventory.streams.len());
        assert_eq!(
            inventory.bytes_read,
            inventory
                .streams
                .iter()
                .map(|row| row.stored_bytes)
                .sum::<u64>()
        );
        let expected = stream_digests(&path)?;
        let paths: Vec<&str> = inventory
            .streams
            .iter()
            .map(|row| row.path.as_str())
            .collect();
        assert!(paths.windows(2).all(|pair| pair[0] < pair[1]), "{paths:?}");
        assert!(paths.contains(&"/GameStg/GameData"), "{paths:?}");
        assert!(paths.contains(&"/GameStg/Version"), "{paths:?}");
        assert!(paths.contains(&"/GameStg/MAC"), "{paths:?}");
        assert!(
            paths
                .iter()
                .any(|path| path.starts_with("/GameStg/GameItem")),
            "{paths:?}"
        );
        for row in &inventory.streams {
            assert_eq!(row.sha256.len(), 64, "{row:?}");
            assert!(!row.path_truncated);
            let (bytes, sha256) = expected
                .get(&row.path)
                .unwrap_or_else(|| panic!("unexpected stream path {}", row.path));
            assert_eq!(row.stored_bytes, *bytes, "{row:?}");
            assert_eq!(row.sha256, *sha256, "{row:?}");
        }
        assert_eq!(std::fs::read(&path)?, before, "stream listing is read-only");
        Ok(())
    }

    #[test]
    fn limits_truncate_rows_paths_and_byte_budget_deterministically() -> Result<()> {
        let path = minimal_table("Limits.vpx")?;
        let defaults = vpxtool::streams::StreamLimits::default();
        let count_limits = vpxtool::streams::StreamLimits {
            max_streams: 2,
            max_path_bytes: 12,
            ..defaults.clone()
        };
        let first = list_with_limits(&path, &count_limits)?;
        let second = list_with_limits(&path, &count_limits)?;
        assert_eq!(first, second, "ordered output is deterministic");
        assert_eq!(first.returned_streams, 2);
        assert!(first.total_streams > first.returned_streams);
        assert!(first.truncated);
        assert_eq!(first.truncation_reason.as_deref(), Some("stream_count"));
        assert!(first.path_truncated);
        for row in &first.streams {
            assert!(row.path.len() <= 12, "{row:?}");
            assert!(row.path_truncated, "{row:?}");
        }

        let budget_limits = vpxtool::streams::StreamLimits {
            max_bytes_read: 0,
            ..defaults
        };
        let empty = list_with_limits(&path, &budget_limits)?;
        assert_eq!(empty.returned_streams, 0);
        assert!(empty.total_streams > 0);
        assert!(empty.truncated);
        assert_eq!(empty.truncation_reason.as_deref(), Some("byte_budget"));
        assert_eq!(empty.bytes_read, 0);
        Ok(())
    }

    #[test]
    fn unreadable_and_unsupported_containers_are_refused() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let junk = dir.path().join("Junk.vpx");
        std::fs::write(&junk, b"not a compound file")?;
        let error = list(&junk).expect_err("junk must be refused");
        assert!(format!("{error:#}").contains("compound file"), "{error:#}");

        let other = dir.path().join("Other.cfb");
        {
            let mut compound = cfb::create(&other)?;
            let mut stream = compound.create_stream("/Other")?;
            std::io::Write::write_all(&mut stream, b"data")?;
            compound.flush()?;
        }
        let before = std::fs::read(&other)?;
        let error = list(&other).expect_err("non-VPX compound file must be refused");
        assert!(
            format!("{error:#}").contains("missing /GameStg"),
            "{error:#}"
        );
        assert_eq!(std::fs::read(&other)?, before);
        Ok(())
    }

    #[test]
    fn response_budget_truncates_before_the_serialized_rows_grow_too_large() -> Result<()> {
        let path = minimal_table("Budget.vpx")?;
        let limits = vpxtool::streams::StreamLimits::default();
        let inventory = vpxtool::streams::list_streams_with_budget(&path, &limits, 300)?;
        assert!(inventory.truncated);
        assert_eq!(
            inventory.truncation_reason.as_deref(),
            Some("response_budget")
        );
        assert!(inventory.returned_streams < inventory.total_streams);
        assert_eq!(inventory.returned_streams, inventory.streams.len());
        assert!(inventory.returned_streams > 0);
        Ok(())
    }
}
