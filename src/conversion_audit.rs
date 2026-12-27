//! Static audit of a converted script (C7 of the conversion workflow).
//!
//! The compatibility catalog is a pinned, digested data bundle whose detectors
//! describe player-version behaviour; the conversion rules below need the
//! table's objects and the script's symbol table, which the catalog does not
//! carry. They are reported here with the rule ids the workflow document names,
//! and a rule that cannot run says so instead of staying silent.
use crate::controller_description::describe;
use crate::script_analysis::{declaration, scan_statements};
use crate::script_symbols;
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Finding {
    /// Stable rule id, for example `handler-target-missing`.
    pub rule: String,
    /// `warning` or `info`.
    pub severity: String,
    /// Physical line the finding points at, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct NotRun {
    pub rule: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ConversionAudit {
    pub schema_version: u32,
    /// Controller detected in the script.
    pub controller: String,
    pub findings: Vec<Finding>,
    /// Rules that ran, in order.
    pub rules_run: Vec<String>,
    /// Rules that could not run, with the reason.
    pub rules_not_run: Vec<NotRun>,
}

/// Declared `Sub`/`Function`/`Property` names, lower-cased.
fn declared_names(script: &str) -> Result<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    scan_statements(script, |_, tokens| {
        if let Some((name, _)) = declaration(tokens) {
            names.insert(name.to_ascii_lowercase());
        }
    })?;
    Ok(names)
}

/// Light and collection names of the table, lower-cased.
fn lamp_targets(table: &Path) -> Result<BTreeSet<String>> {
    use vpin::vpx::gameitem::GameItemEnum;
    let mut file = vpin::vpx::open(table).context("Cannot open VPX")?;
    let items = file.read_gameitems().context("Cannot read game items")?;
    let collections = file.read_collections().unwrap_or_default();
    let mut names = BTreeSet::new();
    for item in &items {
        if matches!(item, GameItemEnum::Light(_)) {
            names.insert(item.name().to_ascii_lowercase());
        }
    }
    for collection in collections {
        names.insert(collection.name.to_ascii_lowercase());
    }
    Ok(names)
}

/// Audits one converted script against the table it belongs to.
pub fn audit(table: &Path) -> Result<ConversionAudit> {
    let (script, _warnings) = crate::gamedata_resilience::read_script(table)?;
    if script.len() > 8 * 1024 * 1024 {
        bail!("Decoded script exceeds 8 MiB analysis limit");
    }
    let description = describe(&script, None)?;
    let symbols = script_symbols::extract(&script, "vpm-compatible", 0, script_symbols::MAX_LIMIT)?;
    let declared = declared_names(&script)?;
    let targets = lamp_targets(table)?;
    let mut findings: Vec<Finding> = Vec::new();
    let mut rules_run: Vec<String> = Vec::new();
    let mut rules_not_run: Vec<NotRun> = Vec::new();

    // conversion-controller-mix
    rules_run.push("conversion-controller-mix".to_string());
    let converted = matches!(
        description.controller.as_str(),
        "vpmu" | "spike2vpx" | "unspike" | "padspike2" | "spike2"
    );
    if converted && description.pinmame_helpers.load_vpm {
        findings.push(Finding {
            rule: "conversion-controller-mix".into(),
            severity: "warning".into(),
            line: description
                .evidence
                .iter()
                .find(|evidence| evidence.kind == "loadvpm-call")
                .map(|evidence| evidence.line),
            message: format!(
                "the script creates a {} controller and still calls LoadVPM, which only VPinMAME defines",
                description.controller
            ),
        });
    }

    // handler-target-missing
    rules_run.push("handler-target-missing".to_string());
    for site in &symbols.sites {
        let Some(handler) = &site.handler else {
            continue;
        };
        if matches!(site.kind.as_str(), "driver" | "event")
            && !declared.contains(&handler.to_ascii_lowercase())
        {
            findings.push(Finding {
                rule: "handler-target-missing".into(),
                severity: "warning".into(),
                line: Some(site.line),
                message: format!(
                    "{} registers \"{handler}\", which is not a Sub or Function in this script",
                    site.pattern
                ),
            });
        }
    }

    // lamp-target-missing
    rules_run.push("lamp-target-missing".to_string());
    for site in &symbols.sites {
        if site.kind != "lamp" {
            continue;
        }
        let Some(name) = &site.handler else {
            continue;
        };
        if !targets.contains(&name.to_ascii_lowercase()) {
            findings.push(Finding {
                rule: "lamp-target-missing".into(),
                severity: "warning".into(),
                line: Some(site.line),
                message: format!(
                    "{} names \"{name}\", which is not a light or collection in the table",
                    site.pattern
                ),
            });
        }
    }

    // rom-constant-unresolved
    rules_run.push("rom-constant-unresolved".to_string());
    match &description.rom {
        None if description.controller != "none" => findings.push(Finding {
            rule: "rom-constant-unresolved".into(),
            severity: "warning".into(),
            line: None,
            message: format!(
                "the script creates a {} controller but has no cGameName constant",
                description.controller
            ),
        }),
        Some(rom) if rom.name.trim().is_empty() => findings.push(Finding {
            rule: "rom-constant-unresolved".into(),
            severity: "warning".into(),
            line: Some(rom.line),
            message: "cGameName is empty".into(),
        }),
        _ => {}
    }

    // device-range: runs when a bundled controller profile matches the script's ROM
    let profile = match &description.rom {
        Some(rom) if !rom.name.trim().is_empty() => crate::controller_profiles::for_rom(&rom.name)?,
        _ => None,
    };
    match &profile {
        Some(profile) => {
            rules_run.push("device-range".into());
            for site in &symbols.sites {
                let (Some(argument), Some(kind)) = (site.argument, device_kind(&site.kind)) else {
                    continue;
                };
                let Some(range) = profile.ranges.for_kind(kind) else {
                    continue;
                };
                if !range.contains(argument) {
                    findings.push(Finding {
                        rule: "device-range".into(),
                        severity: "warning".into(),
                        line: Some(site.line),
                        message: format!(
                            "{} uses {kind} {argument}, which is outside profile {} ({}-{})",
                            site.pattern, profile.id, range.low, range.high
                        ),
                    });
                }
            }
        }
        None => rules_not_run.push(NotRun {
            rule: "device-range".into(),
            reason: match &description.rom {
                Some(rom) => {
                    format!("no bundled controller profile matches ROM '{}'", rom.name)
                }
                None => "the script names no ROM constant a profile could match".into(),
            },
        }),
    }
    rules_not_run.push(NotRun {
        rule: "device-unmapped".into(),
        reason: "no device map was supplied".into(),
    });
    Ok(ConversionAudit {
        schema_version: 1,
        controller: description.controller,
        findings,
        rules_run,
        rules_not_run,
    })
}

