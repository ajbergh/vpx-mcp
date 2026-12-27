// Modified by VPX MCP. See ../UPSTREAM.md.
//! Sidecar-script detection shared by the embedded VPXTool CLI and vpx-mcp.
//!
//! A `<table>.vbs` beside a table is picked up by Visual Pinball instead of
//! the embedded script, so `importvbs` from exactly that file leaves the table
//! shadowed. The check is read-only and bounded.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::atomic::{AtomicU32, Ordering};

/// Largest sidecar script hashed; a larger file is still reported without a digest.
pub const MAX_SIDECAR_SCRIPT_BYTES: u64 = 8 * 1024 * 1024;
/// stderr warning prefix used by every human-facing surface.
pub const WARNING_PREFIX: &str = "VPX_SIDECAR_SCRIPT_WARNING";

/// One sidecar script found beside a table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidecarScript {
    /// Sidecar file name beside the table, for example `Table.vbs`.
    pub file: String,
    /// Stored size in bytes.
    pub bytes: u64,
    /// SHA-256 of the sidecar bytes in lowercase hex, omitted when unreadable
    /// or larger than [`MAX_SIDECAR_SCRIPT_BYTES`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

/// The sidecar path Visual Pinball looks for beside a table.
pub fn path_for(table: &Path) -> PathBuf {
    table.with_extension("vbs")
}

/// Reads the sidecar script beside `table`, when it is a regular file.
pub fn find(table: &Path) -> Option<SidecarScript> {
    let path = path_for(table);
    let metadata = std::fs::metadata(&path).ok()?;
    if !metadata.is_file() {
        return None;
    }
    let file = path.file_name()?.to_string_lossy().into_owned();
    let sha256 = sha256_bounded(&path).ok().flatten();
    Some(SidecarScript {
        file,
        bytes: metadata.len(),
        sha256,
    })
}

fn sha256_bounded(path: &Path) -> io::Result<Option<String>> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        total = total.saturating_add(read as u64);
        if total > MAX_SIDECAR_SCRIPT_BYTES {
            return Ok(None);
        }
        hasher.update(&buffer[..read]);
    }
    let digest = hasher.finalize();
    Ok(Some(
        digest.iter().map(|byte| format!("{byte:02x}")).collect(),
    ))
}

/// One-line warning for commands that print text or report diagnostics on stderr.
pub fn warning_line(table: &Path, sidecar: &SidecarScript) -> String {
    format!(
        "{WARNING_PREFIX}: {} is a sidecar script beside {} ({} bytes) that Visual Pinball loads instead of the embedded script; move or delete it before running the embedded script",
        path_for(table).display(),
        table.display(),
        sidecar.bytes
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn scratch() -> PathBuf {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "vpxtool-sidecar-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_sidecar_is_found_hashed_and_warned() {
        let dir = scratch();
        let table = dir.join("Table.vpx");
        std::fs::write(&table, b"table").unwrap();
        assert!(find(&table).is_none());

        let sidecar = dir.join("Table.vbs");
        std::fs::write(&sidecar, b"abc").unwrap();
        let found = find(&table).expect("sidecar");
        assert_eq!(found.file, "Table.vbs");
        assert_eq!(found.bytes, 3);
        assert_eq!(
            found.sha256.as_deref(),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
        let line = warning_line(&table, &found);
        assert!(line.starts_with(WARNING_PREFIX));
        assert!(line.contains("Table.vbs"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_directory_named_like_a_sidecar_is_not_a_script() {
        let dir = scratch();
        let table = dir.join("Table.vpx");
        std::fs::write(&table, b"table").unwrap();
        std::fs::create_dir(dir.join("Table.vbs")).unwrap();
        assert!(find(&table).is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_hash_read_is_bounded() {
        let dir = scratch();
        let path = dir.join("large.vbs");
        let mut file = File::create(&path).unwrap();
        let mut remaining = MAX_SIDECAR_SCRIPT_BYTES + 1;
        let chunk = [b'x'; 64 * 1024];
        while remaining > 0 {
            let write = remaining.min(chunk.len() as u64) as usize;
            file.write_all(&chunk[..write]).unwrap();
            remaining -= write as u64;
        }
        assert_eq!(sha256_bounded(&path).unwrap(), None);
        std::fs::remove_dir_all(&dir).ok();
    }
}
