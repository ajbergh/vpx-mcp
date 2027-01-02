use crate::{
    backend::{Backend, Operation},
    conversion_environment::{ConversionEnvironment, probe},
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
    /// The first check that blocks server startup and its remedy, when the
    /// server is not ready.
    first_failing_check: Option<FailingCheck>,
    /// Present when the server is not ready, pointing a plain shell at the
    /// embedded VPXTool commands that need no VPX_TABLES_ROOT.
    plain_shell_hint: Option<&'static str>,
    /// Whether large-script replacement planning has VPX_ASSETS_ROOT and
    /// VPX_OUTPUT_ROOT configured as existing disjoint directories.
    large_script_replacement: source_write::LargeScriptReplacement,
    /// What a conversion session needs to find by hand; read-only, no paths of
    /// table content.
    conversion_environment: ConversionEnvironment,
    /// Configured/unset VPX_* roots with absolute paths redacted.
    environment: source_write::EnvironmentReport,
    /// Discovered project config and effective roots (paths redacted by default).
    project_config: crate::project_config::ProjectConfigReport,
}

#[derive(Serialize)]
struct FailingCheck {
    name: &'static str,
    code: &'static str,
    remedy: String,
}

const PLAIN_SHELL_HINT: &str = "The embedded VPXTool commands listed by --help (extractvbs, importvbs, verify, romname, ...) work in a plain shell without VPX_TABLES_ROOT. The MCP server can start with no VPX_* roots to report vpx_get_write_capabilities and run vpx_version or embedded commands, but rooted table tools and vpx-mcp's rooted --flags need VPX_TABLES_ROOT.";

#[derive(Serialize)]
struct Check {
    name: &'static str,
    status: &'static str,
    code: &'static str,
    recoverable: bool,
    next_action: String,
    version: Option<String>,
}

