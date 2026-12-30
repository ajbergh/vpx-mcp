//! Tolerant `GameStg/GameData` reading for tables whose `CODE` record length is
//! a few bytes short of the stored script.
//!
//! The reader lives in the embedded VPXTool crate so its CLI and this server
//! share one implementation; see `vendor/vpxtool/src/gamedata_resilience.rs`.
//! Nothing here writes to a table: a table that needs the repair is read
//! through a temporary copy.
pub use vpxtool::gamedata_resilience::{read_gamedata, read_script, readable_table};

use crate::worker::NativeOp;
use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// One `GameData` anomaly reported to MCP callers. The same shape the embedded
/// VPXTool CLI reports; the types are separate so this one can carry a JSON
/// schema.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GamedataWarning {
    /// Stable warning code, `gamedata.code-length-residual`.
    pub code: String,
    /// Offset of the first residual byte in the `GameData` stream.
    pub offset: usize,
    /// Number of residual bytes the declared length did not cover.
    pub residual: u32,
}

impl From<vpxtool::gamedata_resilience::GamedataWarning> for GamedataWarning {
    fn from(warning: vpxtool::gamedata_resilience::GamedataWarning) -> Self {
        Self {
            code: warning.code,
            offset: warning.offset,
            residual: warning.residual,
        }
    }
}

/// Converts a warning list from the shared reader.
pub fn warnings(
    warnings: Vec<vpxtool::gamedata_resilience::GamedataWarning>,
) -> Vec<GamedataWarning> {
    warnings.into_iter().map(GamedataWarning::from).collect()
}

