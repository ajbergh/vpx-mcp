//! Structured MCP results for table verification and table info (WW-09), plus
//! the bounded script-lint summary surfaced automatically by WW-11.
//!
//! The raw embedded-CLI reports remain available through the CLI, while MCP
//! callers get typed fields consistent with `vpx_get_rom_name`,
//! `vpx_describe_controller` and `vpx_table_summary`.
use crate::change_plan::{self, Fingerprint};
use crate::gamedata_resilience::GamedataWarning;
use crate::native::Summary;
use crate::script_dialect::{self, ScriptDialect};
use crate::sidecar_script::{self, SidecarScript};
use anyhow::{Context, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Maximum number of script-lint findings included in a structured report.
pub const MAX_LINT_FINDINGS: usize = 50;
const MAX_LINT_MESSAGE_CHARS: usize = 240;
const MAX_LINT_NOTE_CHARS: usize = 400;
const MAX_LINT_RULE_IDS: usize = 8;
const MAX_LINT_PATH_CHARS: usize = 120;

/// One bounded script-lint finding summary.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct LintFindingSummary {
    pub rule: String,
    pub severity: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<usize>,
    pub message: String,
}

/// Finding counts copied from the script-dialect lint summary.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct LintSeveritySummary {
    pub warning: usize,
    pub info: usize,
    pub other: usize,
    pub total: usize,
}

/// Bounded script-lint summary attached to verify and script-apply reports.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ScriptLintSummary {
    /// False when the table or script could not be linted; never fails verify
    /// or replacement, and never changes MAC validity.
    pub available: bool,
    /// Total findings after exclusions/overrides, before the list bound.
    pub findings_count: usize,
    pub summary: LintSeveritySummary,
    /// At most [`MAX_LINT_FINDINGS`] findings, in lint order.
    pub findings: Vec<LintFindingSummary>,
    pub findings_truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

