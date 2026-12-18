use crate::{
    backend::{Backend, Operation},
    source_write,
    tool_profiles::ToolProfiles,
    workspace::Workspace,
};
use anyhow::Result;
use serde::Serialize;
use std::{env, fs, path::PathBuf};

#[derive(Serialize)]
struct Diagnostic {
    schema_version: u32,
    ready_for_server: bool,
    source_writes_ready: bool,
    checks: Vec<Check>,
}

#[derive(Serialize)]
struct Check {
    name: &'static str,
    status: &'static str,
    code: &'static str,
    recoverable: bool,
    next_action: &'static str,
    version: Option<String>,
}

impl Check {
    fn new(
        name: &'static str,
        status: &'static str,
        code: &'static str,
        recoverable: bool,
        next_action: &'static str,
        version: Option<String>,
    ) -> Self {
        Self {
            name,
            status,
            code,
            recoverable,
            next_action,
            version,
        }
    }

    fn passed(name: &'static str, version: Option<String>) -> Self {
        Self::new(name, "ok", "OK", false, "No action required.", version)
    }

    fn failed(name: &'static str, code: &'static str, next_action: &'static str) -> Self {
        Self::new(name, "failed", code, true, next_action, None)
    }

    fn warning(name: &'static str, code: &'static str, next_action: &'static str) -> Self {
        Self::new(name, "warning", code, true, next_action, None)
    }
}

pub async fn cli() -> Result<()> {
    let mut checks = Vec::new();

    let root = match env::var_os("VPX_TABLES_ROOT") {
        None => {
            checks.push(Check::failed(
                "VPX_TABLES_ROOT",
                "TABLE_ROOT_UNSET",
                "Set VPX_TABLES_ROOT to an existing readable directory.",
            ));
            None
        }
        Some(value) => {
            let path = PathBuf::from(value);
            match Workspace::new(&path) {
                Err(_) => {
                    checks.push(Check::failed(
                        "VPX_TABLES_ROOT",
                        "TABLE_ROOT_UNAVAILABLE",
                        "Check that VPX_TABLES_ROOT names an accessible directory.",
                    ));
                    None
                }
                Ok(_) => match dunce::canonicalize(&path).and_then(|path| {
                    fs::read_dir(&path)?;
                    Ok(path)
                }) {
                    Ok(path) => {
                        checks.push(Check::passed("VPX_TABLES_ROOT", None));
                        Some(path)
                    }
                    Err(_) => {
                        checks.push(Check::failed(
                            "VPX_TABLES_ROOT",
                            "TABLE_ROOT_UNREADABLE",
                            "Check directory permissions and retry.",
                        ));
                        None
                    }
                },
            }
        }
    };

    if ToolProfiles::from_env().is_ok() {
        checks.push(Check::passed("VPX_TOOL_PROFILES", None));
    } else {
        checks.push(Check::failed(
            "VPX_TOOL_PROFILES",
            "TOOL_PROFILE_INVALID",
            "Use a supported comma-separated profile list or remove VPX_TOOL_PROFILES.",
        ));
    }

    match env::var_os("VPXTOOL_PATH") {
        None => checks.push(Check::failed(
            "VPXTOOL_PATH",
            "VPXTOOL_PATH_UNSET",
            "Set VPXTOOL_PATH to the trusted VPXTool executable.",
        )),
        Some(value) => match Backend::new(&PathBuf::from(value)) {
            Err(_) => checks.push(Check::failed(
                "VPXTOOL_PATH",
                "VPXTOOL_INVALID",
                "Check that VPXTOOL_PATH is an absolute path to an accessible native executable.",
            )),
            Ok(backend) => match backend.run(Operation::Version, &[]).await {
                Ok(report) if report.exit_success => match extract_version(&report.stdout) {
                    Some(version) => checks.push(Check::passed("VPXTOOL_PATH", Some(version))),
                    None => checks.push(Check::warning(
                        "VPXTOOL_PATH",
                        "VPXTOOL_VERSION_UNRECOGNIZED",
                        "Verify the VPXTool version command output and compatibility.",
                    )),
                },
                _ => checks.push(Check::failed(
                    "VPXTOOL_PATH",
                    "VPXTOOL_VERSION_FAILED",
                    "Verify the configured VPXTool executable and its version command.",
                )),
            },
        },
    }

    let source_writes_ready = if !source_write::enabled() {
        checks.push(Check::new(
            "source_writes",
            "disabled",
            "SOURCE_WRITES_DISABLED",
            false,
            "No action required; source writes are disabled by default.",
            None,
        ));
        false
    } else if let Some(root) = root.as_deref() {
        let capabilities = source_write::capabilities(root);
        if capabilities.source_writes_enabled {
            checks.push(Check::passed("VPX_OUTPUT_ROOT", None));
            true
        } else {
            checks.push(Check::new(
                "VPX_OUTPUT_ROOT",
                "unavailable",
                "BACKUP_ROOT_INVALID",
                true,
                "Set VPX_OUTPUT_ROOT to a separate accessible backup directory.",
                None,
            ));
            false
        }
    } else {
        checks.push(Check::warning(
            "VPX_OUTPUT_ROOT",
            "TABLE_ROOT_REQUIRED_FOR_WRITES",
            "Restore an accessible VPX_TABLES_ROOT before enabling source writes.",
        ));
        false
    };

    let ready_for_server = checks.iter().all(|check| {
        !matches!(
            check.name,
            "VPX_TABLES_ROOT" | "VPX_TOOL_PROFILES" | "VPXTOOL_PATH"
        ) || check.status == "ok"
            || (check.name == "VPXTOOL_PATH" && check.status == "warning")
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&Diagnostic {
            schema_version: 1,
            ready_for_server,
            source_writes_ready,
            checks,
        })?
    );
    Ok(())
}

pub(crate) fn extract_version(output: &str) -> Option<String> {
    for raw in output.split_whitespace() {
        let token = raw
            .strip_prefix("git:")
            .unwrap_or(raw)
            .trim_matches(|ch: char| !ch.is_ascii_alphanumeric() && !".+-".contains(ch));
        let token = token.strip_prefix('v').unwrap_or(token);
        let numeric = token.split(['-', '+']).next().unwrap_or_default();
        let parts: Vec<_> = numeric.split('.').collect();
        if (2..=4).contains(&parts.len())
            && parts
                .iter()
                .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
        {
            return Some(token.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_output_returns_only_a_version_token() {
        assert_eq!(
            extract_version(r"C:\Tools\vpxtool.exe version v0.40.6"),
            Some("0.40.6".into())
        );
        assert_eq!(
            extract_version("vpxtool 0.40.6-beta.1"),
            Some("0.40.6-beta.1".into())
        );
        assert_eq!(
            extract_version("vpxtool git:v0.40.6"),
            Some("0.40.6".into())
        );
        assert_eq!(extract_version("version unavailable"), None);
    }
}