/// True for operations that only read a table and do not record its identity.
///
/// Those run against a repaired temporary copy when the stored `CODE` length is
/// short. Planning, validation, fingerprinting and apply operations use the
/// file itself, so a plan can never be bound to bytes other than the table's.
pub fn tolerates_code_length_residual(op: &NativeOp) -> bool {
    matches!(
        op,
        NativeOp::Compatibility(_)
            | NativeOp::ScriptSources { .. }
            | NativeOp::FindItems(_)
            | NativeOp::GetItem { .. }
            | NativeOp::ObjectProperties { .. }
            | NativeOp::ControlPoints { .. }
            | NativeOp::InspectPrimitiveMesh(_)
            | NativeOp::AuditMeshes(_)
            | NativeOp::Consistency(_)
            | NativeOp::MeshOptimizationPreview(_)
            | NativeOp::PerformanceAudit(_)
            | NativeOp::CabinetAudit(_)
            | NativeOp::AssetAudit
            | NativeOp::LightingAnalysis
            | NativeOp::PhysicsAnalysis
            | NativeOp::TimerAudit(_)
            | NativeOp::PrimitiveObjPage(_)
            | NativeOp::EditableFields { .. }
            | NativeOp::StructuredAudit(_)
            | NativeOp::Collections { .. }
            | NativeOp::Members { .. }
            | NativeOp::Images(_)
            | NativeOp::Sounds(_)
            | NativeOp::Materials(_)
            | NativeOp::PhysicsMaterials(_)
            | NativeOp::Settings
            | NativeOp::Graph(_)
            | NativeOp::UnifiedGraph(_)
            | NativeOp::ScriptReferences(_)
            | NativeOp::Reverse(_)
            | NativeOp::Missing(_)
            | NativeOp::Procedures(_)
            | NativeOp::Events(_)
            | NativeOp::Dependencies { .. }
            | NativeOp::ConversionAudit { .. }
            | NativeOp::ScriptChunk { .. }
            | NativeOp::ExportScript { .. }
            | NativeOp::InspectReplacement
            | NativeOp::InspectMesh
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Context, Result};
    use std::path::{Path, PathBuf};

    const SCRIPT: &str = "Option Explicit\r\nDim Controller\r\nSet Controller = CreateObject(\"VPMU.Controller\")\r\n";

    /// Rewrites the `CODE` length field of a generated table. `delta` is added
    /// to the stored length: -1 leaves the last script byte after the string,
    /// which is the anomaly Visual Pinball still opens.
    fn rewrite_code_length(path: &Path, delta: i64) -> Result<()> {
        let mut compound = cfb::open_rw(path)?;
        let mut stream = compound.open_stream("GameStg/GameData")?;
        let mut data = Vec::new();
        std::io::Read::read_to_end(&mut stream, &mut data)?;
        let mut offset = 0usize;
        let mut patched = false;
        while offset + 8 <= data.len() {
            let size = u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap()) as usize;
            if &data[offset + 4..offset + 8] == b"CODE" {
                let start = offset + 8;
                let declared = u32::from_le_bytes(data[start..start + 4].try_into().unwrap());
                let updated = (declared as i64 + delta) as u32;
                data[start..start + 4].copy_from_slice(&updated.to_le_bytes());
                patched = true;
                break;
            }
            offset += 4 + size;
        }
        anyhow::ensure!(patched, "generated table has no CODE record");
        std::io::Seek::seek(&mut stream, std::io::SeekFrom::Start(0))?;
        std::io::Write::write_all(&mut stream, &data)?;
        std::io::Write::flush(&mut stream)?;
        drop(stream);
        compound.flush()?;
        Ok(())
    }

    fn table(name: &str, delta: i64) -> Result<PathBuf> {
        let dir = tempfile::tempdir()?;
        let path = dir.keep().join(name);
        vpin::vpx::new_minimal_vpx(&path).context("minimal table")?;
        let mut vpx = vpin::vpx::read(&path)?;
        vpx.set_script(SCRIPT.to_owned());
        vpin::vpx::write(&path, &vpx)?;
        if delta != 0 {
            rewrite_code_length(&path, delta)?;
        }
        Ok(path)
    }

    #[test]
    fn a_short_code_length_is_repaired_without_losing_script_bytes() -> Result<()> {
        let path = table("Anomaly.vpx", -1)?;
        let (script, warnings) = read_script(&path)?;
        assert_eq!(script, SCRIPT);
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].code, "gamedata.code-length-residual");
        assert_eq!(warnings[0].residual, 1);
        Ok(())
    }

    #[test]
    fn a_canonical_table_reports_no_warning() -> Result<()> {
        let path = table("Canonical.vpx", 0)?;
        let (script, warnings) = read_script(&path)?;
        assert_eq!(script, SCRIPT);
        assert!(warnings.is_empty());
        Ok(())
    }

    #[test]
    fn a_truncated_string_still_fails() -> Result<()> {
        let path = table("Truncated.vpx", 99)?;
        assert!(read_script(&path).is_err());
        Ok(())
    }

    #[test]
    fn verify_reports_a_valid_mac_for_the_repaired_script() -> Result<()> {
        let path = table("Anomaly.vpx", -1)?;
        let verification = vpxtool::gamedata_resilience::verify_mac(&path);
        assert!(verification.error.is_none(), "{:?}", verification.error);
        assert!(
            verification.valid,
            "mac should match with the residual counted"
        );
        assert_eq!(
            verification.basis,
            vpxtool::gamedata_resilience::MacBasis::ResidualIncluded
        );
        assert_eq!(verification.warnings.len(), 1);
        Ok(())
    }

    #[test]
    fn the_script_page_carries_the_warning() -> Result<()> {
        let path = table("Anomaly.vpx", -1)?;
        let page = crate::native::script(&path, 1, 10, None)?;
        assert_eq!(page.warnings.len(), 1);
        assert_eq!(page.warnings[0].code, "gamedata.code-length-residual");
        assert_eq!(page.total_lines, SCRIPT.lines().count());
        let summary = crate::native::summary(&path)?;
        assert_eq!(summary.warnings.len(), 1);
        assert_eq!(summary.script_bytes, SCRIPT.len());
        Ok(())
    }

    #[test]
    fn a_readable_copy_keeps_the_source_untouched() -> Result<()> {
        let path = table("Anomaly.vpx", -1)?;
        let before = std::fs::read(&path)?;
        let readable = readable_table(&path)?;
        assert!(readable.repaired());
        assert_ne!(readable.path(), path);
        assert_eq!(std::fs::read(&path)?, before);
        let mut table = vpin::vpx::open(readable.path())?;
        assert_eq!(table.read_gamedata()?.code.string, SCRIPT);
        let after = std::fs::read(readable.path())?;
        drop(readable);
        assert!(!after.is_empty());
        Ok(())
    }
}
