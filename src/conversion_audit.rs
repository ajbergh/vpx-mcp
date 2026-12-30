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
use std::collections::{BTreeMap, BTreeSet};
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
#[allow(dead_code)]
pub fn audit(table: &Path) -> Result<ConversionAudit> {
    audit_with(table, None, None, None)
}

/// Conversion audit with optional caller-supplied profile, inventory and map.
/// A profile supplied here takes precedence over ROM matching; the inventory
/// and map are only compared when a map is supplied.
pub fn audit_with(
    table: &Path,
    supplied_profile: Option<&crate::controller_profiles::ControllerProfile>,
    inventory: Option<&crate::device_map::Inventory>,
    device_map: Option<&crate::device_map::DeviceMap>,
) -> Result<ConversionAudit> {
    let (script, _warnings) = crate::gamedata_resilience::read_script(table)?;
    if script.len() > 8 * 1024 * 1024 {
        bail!("Decoded script exceeds 8 MiB analysis limit");
    }
    let description = describe(&script, None)?;
    let sites = script_symbols::all_sites(&script, "vpm-compatible")?;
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
    for site in &sites {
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
    for site in &sites {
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

    // device-range: runs when a supplied/configured profile matches the script's ROM
    let profile = match supplied_profile {
        Some(profile) => Some(profile.clone()),
        None => match &description.rom {
            Some(rom) if !rom.name.trim().is_empty() => {
                crate::controller_profiles::for_rom(&rom.name)?
            }
            _ => None,
        },
    };
    match &profile {
        Some(profile) => {
            rules_run.push("device-range".into());
            for site in &sites {
                let (Some(argument), Some(kind)) = (site.argument, device_kind(&site.kind)) else {
                    continue;
                };
                let Some(range) = profile.ranges.for_kind(kind) else {
                    continue;
                };
                // Documented rest-state switches (for example Spike 3 switch
                // 1024) are legitimate even when outside the playfield range.
                if kind == "switch" && profile.rest_state(argument).is_some() {
                    continue;
                }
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

            // rest-switch: a number the profile records as resting in a known
            // state is not a playfield input, even though it is inside the
            // controller range.
            if profile.has_rest_states() {
                rules_run.push("rest-switch".into());
                for site in &sites {
                    if device_kind(&site.kind) != Some("switch") {
                        continue;
                    }
                    let Some(argument) = site.argument else {
                        continue;
                    };
                    let Some(state) = profile.rest_state(argument) else {
                        continue;
                    };
                    let polarity = if state.polarity.trim().is_empty() {
                        String::new()
                    } else {
                        format!(", polarity {}", state.polarity.trim())
                    };
                    let detail = if state.note.trim().is_empty() {
                        String::new()
                    } else {
                        format!(": {}", state.note.trim())
                    };
                    findings.push(Finding {
                        rule: "rest-switch".into(),
                        severity: "info".into(),
                        line: Some(site.line),
                        message: format!(
                            "{} uses switch {argument}, which profile {} records as a rest-state switch ({}{polarity}) rather than a playfield input{detail}",
                            site.pattern, profile.id, state.role
                        ),
                    });
                }
            } else {
                rules_not_run.push(NotRun {
                    rule: "rest-switch".into(),
                    reason: format!(
                        "profile {} carries no rest_switches or rest-state switch_matrix entries",
                        profile.id
                    ),
                });
            }

            // signature-note: surface a profile callback/helper signature that
            // collides with a name declared or registered by the script.
            if !profile.signature_notes.is_empty() {
                rules_run.push("signature-note".into());
                let callback_names = script_symbols::callback_names(&script)?;
                findings.extend(signature_note_findings(profile, &sites, &callback_names));
            } else {
                rules_not_run.push(NotRun {
                    rule: "signature-note".into(),
                    reason: format!("profile {} carries no signature_notes", profile.id),
                });
            }
        }
        None => {
            let reason = match &description.rom {
                Some(rom) => {
                    format!(
                        "no configured controller profile matches ROM '{}'; provide one with VPX_CONTROLLER_PROFILE=<profile.json> / VPX_CONTROLLER_PROFILES=<file-or-directory>, --profile-file <profile.json>, or --profile <id|profile.json>",
                        rom.name
                    )
                }
                None => {
                    "the script names no ROM constant a profile could match; provide --profile <id|profile.json> or set VPX_CONTROLLER_PROFILE(S)".into()
                }
            };
            for rule in ["device-range", "rest-switch", "signature-note"] {
                rules_not_run.push(NotRun {
                    rule: rule.into(),
                    reason: reason.clone(),
                });
            }
        }
    }
    match (device_map, inventory) {
        (Some(map), inventory) => {
            rules_run.push("device-unmapped".into());
            let mut used: BTreeMap<(String, u32), usize> = BTreeMap::new();
            for site in &sites {
                let (Some(argument), Some(kind)) = (site.argument, device_kind(&site.kind)) else {
                    continue;
                };
                used.entry((kind.to_string(), argument))
                    .or_insert(site.line);
            }
            let mut mapped: BTreeMap<String, BTreeSet<u32>> = BTreeMap::new();
            for row in &map.rows {
                mapped.entry(row.kind.clone()).or_default().insert(row.number);
                if let Some(old) = row.old_number {
                    mapped.entry(row.kind.clone()).or_default().insert(old);
                }
            }
            for ((kind, number), line) in &used {
                if !mapped
                    .get(kind)
                    .is_some_and(|numbers| numbers.contains(number))
                {
                    findings.push(Finding {
                        rule: "device-unmapped".into(),
                        severity: "warning".into(),
                        line: Some(*line),
                        message: format!(
                            "{kind} {number} is used by the script but has no row in the device map"
                        ),
                    });
                }
            }
            for row in &map.rows {
                let used_row = used.contains_key(&(row.kind.clone(), row.number))
                    || row
                        .old_number
                        .is_some_and(|old| used.contains_key(&(row.kind.clone(), old)));
                if !used_row {
                    findings.push(Finding {
                        rule: "device-unmapped".into(),
                        severity: "warning".into(),
                        line: None,
                        message: format!(
                            "{} {} is mapped in the device map but never used by the script",
                            row.kind, row.number
                        ),
                    });
                }
            }
            if let Some(inventory) = inventory {
                for (kind, device) in inventory.devices() {
                    if !mapped
                        .get(kind)
                        .is_some_and(|numbers| numbers.contains(&device.number))
                    {
                        findings.push(Finding {
                            rule: "device-unmapped".into(),
                            severity: "warning".into(),
                            line: None,
                            message: format!(
                                "{kind} {} is in the device inventory but has no row in the device map",
                                device.number
                            ),
                        });
                    }
                }
            }
        }
        (None, Some(_)) => rules_not_run.push(NotRun {
            rule: "device-unmapped".into(),
            reason: "a device inventory was supplied but no device map; pass --device-map <map.json> (or the request's device_map) so inventory rows can be compared".into(),
        }),
        (None, None) => rules_not_run.push(NotRun {
            rule: "device-unmapped".into(),
            reason: "no device map was supplied; pass --device-map <map.json> (optional --inventory <inventory.json>)".into(),
        }),
    }
    Ok(ConversionAudit {
        schema_version: 1,
        controller: description.controller,
        findings,
        rules_run,
        rules_not_run,
    })
}

/// Info findings for profile signature notes whose name is declared as a
/// procedure or registered as a callback handler in the script.
fn signature_note_findings(
    profile: &crate::controller_profiles::ControllerProfile,
    sites: &[script_symbols::Site],
    callback_names: &BTreeSet<String>,
) -> Vec<Finding> {
    let mut findings = Vec::new();
    for note in &profile.signature_notes {
        let name = note.name.to_ascii_lowercase();
        if !callback_names.contains(&name) {
            continue;
        }
        let registered = sites.iter().find(|site| {
            matches!(site.kind.as_str(), "driver" | "event")
                && site
                    .handler
                    .as_deref()
                    .is_some_and(|handler| handler.eq_ignore_ascii_case(&note.name))
        });
        let line = registered.map(|site| site.line);
        let kind = if note.kind.trim().is_empty() {
            "callback"
        } else {
            note.kind.trim()
        };
        let detail = if note.note.trim().is_empty() {
            String::new()
        } else {
            format!(" - {}", note.note.trim())
        };
        findings.push(Finding {
            rule: "signature-note".into(),
            severity: "info".into(),
            line,
            message: format!(
                "profile {} notes {kind} {}{}{}",
                profile.id, note.name, note.signature, detail
            ),
        });
    }
    findings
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
    let table = match crate::cli_path::resolve_table_file(&options.table) {
        Ok(table) => table,
        Err(error) => {
            eprintln!("VPX_CONVERSION_AUDIT_INVALID_INPUT: {error:#}");
            return 2;
        }
    };
    let profile = match (&options.profile, &options.profile_file) {
        (Some(spec), _) => match crate::controller_profiles::find_spec(spec) {
            Ok(profile) => Some(profile),
            Err(error) => {
                eprintln!("VPX_CONVERSION_AUDIT_INVALID_INPUT: {error:#}");
                return 2;
            }
        },
        (None, Some(path)) => match crate::device_map::rooted("VPX_ASSETS_ROOT", path) {
            Ok((root, relative)) => {
                let profile_path = match root.join(&relative).is_file() {
                    true => root.join(&relative),
                    false => path.clone(),
                };
                match crate::controller_profiles::load_file(&profile_path) {
                    Ok(profile) => Some(profile),
                    Err(error) => {
                        eprintln!("VPX_CONVERSION_AUDIT_INVALID_INPUT: {error:#}");
                        return 2;
                    }
                }
            }
            Err(_) => {
                eprintln!(
                    "VPX_CONVERSION_AUDIT_INVALID_INPUT: cannot resolve profile file {}",
                    path.display()
                );
                return 2;
            }
        },
        (None, None) => None,
    };
    let inventory = match &options.inventory {
        Some(path) => match crate::device_map::rooted("VPX_ASSETS_ROOT", path) {
            Ok((root, relative)) => match crate::device_map::read_inventory(&root, &relative) {
                Ok((inventory, _)) => Some(inventory),
                Err(error) => {
                    eprintln!("VPX_CONVERSION_AUDIT_INVALID_INPUT: {error:#}");
                    return 2;
                }
            },
            Err(_) => {
                eprintln!(
                    "VPX_CONVERSION_AUDIT_INVALID_INPUT: cannot resolve inventory {}",
                    path.display()
                );
                return 2;
            }
        },
        None => None,
    };
    let device_map = match &options.device_map {
        Some(path) => match crate::device_map::rooted("VPX_ASSETS_ROOT", path) {
            Ok((root, relative)) => match crate::device_map::read_map(&root, &relative) {
                Ok(map) => Some(map),
                Err(error) => {
                    eprintln!("VPX_CONVERSION_AUDIT_INVALID_INPUT: {error:#}");
                    return 2;
                }
            },
            Err(_) => {
                eprintln!(
                    "VPX_CONVERSION_AUDIT_INVALID_INPUT: cannot resolve device map {}",
                    path.display()
                );
                return 2;
            }
        },
        None => None,
    };
    let report = match audit_with(
        &table,
        profile.as_ref(),
        inventory.as_ref(),
        device_map.as_ref(),
    ) {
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
    if report
        .findings
        .iter()
        .any(|finding| finding.severity != "info")
    {
        3
    } else {
        0
    }
}

struct Options {
    table: std::path::PathBuf,
    profile: Option<String>,
    profile_file: Option<std::path::PathBuf>,
    inventory: Option<std::path::PathBuf>,
    device_map: Option<std::path::PathBuf>,
    json: Option<std::path::PathBuf>,
}

fn parse(args: Vec<std::ffi::OsString>) -> Result<Options> {
    let mut args = args.into_iter();
    let mut table = None;
    let mut profile = None;
    let mut profile_file = None;
    let mut inventory = None;
    let mut device_map = None;
    let mut json = None;
    while let Some(value) = args.next() {
        let text = value
            .into_string()
            .map_err(|_| anyhow::anyhow!("arguments must be Unicode"))?;
        let mut next = |name: &str| -> Result<String> {
            args.next()
                .and_then(|value| value.into_string().ok())
                .ok_or_else(|| anyhow::anyhow!("{name} requires a value"))
        };
        match text.as_str() {
            "--profile" => profile = Some(next("--profile")?),
            "--profile-file" => {
                profile_file = Some(std::path::PathBuf::from(next("--profile-file")?))
            }
            "--inventory" => inventory = Some(std::path::PathBuf::from(next("--inventory")?)),
            "--device-map" | "--map" => device_map = Some(std::path::PathBuf::from(next(&text)?)),
            "--json" => {
                let path = next("--json")?;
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
        profile,
        profile_file,
        inventory,
        device_map,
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
    fn rest_switches_and_signature_notes_are_surfaced() -> Result<()> {
        let script = "Option Explicit\r\nConst cGameName = \"acdr_087h\"\r\n\
Sub Init()\r\n  Set Controller = CreateObject(\"VPMU.Controller\")\r\n\
  Controller.Switch(11) = True\r\n  Controller.Switch(9) = True\r\nEnd Sub\r\n\
Sub SolAutoPlunger(Enabled)\r\nEnd Sub\r\n";
        let path = table(script, &[])?;
        let report = audit(&path)?;
        let rest: Vec<&Finding> = report
            .findings
            .iter()
            .filter(|finding| finding.rule == "rest-switch")
            .collect();
        assert_eq!(rest.len(), 1, "{:?}", report.findings);
        assert_eq!(rest[0].severity, "info");
        assert_eq!(rest[0].line, Some(5));
        assert!(rest[0].message.contains("eos"), "{}", rest[0].message);
        // Switch 9 is an ordinary playfield input and is not flagged.
        assert!(
            rest.iter()
                .all(|finding| !finding.message.contains("switch 9"))
        );
        assert!(
            report
                .findings
                .iter()
                .any(|finding| finding.rule == "signature-note"
                    && finding.severity == "info"
                    && finding.message.contains("SolAutoPlunger")),
            "{:?}",
            report.findings
        );
        assert!(report.rules_run.contains(&"rest-switch".to_string()));
        assert!(report.rules_run.contains(&"signature-note".to_string()));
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

    #[test]
    fn rest_switch_1024_is_exempt_from_device_range_and_unknown_roms_report_not_run() -> Result<()>
    {
        let script = "Option Explicit\r\nConst cGameName = \"acdr_087h\"\r\n\
Sub Init()\r\n  Set Controller = CreateObject(\"VPMU.Controller\")\r\n\
  Controller.Switch(1024) = True\r\nEnd Sub\r\n";
        let path = table(script, &[])?;
        let report = audit(&path)?;
        assert!(
            report
                .findings
                .iter()
                .all(|finding| finding.rule != "device-range"),
            "documented rest switch 1024 is exempt: {:?}",
            report.findings
        );
        assert!(
            report
                .findings
                .iter()
                .any(|finding| finding.rule == "rest-switch" && finding.severity == "info")
        );

        let no_profile = "Option Explicit\r\nConst cGameName = \"t1_170h\"\r\n\
Sub Init()\r\n  Set Controller = CreateObject(\"VPMU.Controller\")\r\n\
  Controller.Switch(11) = True\r\n  SolCallback(19) = \"SolAutoPlunger\"\r\nEnd Sub\r\n\
Sub SolAutoPlunger(Enabled)\r\nEnd Sub\r\n";
        let path = table(no_profile, &[])?;
        let report = audit(&path)?;
        for rule in ["device-range", "rest-switch", "signature-note"] {
            assert!(
                report
                    .rules_not_run
                    .iter()
                    .any(|not_run| not_run.rule == rule),
                "{rule} should report why it did not run: {:?}",
                report.rules_not_run
            );
        }
        Ok(())
    }

    #[test]
    fn signature_notes_match_declared_or_callback_names_not_lamp_targets_or_comments() -> Result<()>
    {
        let lamp_only = "Option Explicit\r\nConst cGameName = \"acdr_087h\"\r\n\
Sub Init()\r\n  Set Controller = CreateObject(\"VPMU.Controller\")\r\n\
  Lampz.MassAssign(41) = \"SolAutoPlunger\"\r\nEnd Sub\r\n";
        let path = table(lamp_only, &[])?;
        let report = audit(&path)?;
        assert!(
            report
                .findings
                .iter()
                .all(|finding| finding.rule != "signature-note"),
            "a lamp target named SolAutoPlunger is not a callback: {:?}",
            report.findings
        );
        let comment_only = "Option Explicit\r\nConst cGameName = \"acdr_087h\"\r\n\
Sub Init()\r\n  Set Controller = CreateObject(\"VPMU.Controller\")\r\n\
  ' SolAutoPlunger is only mentioned in a comment\r\nEnd Sub\r\n";
        let path = table(comment_only, &[])?;
        let report = audit(&path)?;
        assert!(
            report
                .findings
                .iter()
                .all(|finding| finding.rule != "signature-note"),
            "a comment is not a declaration: {:?}",
            report.findings
        );
        Ok(())
    }
}
