//! Adapt VPin's public audit findings, including its opt-in AST script checks.
//! These are diagnostics from a pinned upstream implementation, not runtime tests.
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::Path;
use vpin::vpx::{
    self,
    audit::{Finding, Severity as UpstreamSeverity},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Info,
    Suggestion,
    Warning,
    Error,
    Unknown,
}

impl From<UpstreamSeverity> for Severity {
    fn from(value: UpstreamSeverity) -> Self {
        match value {
            UpstreamSeverity::Info => Self::Info,
            UpstreamSeverity::Suggestion => Self::Suggestion,
            UpstreamSeverity::Warning => Self::Warning,
            UpstreamSeverity::Error => Self::Error,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    #[default]
    All,
    /// Select only known findings from the pinned upstream AST script checks.
    AstScript,
}

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AuditQuery {
    pub scope: Option<Scope>,
    pub severity: Option<Severity>,
    /// Exact upstream kebab-case diagnostic code.
    pub code: Option<String>,
    /// Zero-based index into the entire upstream finding list.
    pub start_index: Option<usize>,
    /// Maximum matching entries (1–100, default 50).
    pub limit: Option<usize>,
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct Counts {
    pub info: usize,
    pub suggestion: usize,
    pub warning: usize,
    pub error: usize,
    pub unknown: usize,
}

impl Counts {
    fn add(&mut self, severity: Severity) {
        match severity {
            Severity::Info => self.info += 1,
            Severity::Suggestion => self.suggestion += 1,
            Severity::Warning => self.warning += 1,
            Severity::Error => self.error += 1,
            Severity::Unknown => self.unknown += 1,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Location {
    pub line: usize,
    pub column: Option<usize>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct AuditRow {
    pub index: usize,
    pub severity: Severity,
    pub code: String,
    pub message: String,
    pub item: Option<String>,
    pub location: Option<Location>,
    pub ast_script_check: bool,
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ScriptParseStatus {
    EmptyScript,
    ParserErrorReported,
    NoParserErrorReported,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct AuditPage {
    pub schema_version: u32,
    pub audit_engine: String,
    pub scope: Scope,
    /// The status of the upstream AST parse, not a runtime compilation result.
    pub script_parse_status: ScriptParseStatus,
    pub total_findings: usize,
    pub total_counts: Counts,
    pub matching_findings: usize,
    pub matching_counts: Counts,
    pub entries: Vec<AuditRow>,
    pub next_index: Option<usize>,
}

fn is_ast_code(code: &str) -> bool {
    matches!(
        code,
        "script-parse-error"
            | "missing-option-explicit"
            | "duplicate-procedure"
            | "unused-variables"
            | "unused-local-variables"
            | "execute-used"
            | "missing-pinmame-timer"
            | "missing-vpm-init"
            | "missing-pulse-timer"
            | "script-name-shadows-item"
            | "rnd-without-randomize"
            | "timer-without-handler"
            | "handlers-without-item"
            | "ball-id-assigned"
    )
}

fn validate(q: &AuditQuery) -> Result<()> {
    if !(1..=100).contains(&q.limit.unwrap_or(50)) {
        bail!("limit must be 1–100");
    }
    if let Some(code) = &q.code {
        if code.is_empty()
            || code.len() > 128
            || !code
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            bail!("code must be a nonempty lowercase kebab-case diagnostic identifier");
        }
    }
    Ok(())
}

fn bounded(s: &str, limit: usize, truncated: &mut bool) -> String {
    let mut end = s.len().min(limit);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    *truncated |= end < s.len();
    s[..end].to_owned()
}

fn page(findings: &[Finding], empty_script: bool, q: &AuditQuery) -> Result<AuditPage> {
    validate(q)?;
    let scope = q.scope.unwrap_or_default();
    let parse_status = if empty_script {
        ScriptParseStatus::EmptyScript
    } else if findings.iter().any(|f| f.code() == "script-parse-error") {
        ScriptParseStatus::ParserErrorReported
    } else {
        ScriptParseStatus::NoParserErrorReported
    };
    let mut result = AuditPage {
        schema_version: 1,
        audit_engine: "vpin-0.42.0+script-audit".into(),
        scope,
        script_parse_status: parse_status,
        total_findings: findings.len(),
        total_counts: Counts::default(),
        matching_findings: 0,
        matching_counts: Counts::default(),
        entries: Vec::new(),
        next_index: None,
    };
    for (index, f) in findings.iter().enumerate() {
        let severity = Severity::from(f.severity());
        result.total_counts.add(severity);
        let ast = is_ast_code(f.code());
        if (scope == Scope::AstScript && !ast)
            || q.severity.is_some_and(|s| s != severity)
            || q.code.as_deref().is_some_and(|s| s != f.code())
        {
            continue;
        }
        result.matching_findings += 1;
        result.matching_counts.add(severity);
        if index < q.start_index.unwrap_or(0) {
            continue;
        }
        if result.entries.len() >= q.limit.unwrap_or(50) {
            if result.next_index.is_none() {
                result.next_index = Some(index);
            }
            continue;
        }
        let mut truncated = false;
        let message = bounded(f.message(), 1024, &mut truncated);
        let item = f.item().map(|s| bounded(s, 256, &mut truncated));
        result.entries.push(AuditRow {
            index,
            severity,
            code: f.code().into(),
            message,
            item,
            location: f.location().map(|l| Location {
                line: l.line,
                column: l.column,
            }),
            ast_script_check: ast,
            truncated,
        });
    }
    Ok(result)
}

pub fn audit(path: &Path, q: &AuditQuery) -> Result<AuditPage> {
    validate(q)?;
    // The upstream API audits a complete table, even when only script results are requested.
    let table = vpx::read(path).context("Cannot read VPX for structured audit")?;
    let script = &table.gamedata.code.string;
    if script.len() > 8 * 1024 * 1024 {
        bail!("Decoded script exceeds 8 MiB analysis limit");
    }
    let empty_script = script.trim().is_empty();
    page(&vpx::audit::audit(&table), empty_script, q)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ast_findings_filter_and_preserve_original_file() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("audit.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        table.set_script("Sub Alpha()\r\nEnd Sub\r\nSub Alpha()\r\nEnd Sub\r\n".into());
        vpx::write(&path, &table)?;
        let before = std::fs::read(&path)?;
        let q = AuditQuery {
            scope: Some(Scope::AstScript),
            limit: Some(1),
            ..Default::default()
        };
        let p = audit(&path, &q)?;
        assert_eq!(
            p.script_parse_status,
            ScriptParseStatus::NoParserErrorReported
        );
        assert!(p.matching_findings >= 2);
        assert!(p.total_findings >= p.matching_findings);
        assert!(p.next_index.is_some());
        assert_eq!(p.entries.len(), 1);
        assert!(p.entries[0].ast_script_check);
        let q = AuditQuery {
            scope: Some(Scope::AstScript),
            code: Some("duplicate-procedure".into()),
            ..Default::default()
        };
        let p = audit(&path, &q)?;
        assert_eq!(p.matching_findings, 1);
        assert_eq!(p.entries[0].location.as_ref().unwrap().line, 3);
        assert_eq!(before, std::fs::read(&path)?);
        Ok(())
    }

    #[test]
    fn parse_failure_is_diagnostic_not_clean_audit() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("syntax.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        table.set_script("Sub (\r\n".into());
        vpx::write(&path, &table)?;
        let p = audit(
            &path,
            &AuditQuery {
                scope: Some(Scope::AstScript),
                ..Default::default()
            },
        )?;
        assert_eq!(
            p.script_parse_status,
            ScriptParseStatus::ParserErrorReported
        );
        assert!(p.entries.iter().any(|r| r.code == "script-parse-error"));
        Ok(())
    }

    #[test]
    fn rejects_invalid_filters_and_bounds_unicode() {
        assert!(
            validate(&AuditQuery {
                limit: Some(101),
                ..Default::default()
            })
            .is_err()
        );
        assert!(
            validate(&AuditQuery {
                code: Some("Bad Code".into()),
                ..Default::default()
            })
            .is_err()
        );
        let mut truncated = false;
        assert_eq!(bounded("aé", 2, &mut truncated), "a");
        assert!(truncated);
    }
}