impl Check {
    fn new(
        name: &'static str,
        status: &'static str,
        code: &'static str,
        recoverable: bool,
        next_action: impl Into<String>,
        version: Option<String>,
    ) -> Self {
        Self {
            name,
            status,
            code,
            recoverable,
            next_action: next_action.into(),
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

pub async fn cli_options(deep: bool, show_paths: bool) -> Result<()> {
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

    match Backend::new() {
        Err(_) => checks.push(Check::failed(
            "VPXTOOL_EMBEDDED",
            "VPXTOOL_UNAVAILABLE",
            "Rebuild vpx-mcp with its embedded VPXTool backend.",
        )),
        Ok(backend) => match backend.run(Operation::Version, &[]).await {
            Ok(report) if report.exit_success => match extract_version(&report.stdout) {
                Some(version) => checks.push(Check::passed("VPXTOOL_EMBEDDED", Some(version))),
                None => checks.push(Check::warning(
                    "VPXTOOL_EMBEDDED",
                    "VPXTOOL_VERSION_UNRECOGNIZED",
                    "Verify the embedded VPXTool version output and compatibility.",
                )),
            },
            _ => checks.push(Check::failed(
                "VPXTOOL_EMBEDDED",
                "VPXTOOL_VERSION_FAILED",
                "Rebuild vpx-mcp and retry the embedded VPXTool version probe.",
            )),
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
        let capabilities = source_write::capabilities(Some(root));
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

    let large_script_replacement = source_write::large_script_replacement(root.as_deref());
    if large_script_replacement.ready {
        checks.push(Check::passed("large_script_replacement", None));
    } else {
        let code = if large_script_replacement
            .issue
            .as_deref()
            .is_some_and(|issue| issue.contains("VPX_ASSETS_ROOT"))
        {
            "LARGE_SCRIPT_ASSETS_ROOT_UNAVAILABLE"
        } else {
            "LARGE_SCRIPT_OUTPUT_ROOT_UNAVAILABLE"
        };
        checks.push(Check::new(
            "large_script_replacement",
            "warning",
            code,
            true,
            large_script_replacement.remedy.as_deref().unwrap_or(
                "Configure VPX_ASSETS_ROOT and VPX_OUTPUT_ROOT as disjoint existing directories.",
            ),
            None,
        ));
    }
    let first_failing_check = first_server_failing_check(&checks);
    let ready_for_server = first_failing_check.is_none();
    println!(
        "{}",
        serde_json::to_string_pretty(&Diagnostic {
            schema_version: 1,
            ready_for_server,
            source_writes_ready,
            checks,
            first_failing_check,
            plain_shell_hint: (!ready_for_server).then_some(PLAIN_SHELL_HINT),
            large_script_replacement,
            conversion_environment: probe(root.as_deref(), deep),
            environment: if show_paths {
                source_write::environment_report()
            } else {
                source_write::environment_report().redacted()
            },
            project_config: if show_paths {
                crate::project_config::report_current_dir()
            } else {
                crate::project_config::report_current_dir().redacted()
            },
        })?
    );
    Ok(())
}

/// One finding from `--doctor-table`.
#[derive(Serialize)]
struct TableFinding {
    severity: &'static str,
    code: &'static str,
    message: String,
    remedy: String,
}

#[derive(Serialize)]
struct Sidecars {
    ini: Option<String>,
    nix: Option<String>,
    directb2s: Option<String>,
    sidecar_script: Option<String>,
}

#[derive(Serialize)]
struct TableDoctorReport {
    schema_version: u32,
    table: String,
    readable: bool,
    fingerprint: Option<crate::change_plan::Fingerprint>,
    controller: Option<crate::controller_description::ControllerDescription>,
    sidecars: Sidecars,
    nvram: Option<serde_json::Value>,
    findings: Vec<TableFinding>,
    conversion_environment: ConversionEnvironment,
    runtime_tested: bool,
}

fn display_sidecar(path: &std::path::Path, show_paths: bool) -> String {
    if show_paths {
        path.display().to_string()
    } else {
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

fn sidecar_finding(
    severity: &'static str,
    code: &'static str,
    message: impl Into<String>,
    remedy: impl Into<String>,
) -> TableFinding {
    TableFinding {
        severity,
        code,
        message: message.into(),
        remedy: remedy.into(),
    }
}

/// Entry point for `--doctor-table <table.vpx> [--show-paths] [--json]`.
///
/// Read-only table-specific readiness: controller/ROM binding, sidecar
/// companions (`.ini`, `.nix`, `.directb2s`, `.vbs`), NVRAM presence, display
/// hints that can suppress a VPMU/Spike LCD, plus the shared conversion
/// environment. Returns 0 when readable (findings are reported), 2 invalid
/// input, 4 execution or output error.
pub fn table_cli(args: Vec<std::ffi::OsString>) -> u8 {
    let mut table = None;
    let mut show_paths = false;
    for value in args {
        let text = match value.into_string() {
            Ok(text) => text,
            Err(_) => {
                eprintln!("VPX_DOCTOR_TABLE_INVALID_INPUT: arguments must be Unicode");
                return 2;
            }
        };
        match text.as_str() {
            "--show-paths" => show_paths = true,
            "--json" => {}
            other if other.starts_with('-') => {
                eprintln!("VPX_DOCTOR_TABLE_INVALID_INPUT: unknown option {other}");
                return 2;
            }
            other => {
                if table.replace(PathBuf::from(other)).is_some() {
                    eprintln!("VPX_DOCTOR_TABLE_INVALID_INPUT: exactly one table path is accepted");
                    return 2;
                }
            }
        }
    }
    let Some(table_input) = table else {
        eprintln!("VPX_DOCTOR_TABLE_INVALID_INPUT: a table path is required");
        return 2;
    };
    let resolved = match crate::cli_path::resolve_table_file(&table_input) {
        Ok(path) => path,
        Err(error) => {
            eprintln!("VPX_DOCTOR_TABLE_INVALID_INPUT: {error:#}");
            return 2;
        }
    };
    let fingerprint = crate::change_plan::fingerprint(&resolved).ok();
    let controller = crate::controller_description::describe_table(&resolved).ok();
    let script = crate::gamedata_resilience::read_script(&resolved)
        .map(|(script, _)| script)
        .unwrap_or_default();
    let mut findings = Vec::new();
    let ini = resolved.with_extension("ini");
    let nix = resolved.with_extension("nix");
    let directb2s = resolved.with_extension("directb2s");
    let sidecar_script = crate::sidecar_script::find(&resolved);
    let sidecars = Sidecars {
        ini: ini.is_file().then(|| display_sidecar(&ini, show_paths)),
        nix: nix.is_file().then(|| display_sidecar(&nix, show_paths)),
        directb2s: directb2s
            .is_file()
            .then(|| display_sidecar(&directb2s, show_paths)),
        sidecar_script: sidecar_script
            .as_ref()
            .map(|sidecar| display_sidecar(std::path::Path::new(&sidecar.file), show_paths)),
    };
    if nix.is_file() == false {
        findings.push(sidecar_finding(
            "warning",
            "nix-sidecar-missing",
            format!(
                "no matching {}.nix display sidecar beside the table",
                resolved
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_default()
            ),
            "Copy or create the matching .nix sidecar next to this table basename when its controller/display needs one.",
        ));
    }
    if sidecar_script.is_some() {
        findings.push(sidecar_finding(
            "warning",
            "sidecar-script-present",
            "a <table>.vbs sidecar overrides the embedded table script in Visual Pinball",
            "Remove or import the sidecar before testing the embedded script.",
        ));
    }
    let lowered: String = script.to_ascii_lowercase();
    let hidden = lowered.contains("showdmdonly") && lowered.contains("hidden");
    let spike_system = controller.as_ref().is_some_and(|description| {
        matches!(
            description.system_hint.as_str(),
            "spike2" | "spike3" | "sam"
        )
    });
    if spike_system && hidden {
        findings.push(sidecar_finding(
            "warning",
            "display-mode-legacy-hidden",
            "the script contains ShowDMDOnly/Hidden settings that may suppress a Spike/VPMU LCD display",
            "When the controller/ROM drives an LCD/video display, set the display mode accordingly instead of hiding it.",
        ));
    }
    let player = std::env::var_os("VPX_PLAYER_EXE")
        .map(PathBuf::from)
        .filter(|path| path.is_file());
    let rom = controller
        .as_ref()
        .and_then(|description| description.rom.as_ref())
        .map(|rom| rom.name.clone());
    let nvram = match &rom {
        Some(rom) => crate::conversion_environment::resolve_nvram_file(rom, player.as_deref())
            .map(|(path, source)| {
                serde_json::json!({
                    "present": path.is_file(),
                    "file": display_sidecar(&path, show_paths),
                    "source": source,
                    "restore_hint": "Keep or restore the matching <rom>.nv NVRAM file under the player's PinMAME/VPMU nvram folder."
                })
            }),
        None => None,
    };
    if let Some(description) = &controller
        && let Some(rom) = &description.rom
        && description.controller != "none"
    {
        let players_root = player.as_ref().and_then(|path| path.parent());
        let mut found = false;
        if let Some(root) = players_root {
            for candidate in [
                root.join("roms").join("vpmu").join(&rom.name),
                root.join("roms").join(&rom.name),
                root.join("roms").join(format!("{}.zip", rom.name)),
            ] {
                if candidate.exists() {
                    found = true;
                    break;
                }
            }
        }
        if !found {
            findings.push(sidecar_finding(
                "info",
                "rom-not-verified",
                format!("ROM '{}' could not be located under the player's roms folder", rom.name),
                "Ensure the matching VPinMAME/VPMU ROM is installed (or set VPX_PLAYER_EXE so the roms folder can be checked).",
            ));
        }
    }
    let report = TableDoctorReport {
        schema_version: 1,
        table: table_input.to_string_lossy().into_owned(),
        readable: true,
        fingerprint,
        controller,
        sidecars,
        nvram,
        findings,
        conversion_environment: probe(None, false),
        runtime_tested: false,
    };
    match serde_json::to_string_pretty(&report) {
        Ok(text) => {
            println!("{text}");
            0
        }
        Err(error) => {
            eprintln!("VPX_DOCTOR_TABLE_OUTPUT_ERROR: {error}");
            4
        }
    }
}

fn server_blocking(check: &Check) -> bool {
    matches!(
        check.name,
        "VPX_TABLES_ROOT" | "VPX_TOOL_PROFILES" | "VPXTOOL_EMBEDDED"
    ) && check.status != "ok"
        && !(check.name == "VPXTOOL_EMBEDDED" && check.status == "warning")
}

fn first_server_failing_check(checks: &[Check]) -> Option<FailingCheck> {
    checks
        .iter()
        .find(|check| server_blocking(check))
        .map(|check| FailingCheck {
            name: check.name,
            code: check.code,
            remedy: check.next_action.clone(),
        })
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

    #[test]
    fn first_failing_check_names_the_remedy_and_ignores_optional_writes() {
        let checks = vec![
            Check::failed(
                "VPX_TABLES_ROOT",
                "TABLE_ROOT_UNSET",
                "Set VPX_TABLES_ROOT to an existing readable directory.",
            ),
            Check::passed("VPXTOOL_EMBEDDED", Some("0.40.6".into())),
            Check::warning(
                "VPX_OUTPUT_ROOT",
                "TABLE_ROOT_REQUIRED_FOR_WRITES",
                "Restore an accessible VPX_TABLES_ROOT before enabling source writes.",
            ),
        ];
        let failing = first_server_failing_check(&checks).expect("a blocking check");
        assert_eq!(failing.name, "VPX_TABLES_ROOT");
        assert_eq!(failing.code, "TABLE_ROOT_UNSET");
        assert!(failing.remedy.contains("VPX_TABLES_ROOT"));

        let ready = vec![
            Check::passed("VPX_TABLES_ROOT", None),
            Check::warning(
                "VPXTOOL_EMBEDDED",
                "VPXTOOL_VERSION_UNRECOGNIZED",
                "Verify the embedded VPXTool version output and compatibility.",
            ),
        ];
        assert!(first_server_failing_check(&ready).is_none());
    }
}