/// Device kind a symbol site numbers, as the controller profile names it.
fn device_kind(symbol_kind: &str) -> Option<&'static str> {
    match symbol_kind {
        "switch" | "pulse" => Some("switch"),
        "driver" => Some("driver"),
        "lamp" | "setlamp" => Some("lamp"),
        _ => None,
    }
}

/// Entry point for `--conversion-audit <table.vpx> [--json <fresh file>]`.
pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    let options = match parse(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_CONVERSION_AUDIT_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let report = match audit(&options.table) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("VPX_CONVERSION_AUDIT_EXECUTION_ERROR: {error:#}");
            return 4;
        }
    };
    let text = match serde_json::to_string_pretty(&report) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("VPX_CONVERSION_AUDIT_OUTPUT_ERROR: {error}");
            return 4;
        }
    };
    if let Some(path) = &options.json {
        if path.exists() {
            eprintln!(
                "VPX_CONVERSION_AUDIT_OUTPUT_ERROR: {} already exists",
                path.display()
            );
            return 4;
        }
        if let Err(error) = std::fs::write(path, format!("{text}\n")) {
            eprintln!("VPX_CONVERSION_AUDIT_OUTPUT_ERROR: {error}");
            return 4;
        }
    }
    println!("{text}");
    if report.findings.is_empty() { 0 } else { 3 }
}

struct Options {
    table: std::path::PathBuf,
    json: Option<std::path::PathBuf>,
}