const MAX_GEOMETRY_FINDINGS: usize = 50;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct GeometryFindingSummary {
    pub code: String,
    pub severity: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub related_objects: Vec<String>,
    pub message: String,
    pub fix: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GeometryPreflightSummary {
    pub available: bool,
    pub status: String,
    pub ball_size: Option<f64>,
    pub findings_count: usize,
    pub findings_truncated: bool,
    pub findings: Vec<GeometryFindingSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

fn geometry_summary(path: &Path) -> GeometryPreflightSummary {
    match crate::geometry_preflight::validate_vpx(path) {
        Ok(report) => {
            let mut findings: Vec<GeometryFindingSummary> = report
                .findings
                .into_iter()
                .take(MAX_GEOMETRY_FINDINGS)
                .map(|finding| GeometryFindingSummary {
                    code: finding.code,
                    severity: finding.severity,
                    file: finding.file,
                    object: finding.object,
                    related_objects: finding.related_objects,
                    message: finding.message,
                    fix: finding.fix,
                })
                .collect();
            let truncated = report.counts.findings > findings.len();
            if findings.len() > MAX_GEOMETRY_FINDINGS {
                findings.truncate(MAX_GEOMETRY_FINDINGS);
            }
            GeometryPreflightSummary {
                available: true,
                status: report.status.to_string(),
                ball_size: Some(report.ball_size),
                findings_count: report.counts.findings,
                findings_truncated: truncated || report.counts.findings_truncated > 0,
                findings,
                note: Some(
                    "static geometry analysis only; not a physics simulation and not gameplay certification"
                        .to_string(),
                ),
            }
        }
        Err(error) => GeometryPreflightSummary {
            available: false,
            status: "unavailable".to_string(),
            ball_size: None,
            findings_count: 0,
            findings_truncated: false,
            findings: Vec::new(),
            note: Some(format!("geometry preflight could not run: {error:#}")),
        },
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct VerifyReport {
    pub schema_version: u32,
    pub path: String,
    /// Lowercase SHA-256 of the complete file, when readable.
    pub file_sha256: Option<String>,
    pub file_bytes: Option<u64>,
    /// `valid`, `invalid` or `unreadable` for the MAC check.
    pub valid: bool,
    /// `valid`, `absent`, `invalid` or `unreadable`.
    pub mac_state: String,
    /// Stored MAC as lowercase hex, when present.
    pub mac: Option<String>,
    /// MAC the content signs to, when computable.
    pub computed_mac: Option<String>,
    /// How the stored MAC was compared: `as-stored`,
    /// `code-length-residual-included`, `code-length-residual-removed` or
    /// `unavailable`.
    pub mac_basis: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<GamedataWarning>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidecar_script: Option<SidecarScript>,
    /// Bounded lexical script-lint summary; never affects valid/MAC fields.
    #[serde(default)]
    pub script_lint: ScriptLintSummary,
    /// Bounded static geometry/spatial preflight summary (WF-02); never affects valid/MAC fields.
    #[serde(default)]
    pub geometry_preflight: GeometryPreflightSummary,
    /// Always false: structure and MAC are not runtime compatibility.
    pub runtime_tested: bool,
}

/// Flattened summary fields without the nested Summary `schema_version`
/// (the outer report owns that field; flattening two identical keys breaks
/// typed deserialization in the worker).
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct TableSummary {
    pub format_version: String,
    pub format_version_number: u32,
    pub format_version_supported: bool,
    pub table_name: Option<String>,
    pub author_name: Option<String>,
    pub table_version: Option<String>,
    pub metadata_truncated: bool,
    pub stored_game_items: u32,
    pub stored_images: u32,
    pub stored_sounds: u32,
    pub stored_collections: u32,
    pub stored_fonts: u32,
    pub editor_locked: bool,
    pub script_bytes: usize,
    pub script_lines: usize,
    #[serde(default)]
    pub warnings: Vec<GamedataWarning>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidecar_script: Option<SidecarScript>,
}

impl From<Summary> for TableSummary {
    fn from(summary: Summary) -> Self {
        Self {
            format_version: summary.format_version,
            format_version_number: summary.format_version_number,
            format_version_supported: summary.format_version_supported,
            table_name: summary.table_name,
            author_name: summary.author_name,
            table_version: summary.table_version,
            metadata_truncated: summary.metadata_truncated,
            stored_game_items: summary.stored_game_items,
            stored_images: summary.stored_images,
            stored_sounds: summary.stored_sounds,
            stored_collections: summary.stored_collections,
            stored_fonts: summary.stored_fonts,
            editor_locked: summary.editor_locked,
            script_bytes: summary.script_bytes,
            script_lines: summary.script_lines,
            warnings: summary.warnings,
            sidecar_script: summary.sidecar_script,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct TableInfoReport {
    pub schema_version: u32,
    /// Relative display path as supplied by the caller, not a temporary path.
    pub path: String,
    pub fingerprint: Fingerprint,
    #[serde(flatten)]
    pub summary: TableSummary,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn bounded_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max.saturating_sub(3)).collect();
    out.push_str("...");
    out
}

/// Converts a script-dialect report into the bounded summary shape.
pub fn summarize_lint(dialect: &ScriptDialect) -> ScriptLintSummary {
    let findings: Vec<LintFindingSummary> = dialect
        .findings
        .iter()
        .take(MAX_LINT_FINDINGS)
        .map(|finding| LintFindingSummary {
            rule: finding.rule.clone(),
            severity: finding.severity.clone(),
            line: finding.line,
            column: finding.column,
            message: bounded_chars(&finding.message, MAX_LINT_MESSAGE_CHARS),
        })
        .collect();
    ScriptLintSummary {
        available: true,
        findings_count: dialect.summary.total,
        summary: LintSeveritySummary {
            warning: dialect.summary.warning,
            info: dialect.summary.info,
            other: dialect.summary.other,
            total: dialect.summary.total,
        },
        findings_truncated: dialect.findings.len() > MAX_LINT_FINDINGS,
        findings,
        note: None,
    }
}

/// A bounded unavailable summary; lint failure never fails the caller.
pub fn lint_unavailable(error: impl std::fmt::Display) -> ScriptLintSummary {
    ScriptLintSummary {
        available: false,
        findings_count: 0,
        summary: LintSeveritySummary::default(),
        findings: Vec::new(),
        findings_truncated: false,
        note: Some(bounded_chars(
            &format!("Script lint unavailable: {error}"),
            MAX_LINT_NOTE_CHARS,
        )),
    }
}

/// Lints the table's embedded script, converting any failure to
/// `available: false` with a bounded note.
pub fn script_lint_summary(path: &Path) -> ScriptLintSummary {
    match script_dialect::audit(path) {
        Ok(dialect) => summarize_lint(&dialect),
        Err(error) => lint_unavailable(error),
    }
}

/// Lints a supplied script text in the table's context, converting any failure
/// to `available: false` with a bounded note.
pub fn script_lint_summary_for_script(table: &Path, script: &str) -> ScriptLintSummary {
    match script_dialect::audit_script_with(table, script, &script_dialect::LintOptions::default())
    {
        Ok(dialect) => summarize_lint(&dialect),
        Err(error) => lint_unavailable(error),
    }
}

/// A one-line, bounded stderr warning naming the rules when findings exist.
pub fn lint_warning_line(display_path: &str, summary: &ScriptLintSummary) -> Option<String> {
    if !summary.available || summary.findings_count == 0 {
        return None;
    }
    let mut rules: Vec<(String, usize)> = Vec::new();
    for finding in &summary.findings {
        if let Some((_, count)) = rules.iter_mut().find(|(rule, _)| *rule == finding.rule) {
            *count += 1;
        } else if rules.len() < MAX_LINT_RULE_IDS {
            rules.push((finding.rule.clone(), 1));
        }
    }
    let listed_count: usize = rules.iter().map(|(_, count)| *count).sum();
    let mut listed = rules
        .iter()
        .map(|(rule, count)| {
            if *count > 1 {
                format!("{rule} x{count}")
            } else {
                rule.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    if summary.findings_truncated || listed_count < summary.findings_count {
        listed.push_str(", ...");
    }
    if listed.is_empty() {
        listed.push_str("details unavailable");
    }
    let path = bounded_chars(display_path, MAX_LINT_PATH_CHARS);
    let location =
        summary
            .findings
            .iter()
            .find_map(|finding| match (finding.line, finding.column) {
                (Some(line), Some(column)) => {
                    Some(format!(" (first at line {line}, column {column})"))
                }
                (Some(line), None) => Some(format!(" (first at line {line})")),
                _ => None,
            });
    Some(format!(
        "VPX_SCRIPT_LINT_WARNING: {} script lint finding(s) in {} ({} warning, {} info, {} other): {}{}; run `vpx-mcp --script-lint <table>` for findings and fixes.",
        summary.findings_count,
        path,
        summary.summary.warning,
        summary.summary.info,
        summary.summary.other,
        listed,
        location.unwrap_or_default()
    ))
}

/// Runs the structure/MAC verification and returns typed fields.
pub fn verify(path: &Path, display_path: &str) -> Result<VerifyReport> {
    let metadata = std::fs::metadata(path).ok();
    let file_bytes = metadata.as_ref().map(|meta| meta.len());
    let file_sha256 = change_plan::fingerprint(path).ok().map(|fp| fp.sha256);
    let verification = vpxtool::gamedata_resilience::verify_mac(path);
    let mac_state = if verification.error.is_some() {
        "unreadable"
    } else if verification.stored.is_none() {
        "absent"
    } else if verification.valid {
        "valid"
    } else {
        "invalid"
    };
    let script_lint = script_lint_summary(path);
    let geometry_preflight = geometry_summary(path);
    Ok(VerifyReport {
        schema_version: 1,
        path: display_path.to_string(),
        file_sha256,
        file_bytes,
        valid: verification.valid,
        mac_state: mac_state.to_string(),
        mac: verification.stored.as_deref().map(hex),
        computed_mac: verification.computed.as_deref().map(hex),
        mac_basis: verification.basis.as_str().to_string(),
        error: verification.error,
        warnings: crate::gamedata_resilience::warnings(verification.warnings),
        sidecar_script: sidecar_script::find(path),
        script_lint,
        geometry_preflight,
        runtime_tested: false,
    })
}

/// Returns structured table identity and metadata.
pub fn info(path: &Path, display_path: &str) -> Result<TableInfoReport> {
    let fingerprint = change_plan::fingerprint(path).context("Cannot fingerprint table")?;
    let summary = crate::native::summary(path).context("Cannot read table metadata")?;
    Ok(TableInfoReport {
        schema_version: 1,
        path: display_path.to_string(),
        fingerprint,
        summary: TableSummary::from(summary),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn fixture(name: &str) -> Result<PathBuf> {
        let dir = tempfile::tempdir()?;
        let path = dir.keep().join(name);
        vpin::vpx::new_minimal_vpx(&path)?;
        let mut vpx = vpin::vpx::read(&path)?;
        vpx.set_script("Option Explicit\r\nSub Main()\r\nEnd Sub\r\n".to_string());
        vpin::vpx::write(&path, &vpx)?;
        Ok(path)
    }

    #[test]
    fn verify_and_info_return_structured_fields() -> Result<()> {
        let path = fixture("Structured.vpx")?;
        let verify_report = verify(&path, "Structured.vpx")?;
        assert_eq!(verify_report.schema_version, 1);
        assert_eq!(verify_report.path, "Structured.vpx");
        assert!(verify_report.valid, "{verify_report:?}");
        assert_eq!(verify_report.mac_state, "valid");
        assert!(verify_report.mac.is_some() && verify_report.computed_mac.is_some());
        assert!(verify_report.sidecar_script.is_none());
        assert!(!verify_report.runtime_tested);
        assert!(verify_report.file_sha256.is_some());
        assert!(verify_report.script_lint.available, "{verify_report:?}");

        let info_report = info(&path, "Structured.vpx")?;
        assert_eq!(info_report.schema_version, 1);
        assert_eq!(info_report.path, "Structured.vpx");
        assert_eq!(info_report.summary.format_version_number, 1072);
        assert_eq!(info_report.summary.script_lines, 3);
        assert_eq!(
            info_report.fingerprint.sha256,
            verify_report.file_sha256.unwrap_or_default()
        );

        let sidecar = path.with_extension("vbs");
        std::fs::write(&sidecar, b"Option Explicit\r\n")?;
        let verify_report = verify(&path, "Structured.vpx")?;
        assert!(verify_report.sidecar_script.is_some());
        let info_report = info(&path, "Structured.vpx")?;
        assert!(info_report.summary.sidecar_script.is_some());
        Ok(())
    }

    #[test]
    fn unreadable_table_returns_unreadable_fields() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("Broken.vpx");
        std::fs::write(&path, b"not a table")?;
        let report = verify(&path, "Broken.vpx")?;
        assert!(!report.valid);
        assert_eq!(report.mac_state, "unreadable");
        assert!(report.error.is_some());
        assert!(!report.script_lint.available, "{report:?}");
        assert!(report.script_lint.note.is_some());
        assert!(info(&path, "Broken.vpx").is_err());
        Ok(())
    }

    #[test]
    fn lint_summary_is_bounded_and_names_rules() -> Result<()> {
        let path = fixture("Lint.vpx")?;
        let script = "Option Explicit\r\nSub Main()\r\n  If X Then Foo Else Bar\r\nEnd Sub\r\n";
        let summary = script_lint_summary_for_script(&path, script);
        assert!(summary.available, "{summary:?}");
        assert!(summary.findings_count >= 1);
        assert!(
            summary
                .findings
                .iter()
                .any(|finding| finding.rule == "dialect.then-bare-else"),
            "{summary:?}"
        );
        assert!(summary.findings.len() <= MAX_LINT_FINDINGS);
        let line = lint_warning_line("Lint.vpx", &summary).expect("warning line");
        assert!(line.starts_with("VPX_SCRIPT_LINT_WARNING"), "{line}");
        assert!(line.contains("dialect.then-bare-else"), "{line}");
        assert!(line.contains("--script-lint"), "{line}");
        Ok(())
    }
}
