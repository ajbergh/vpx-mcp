//! Static VPMU/Spike convention audit (read-only).
//!
//! The checks are lexical and table-metadata based. They never execute the
//! script, never launch the player and never read ROM content. Each rule is
//! intentionally conservative: a rule only fires when the profile or script
//! supplies concrete evidence, and rules that cannot run say why.
use crate::controller_description::{self, SystemProfile};
use crate::controller_profiles::{self, ControllerProfile};
use crate::script_analysis::{Token, declaration, scan_statements};
use crate::script_symbols;
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Finding {
    /// Stable rule id, for example `missing-tilt-handler`.
    pub rule: String,
    /// `warning` or `info`.
    pub severity: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NotRun {
    pub rule: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProfileSummary {
    pub id: String,
    pub system: String,
    pub controller: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DisplaySummary {
    pub controller: String,
    pub system_hint: String,
    pub showdmdonly_hint: bool,
    pub hidden_hint: bool,
    pub nix_sidecar_present: bool,
    pub scoreview_rect: Option<[i64; 4]>,
    pub sidecar_script: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Report {
    pub schema_version: u32,
    pub controller: String,
    pub system_hint: String,
    pub profile: Option<ProfileSummary>,
    pub findings: Vec<Finding>,
    pub rules_run: Vec<String>,
    pub rules_not_run: Vec<NotRun>,
    pub display: DisplaySummary,
    pub limitations: Vec<String>,
}

#[derive(Default)]
struct ScriptFacts {
    declared: BTreeSet<String>,
    words: BTreeSet<String>,
    frame_timer_per_frame_lines: Vec<usize>,
    switch_assignments: BTreeMap<u32, Vec<(usize, bool)>>,
    switch_site_lines: BTreeMap<u32, Vec<usize>>,
}

fn word_lower(token: Option<&Token<'_>>) -> Option<String> {
    match token {
        Some(Token::Word(value)) => Some(value.to_ascii_lowercase()),
        _ => None,
    }
}

fn is_negative_one(tokens: &[Token<'_>], equals_index: usize) -> bool {
    match tokens.get(equals_index + 1) {
        Some(Token::Number(value)) => *value == "-1",
        Some(Token::Symbol(b'-')) => matches!(
            tokens.get(equals_index + 2),
            Some(Token::Number(value)) if *value == "1"
        ),
        _ => false,
    }
}

fn has_frame_timer_per_frame(tokens: &[Token<'_>]) -> bool {
    let has_frame = tokens
        .iter()
        .any(|token| word_lower(Some(token)).as_deref() == Some("frametimer"));
    if !has_frame {
        return false;
    }
    let Some(interval) = tokens
        .iter()
        .position(|token| word_lower(Some(token)).as_deref() == Some("interval"))
    else {
        return false;
    };
    tokens
        .iter()
        .enumerate()
        .skip(interval + 1)
        .find_map(|(index, token)| match token {
            Token::Symbol(b'=') => Some(is_negative_one(tokens, index)),
            _ => None,
        })
        .unwrap_or(false)
}

/// `Controller.Switch(n) = True|False` (the left side is not evaluated).
fn switch_bool_assignment(tokens: &[Token<'_>]) -> Option<u32> {
    for index in 0..tokens.len() {
        if word_lower(tokens.get(index)).as_deref() != Some("switch") {
            continue;
        }
        let Some(Token::Symbol(b'(')) = tokens.get(index + 1) else {
            continue;
        };
        let Some(Token::Number(number)) = tokens.get(index + 2) else {
            continue;
        };
        let Some(Token::Symbol(b')')) = tokens.get(index + 3) else {
            continue;
        };
        let Ok(number) = number.parse::<u32>() else {
            continue;
        };
        let Some(equals) = tokens[index + 4..]
            .iter()
            .position(|token| matches!(token, Token::Symbol(b'=')))
            .map(|offset| index + 4 + offset)
        else {
            continue;
        };
        if matches!(
            word_lower(tokens.get(equals + 1)).as_deref(),
            Some("true" | "false")
        ) {
            return Some(number);
        }
    }
    None
}

fn switch_bool_value(tokens: &[Token<'_>], number: u32) -> Option<bool> {
    for index in 0..tokens.len() {
        if word_lower(tokens.get(index)).as_deref() != Some("switch") {
            continue;
        }
        let Some(Token::Symbol(b'(')) = tokens.get(index + 1) else {
            continue;
        };
        let Some(Token::Number(literal)) = tokens.get(index + 2) else {
            continue;
        };
        if literal.parse::<u32>().ok() != Some(number) {
            continue;
        }
        let Some(Token::Symbol(b')')) = tokens.get(index + 3) else {
            continue;
        };
        let Some(equals) = tokens[index + 4..]
            .iter()
            .position(|token| matches!(token, Token::Symbol(b'=')))
            .map(|offset| index + 4 + offset)
        else {
            continue;
        };
        match word_lower(tokens.get(equals + 1)).as_deref() {
            Some("true") => return Some(true),
            Some("false") => return Some(false),
            _ => {}
        }
    }
    None
}

fn collect_facts(script: &str) -> Result<ScriptFacts> {
    let mut facts = ScriptFacts::default();
    scan_statements(script, |line, tokens| {
        if let Some((name, _)) = declaration(tokens) {
            facts.declared.insert(name.to_ascii_lowercase());
        }
        for token in tokens {
            if let Token::Word(value) = token {
                facts.words.insert(value.to_ascii_lowercase());
            }
        }
        if has_frame_timer_per_frame(tokens) {
            facts.frame_timer_per_frame_lines.push(line);
        }
        if let Some(number) = switch_bool_assignment(tokens)
            && let Some(value) = switch_bool_value(tokens, number)
        {
            facts
                .switch_assignments
                .entry(number)
                .or_default()
                .push((line, value));
        }
    })?;
    let sites = script_symbols::all_sites(script, "vpm-compatible")?;
    for site in sites {
        if matches!(site.kind.as_str(), "switch" | "pulse")
            && let Some(number) = site.argument
        {
            facts
                .switch_site_lines
                .entry(number)
                .or_default()
                .push(site.line);
        }
    }
    Ok(facts)
}

fn words_contain(facts: &ScriptFacts, needle: &str) -> bool {
    facts.words.iter().any(|word| word.contains(needle))
}

fn profile_trough_switches(profile: &ControllerProfile) -> BTreeSet<u32> {
    let mut numbers = BTreeSet::new();
    for entry in &profile.rest_switches {
        if entry.role.trim().eq_ignore_ascii_case("trough") {
            numbers.insert(entry.number);
        }
    }
    if let Some(matrix) = &profile.switch_matrix {
        for entry in &matrix.entries {
            if entry.role.trim().eq_ignore_ascii_case("trough") {
                numbers.insert(entry.number);
            }
        }
    }
    numbers
}

fn profile_rest_switches(profile: &ControllerProfile) -> BTreeSet<u32> {
    let mut numbers: BTreeSet<u32> = profile
        .rest_switches
        .iter()
        .map(|entry| entry.number)
        .collect();
    if let Some(matrix) = &profile.switch_matrix {
        for entry in &matrix.entries {
            let role = entry.role.trim().to_ascii_lowercase();
            if role == "eos" || role == "trough" || role.starts_with("rest") {
                numbers.insert(entry.number);
            }
        }
    }
    numbers
}

fn is_spike_context(
    controller: &str,
    system_hint: &str,
    profile: Option<&ControllerProfile>,
) -> bool {
    if matches!(
        controller,
        "vpmu" | "spike2vpx" | "unspike" | "padspike2" | "spike2"
    ) {
        return true;
    }
    if matches!(system_hint, "spike2" | "spike3" | "sam") {
        return true;
    }
    profile.is_some_and(|profile| {
        profile.controller.eq_ignore_ascii_case("vpmu")
            || profile.system.to_ascii_lowercase().starts_with("spike")
            || profile.system.eq_ignore_ascii_case("sam")
    })
}

fn display_summary(
    table: &Path,
    script: &str,
    description: &controller_description::ControllerDescription,
) -> DisplaySummary {
    let lowered = script.to_ascii_lowercase();
    let showdmdonly_hint = lowered.contains("showdmdonly");
    let hidden_hint = lowered.contains("hidden");
    let nix_sidecar_present = table.with_extension("nix").is_file();
    DisplaySummary {
        controller: description.controller.clone(),
        system_hint: description.system_hint.clone(),
        showdmdonly_hint,
        hidden_hint,
        nix_sidecar_present,
        scoreview_rect: crate::conversion_environment::table_scoreview_rect(table),
        sidecar_script: crate::sidecar_script::find(table).map(|sidecar| sidecar.file),
    }
}

/// Runs the static VPMU/Spike convention audit on one table.
pub fn audit(table: &Path, supplied_profile: Option<&ControllerProfile>) -> Result<Report> {
    let (script, warnings) = crate::gamedata_resilience::read_script(table)?;
    for warning in &warnings {
        eprintln!("{}", vpxtool::gamedata_resilience::warning_line(warning));
    }
    if script.len() > 8 * 1024 * 1024 {
        bail!("Decoded script exceeds 8 MiB analysis limit");
    }
    let base_description = controller_description::describe(&script, None)?;
    let profile = match supplied_profile {
        Some(profile) => Some(profile.clone()),
        None => match &base_description.rom {
            Some(rom) if !rom.name.trim().is_empty() => controller_profiles::for_rom(&rom.name)?,
            _ => None,
        },
    };
    let description = match &profile {
        Some(profile) => {
            let system_profile = SystemProfile {
                system: profile.system.as_str(),
                rom_family: profile.rom_family.as_slice(),
            };
            controller_description::describe(&script, Some(&system_profile))?
        }
        None => base_description,
    };
    let facts = collect_facts(&script)?;
    let mut findings: Vec<Finding> = Vec::new();
    let mut rules_run: Vec<String> = Vec::new();
    let mut rules_not_run: Vec<NotRun> = Vec::new();
    let spike = is_spike_context(
        &description.controller,
        &description.system_hint,
        profile.as_ref(),
    );

    // missing-tilt-handler / missing-slam-handler: only for VPMU/Spike tables
    // where the standard expects the nudge/tilt inputs to be wired.
    if spike {
        rules_run.push("missing-tilt-handler".into());
        if !words_contain(&facts, "tilt") {
            findings.push(Finding {
                rule: "missing-tilt-handler".into(),
                severity: "warning".into(),
                line: None,
                message: "no tilt switch or nudge-tilt handler was found in the script; VPMU/Spike tables normally map a tilt switch or vpmNudge/Tilt handler".into(),
            });
        }
        rules_run.push("missing-slam-handler".into());
        if !words_contain(&facts, "slam") {
            findings.push(Finding {
                rule: "missing-slam-handler".into(),
                severity: "warning".into(),
                line: None,
                message: "no slam switch or slam-tilt handler was found in the script; VPMU/Spike tables normally map a slam switch input".into(),
            });
        }
    } else {
        for rule in ["missing-tilt-handler", "missing-slam-handler"] {
            rules_not_run.push(NotRun {
                rule: rule.into(),
                reason: format!(
                    "controller '{}' / system hint '{}' is not a VPMU/Spike context",
                    description.controller, description.system_hint
                ),
            });
        }
    }

    // trough-recovery-absent: only when the profile documents trough switches.
    let trough_numbers = profile
        .as_ref()
        .map(profile_trough_switches)
        .unwrap_or_default();
    if let Some(profile) = &profile {
        if trough_numbers.is_empty() {
            rules_not_run.push(NotRun {
                rule: "trough-recovery-absent".into(),
                reason: format!(
                    "profile {} carries no trough rest_switches or trough switch_matrix entries",
                    profile.id
                ),
            });
        } else {
            rules_run.push("trough-recovery-absent".into());
            let uses_trough_number = trough_numbers
                .iter()
                .any(|number| facts.switch_site_lines.contains_key(number));
            let mentions_recovery = words_contain(&facts, "trough")
                || words_contain(&facts, "ballsearch")
                || (facts.words.contains("ball") && facts.words.contains("search"));
            if !uses_trough_number && !mentions_recovery {
                findings.push(Finding {
                    rule: "trough-recovery-absent".into(),
                    severity: "warning".into(),
                    line: None,
                    message: format!(
                        "profile {} documents trough switch(es) {} but the script neither references a trough switch nor shows lexical trough/ball-search recovery",
                        profile.id,
                        trough_numbers
                            .iter()
                            .map(u32::to_string)
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                });
            }
        }
    } else {
        rules_not_run.push(NotRun {
            rule: "trough-recovery-absent".into(),
            reason: "no controller profile matched the script ROM; provide --profile <id|profile.json> or set VPX_CONTROLLER_PROFILE(S)".into(),
        });
    }

    // frametimer-per-frame: VPMU tables often use a -1 FrameTimer polling loop;
    // PinAMETimer is the convention for controller-side timing when available.
    rules_run.push("frametimer-per-frame".into());
    if let Some(line) = facts.frame_timer_per_frame_lines.first() {
        findings.push(Finding {
            rule: "frametimer-per-frame".into(),
            severity: "info".into(),
            line: Some(*line),
            message: format!(
                "FrameTimer.Interval = -1 ({} statement(s)); a per-frame polling timer can cost frame time where PinAMETimer/event-driven timing is available",
                facts.frame_timer_per_frame_lines.len()
            ),
        });
    }

    // Display sidecar and legacy hidden hints (shared with --doctor-table).
    let display = display_summary(table, &script, &description);
    if spike {
        rules_run.push("display-mode-legacy-hidden".into());
        if display.showdmdonly_hint && display.hidden_hint {
            findings.push(Finding {
                rule: "display-mode-legacy-hidden".into(),
                severity: "warning".into(),
                line: None,
                message: "the script contains ShowDMDOnly/Hidden settings that may suppress a Spike/VPMU LCD display".into(),
            });
        }
        rules_run.push("display-sidecar-missing".into());
        if !display.nix_sidecar_present && display.scoreview_rect.is_none() {
            findings.push(Finding {
                rule: "display-sidecar-missing".into(),
                severity: "warning".into(),
                line: None,
                message: format!(
                    "no matching .nix or .ini ScoreView display sidecar was found beside {}",
                    table
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default()
                ),
            });
        }
    } else {
        for rule in ["display-mode-legacy-hidden", "display-sidecar-missing"] {
            rules_not_run.push(NotRun {
                rule: rule.into(),
                reason: "the table is not a VPMU/Spike context".into(),
            });
        }
    }
    if display.sidecar_script.is_some() {
        rules_run.push("sidecar-script-present".into());
        findings.push(Finding {
            rule: "sidecar-script-present".into(),
            severity: "warning".into(),
            line: None,
            message: "a <table>.vbs sidecar overrides the embedded table script in Visual Pinball"
                .into(),
        });
    }

    // rest-switch-polarity-hint / rest-switch-polarity-inconsistent: only when
    // the profile carries rest_switches (or rest-role switch_matrix entries).
    if let Some(profile) = &profile {
        let rest_numbers = profile_rest_switches(profile);
        if rest_numbers.is_empty() {
            rules_not_run.push(NotRun {
                rule: "rest-switch-polarity-hint".into(),
                reason: format!("profile {} carries no rest_switches", profile.id),
            });
        } else {
            rules_run.push("rest-switch-polarity-hint".into());
            for number in &rest_numbers {
                let Some(state) = profile.rest_state(*number) else {
                    continue;
                };
                if let Some(assignments) = facts.switch_assignments.get(number) {
                    let first_line = assignments.first().map(|(line, _)| *line);
                    let polarity = if state.polarity.trim().is_empty() {
                        String::new()
                    } else {
                        format!("; documented polarity {}", state.polarity.trim())
                    };
                    findings.push(Finding {
                        rule: "rest-switch-polarity-hint".into(),
                        severity: "info".into(),
                        line: first_line,
                        message: format!(
                            "profile {} records switch {number} as a rest-state switch (role {}{polarity}); verify the script assignment polarity matches the device",
                            profile.id, state.role
                        ),
                    });
                    let mut values: BTreeSet<bool> = BTreeSet::new();
                    for (_, value) in assignments {
                        values.insert(*value);
                    }
                    if values.len() > 1 {
                        rules_run.push("rest-switch-polarity-inconsistent".into());
                        findings.push(Finding {
                            rule: "rest-switch-polarity-inconsistent".into(),
                            severity: "warning".into(),
                            line: first_line,
                            message: format!(
                                "rest-state switch {number} is assigned both True and False in the script; one polarity is likely wrong"
                            ),
                        });
                    }
                }
            }
        }
    } else {
        rules_not_run.push(NotRun {
            rule: "rest-switch-polarity-hint".into(),
            reason: "no controller profile matched the script ROM".into(),
        });
    }

    rules_run.sort();
    rules_run.dedup();
    rules_not_run.sort_by(|a, b| a.rule.cmp(&b.rule));
    Ok(Report {
        schema_version: 1,
        controller: description.controller.clone(),
        system_hint: description.system_hint.clone(),
        profile: profile.map(|profile| ProfileSummary {
            id: profile.id,
            system: profile.system,
            controller: profile.controller,
        }),
        findings,
        rules_run,
        rules_not_run,
        display,
        limitations: vec![
            "All checks are static and lexical; the script is never executed and runtime behavior is not verified.".into(),
            "Tilt/slam, trough recovery and display checks are conservative lexical hints, not proof that an input is unwired or a display is broken.".into(),
            "FrameTimer/PinAMETimer guidance is informational; either timer style can be valid for a specific table.".into(),
            "Switch polarity hints use the selected controller profile's rest-state data and literal True/False assignments only.".into(),
        ],
    })
}

struct Options {
    table: std::path::PathBuf,
    profile: Option<String>,
    json: bool,
}

fn parse(args: Vec<std::ffi::OsString>) -> Result<Options> {
    let mut args = args.into_iter();
    let mut table = None;
    let mut profile = None;
    let mut json = false;
    while let Some(value) = args.next() {
        let text = value
            .into_string()
            .map_err(|_| anyhow::anyhow!("arguments must be Unicode"))?;
        match text.as_str() {
            "--profile" => {
                let value = args
                    .next()
                    .and_then(|value| value.into_string().ok())
                    .ok_or_else(|| anyhow::anyhow!("--profile requires an id or profile file"))?;
                if profile.replace(value).is_some() {
                    bail!("--profile may be supplied once");
                }
            }
            "--json" => json = true,
            other if other.starts_with("--") => bail!("unknown option {other}"),
            other => {
                if table.replace(std::path::PathBuf::from(other)).is_some() {
                    bail!("exactly one table path is accepted");
                }
            }
        }
    }
    Ok(Options {
        table: table.ok_or_else(|| anyhow::anyhow!("a table path is required"))?,
        profile,
        json,
    })
}

/// Entry point for `--vpmu-audit <table.vpx> [--profile <id|file>] [--json]`.
/// Returns 0 clean/info-only, 3 warning findings, 2 invalid input, 4 execution
/// or output error.
pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    let options = match parse(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_VPMU_AUDIT_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let table = match crate::cli_path::resolve_table_file(&options.table) {
        Ok(table) => table,
        Err(error) => {
            eprintln!("VPX_VPMU_AUDIT_INVALID_INPUT: {error:#}");
            return 2;
        }
    };
    let profile = match &options.profile {
        Some(spec) => match controller_profiles::find_spec(spec) {
            Ok(profile) => Some(profile),
            Err(error) => {
                eprintln!("VPX_VPMU_AUDIT_INVALID_INPUT: {error:#}");
                return 2;
            }
        },
        None => None,
    };
    let report = match audit(&table, profile.as_ref()) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("VPX_VPMU_AUDIT_EXECUTION_ERROR: {error:#}");
            return 4;
        }
    };
    if options.json {
        match serde_json::to_string_pretty(&report) {
            Ok(text) => println!("{text}"),
            Err(error) => {
                eprintln!("VPX_VPMU_AUDIT_OUTPUT_ERROR: {error}");
                return 4;
            }
        }
    } else {
        println!(
            "vpmu-audit table={} controller={} system={} profile={} findings={} warnings={}",
            table.display(),
            report.controller,
            report.system_hint,
            report
                .profile
                .as_ref()
                .map(|profile| profile.id.as_str())
                .unwrap_or("none"),
            report.findings.len(),
            report
                .findings
                .iter()
                .filter(|finding| finding.severity != "info")
                .count()
        );
        for finding in &report.findings {
            let line = finding
                .line
                .map(|line| format!(" line={line}"))
                .unwrap_or_default();
            println!(
                "{} {}:{} {}{}",
                finding.severity.to_uppercase(),
                finding.rule,
                finding.rule,
                line,
                finding.message
            );
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn table(script: &str) -> Result<std::path::PathBuf> {
        let dir = tempfile::tempdir()?;
        let path = dir.keep().join("VpmuAudit.vpx");
        vpin::vpx::new_minimal_vpx(&path)?;
        let mut table = vpin::vpx::read(&path)?;
        table.set_script(script.to_string());
        vpin::vpx::write(&path, &table)?;
        Ok(path)
    }

    fn profile() -> ControllerProfile {
        controller_profiles::find("spike3-acdc-087").unwrap()
    }

    #[test]
    fn missing_tilt_slam_and_trough_are_reported_for_spike_script() -> Result<()> {
        let script = "Option Explicit\r\nConst cGameName = \"acdr_087h\"\r\n\
Sub Init()\r\n  Set Controller = CreateObject(\"VPMU.Controller\")\r\nEnd Sub\r\n";
        let path = table(script)?;
        let report = audit(&path, Some(&profile()))?;
        let rules: Vec<&str> = report
            .findings
            .iter()
            .map(|finding| finding.rule.as_str())
            .collect();
        assert!(rules.contains(&"missing-tilt-handler"), "{rules:?}");
        assert!(rules.contains(&"missing-slam-handler"), "{rules:?}");
        assert!(rules.contains(&"trough-recovery-absent"), "{rules:?}");
        assert!(rules.contains(&"display-sidecar-missing"), "{rules:?}");
        Ok(())
    }

    #[test]
    fn frametimer_polling_and_rest_switch_polarity_are_hinted() -> Result<()> {
        let script = "Option Explicit\r\nConst cGameName = \"acdr_087h\"\r\n\
Dim TiltSwitch, SlamSwitch\r\n\
Sub Init()\r\n  Set Controller = CreateObject(\"VPMU.Controller\")\r\n\
  FrameTimer.Interval = -1\r\n  vpmNudge.TiltSwitch = TiltSwitch\r\n\
  Controller.Switch(15) = True\r\n  Controller.Switch(15) = False\r\nEnd Sub\r\n\
Sub Drain_Hit()\r\n  ' trough ball search\r\nEnd Sub\r\n";
        let path = table(script)?;
        let report = audit(&path, Some(&profile()))?;
        assert!(
            report
                .findings
                .iter()
                .any(|finding| finding.rule == "frametimer-per-frame"
                    && finding.severity == "info"
                    && finding.line == Some(6))
        );
        assert!(
            report
                .findings
                .iter()
                .any(|finding| finding.rule == "rest-switch-polarity-hint")
        );
        assert!(report.findings.iter().any(|finding| finding.rule
            == "rest-switch-polarity-inconsistent"
            && finding.severity == "warning"));
        assert!(
            report
                .findings
                .iter()
                .all(|finding| finding.rule != "missing-tilt-handler")
        );
        Ok(())
    }

    #[test]
    fn a_non_spike_script_marks_profile_rules_not_run() -> Result<()> {
        let script = "Option Explicit\r\nSub Main()\r\nEnd Sub\r\n";
        let path = table(script)?;
        let report = audit(&path, None)?;
        assert!(
            report
                .rules_not_run
                .iter()
                .any(|rule| rule.rule == "missing-tilt-handler")
        );
        assert!(report.profile.is_none());
        Ok(())
    }
}