fn parse(args: Vec<std::ffi::OsString>) -> Result<Options> {
    let mut args = args.into_iter();
    let mut table = None;
    let mut json = None;
    while let Some(value) = args.next() {
        let text = value
            .into_string()
            .map_err(|_| anyhow::anyhow!("arguments must be Unicode"))?;
        match text.as_str() {
            "--json" => {
                let path = args
                    .next()
                    .and_then(|value| value.into_string().ok())
                    .ok_or_else(|| anyhow::anyhow!("--json requires a path"))?;
                if json.replace(std::path::PathBuf::from(path)).is_some() {
                    anyhow::bail!("--json may be supplied once");
                }
            }
            other if other.starts_with("--") => anyhow::bail!("unknown option {other}"),
            other => {
                if table.replace(std::path::PathBuf::from(other)).is_some() {
                    anyhow::bail!("exactly one table path is accepted");
                }
            }
        }
    }
    Ok(Options {
        table: table.ok_or_else(|| anyhow::anyhow!("a table path is required"))?,
        json,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(script: &str, lights: &[&str]) -> Result<std::path::PathBuf> {
        let dir = tempfile::tempdir()?;
        let path = dir.keep().join("Audit.vpx");
        vpin::vpx::new_minimal_vpx(&path)?;
        let mut table = vpin::vpx::read(&path)?;
        table.set_script(script.to_string());
        for name in lights {
            let mut light = vpin::vpx::gameitem::light::Light::default();
            light.name = (*name).to_string();
            table.add_game_item(vpin::vpx::gameitem::GameItemEnum::Light(light));
        }
        vpin::vpx::write(&path, &table)?;
        Ok(path)
    }

    #[test]
    fn a_clean_conversion_has_no_findings() -> Result<()> {
        let script = "Option Explicit\r\nConst cGameName = \"acdr_087h\"\r\n\
Sub Init()\r\n  Set Controller = CreateObject(\"VPMU.Controller\")\r\n\
  SolCallback(19) = \"SolLFlipper\"\r\n  Lampz.MassAssign(41) = \"l41\"\r\nEnd Sub\r\n\
Sub SolLFlipper(Enabled)\r\nEnd Sub\r\n";
        let path = table(script, &["l41"])?;
        let report = audit(&path)?;
        assert_eq!(report.controller, "vpmu");
        assert!(report.findings.is_empty(), "{:?}", report.findings);
        assert!(
            report
                .rules_run
                .contains(&"handler-target-missing".to_string())
        );
        // `device-range` runs: the bundled spike3 profile matches acdr_087h.
        assert!(report.rules_run.contains(&"device-range".to_string()));
        assert_eq!(report.rules_not_run.len(), 1);
        assert_eq!(report.rules_not_run[0].rule, "device-unmapped");
        Ok(())
    }

    #[test]
    fn device_range_fires_for_numbers_outside_the_matching_profile() -> Result<()> {
        let script = "Option Explicit\r\nConst cGameName = \"acdr_087h\"\r\n\
Sub Init()\r\n  Set Controller = CreateObject(\"VPMU.Controller\")\r\n\
  PulseSw 102\r\n  SolCallback(28) = \"SolLFlipper\"\r\n  Lampz.MassAssign(961) = \"l41\"\r\nEnd Sub\r\n\
Sub SolLFlipper(Enabled)\r\nEnd Sub\r\n";
        let path = table(script, &["l41"])?;
        let report = audit(&path)?;
        let out_of_range: Vec<&Finding> = report
            .findings
            .iter()
            .filter(|finding| finding.rule == "device-range")
            .collect();
        assert_eq!(out_of_range.len(), 3, "{:?}", report.findings);
        assert!(out_of_range.iter().all(|finding| finding.line.is_some()));
        Ok(())
    }

    #[test]
    fn device_range_does_not_run_without_a_matching_profile() -> Result<()> {
        let script = "Option Explicit\r\nConst cGameName = \"t1_170h\"\r\n\
Sub Init()\r\n  Set Controller = CreateObject(\"VPMU.Controller\")\r\n\
  PulseSw 102\r\nEnd Sub\r\n";
        let path = table(script, &[])?;
        let report = audit(&path)?;
        assert!(
            report
                .findings
                .iter()
                .all(|finding| finding.rule != "device-range")
        );
        let not_run = report
            .rules_not_run
            .iter()
            .find(|not_run| not_run.rule == "device-range")
            .expect("device-range reported as not run");
        assert!(not_run.reason.contains("t1_170h"), "{}", not_run.reason);
        Ok(())
    }

    #[test]
    fn each_rule_fires_on_a_matching_script() -> Result<()> {
        let script = "Option Explicit\r\nConst cGameName = \"acdr_087h\"\r\n\
Sub Init()\r\n  Set Controller = CreateObject(\"VPMU.Controller\")\r\n\
  LoadVPM \"03060000\", \"Sam.VBS\", 3.54\r\n\
  SolCallback(19) = \"MissingHandler\"\r\n  Lampz.MassAssign(41) = \"l99\"\r\nEnd Sub\r\n";
        let path = table(script, &["l41"])?;
        let report = audit(&path)?;
        let rules: Vec<&str> = report
            .findings
            .iter()
            .map(|finding| finding.rule.as_str())
            .collect();
        assert!(rules.contains(&"conversion-controller-mix"), "{rules:?}");
        assert!(rules.contains(&"handler-target-missing"), "{rules:?}");
        assert!(rules.contains(&"lamp-target-missing"), "{rules:?}");
        Ok(())
    }

    #[test]
    fn a_script_without_a_rom_constant_is_reported() -> Result<()> {
        let script = "Option Explicit\r\nSub Init()\r\n  Set Controller = CreateObject(\"VPMU.Controller\")\r\nEnd Sub\r\n";
        let path = table(script, &[])?;
        let report = audit(&path)?;
        assert!(
            report
                .findings
                .iter()
                .any(|finding| finding.rule == "rom-constant-unresolved")
        );
        Ok(())
    }
}
