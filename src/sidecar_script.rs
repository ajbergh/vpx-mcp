//! Sidecar `.vbs` detection shared with the embedded VPXTool CLI.
//!
//! The implementation lives in `vendor/vpxtool/src/script_sidecar.rs` so the
//! server and embedded CLI inspect the same file with the same bounds.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// One sidecar script found beside a table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SidecarScript {
    /// Sidecar file name beside the table, for example `Table.vbs`.
    pub file: String,
    /// Stored size in bytes.
    pub bytes: u64,
    /// SHA-256 of the sidecar bytes in lowercase hex, omitted when unreadable
    /// or larger than the shared bounded read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

impl From<vpxtool::script_sidecar::SidecarScript> for SidecarScript {
    fn from(script: vpxtool::script_sidecar::SidecarScript) -> Self {
        Self {
            file: script.file,
            bytes: script.bytes,
            sha256: script.sha256,
        }
    }
}

impl SidecarScript {
    fn as_shared(&self) -> vpxtool::script_sidecar::SidecarScript {
        vpxtool::script_sidecar::SidecarScript {
            file: self.file.clone(),
            bytes: self.bytes,
            sha256: self.sha256.clone(),
        }
    }
}

/// Reads the sidecar script beside `table`, when it is a regular file.
pub fn find(table: &Path) -> Option<SidecarScript> {
    vpxtool::script_sidecar::find(table).map(SidecarScript::from)
}

/// One-line warning for commands that report diagnostics on stderr.
pub fn warning_line(table: &Path, sidecar: &SidecarScript) -> String {
    vpxtool::script_sidecar::warning_line(table, &sidecar.as_shared())
}
