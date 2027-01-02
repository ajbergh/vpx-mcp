//! Static VPMU/Spike convention audit (read-only).
//!
//! The checks are lexical and table-metadata based. They never execute the
//! script, never launch the player and never read ROM content. Each rule is
//! intentionally conservative: a rule only fires when the profile or script
//! supplies concrete evidence, and rules that cannot run say why.
//!
//! Every rule is one row in [`RULES`] with the source it was learned from;
//! findings carry the rule id, severity, title, fix and citation so reports are
//! self-describing. `--rules` prints the same rule table.
use crate::controller_description::{self, SystemProfile};
use crate::controller_profiles::{self, ControllerProfile};
use crate::script_analysis::{Token, declaration, scan_statements};
use crate::script_symbols;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// One rule of the static VPMU/Spike audit.
#[derive(Debug, Clone, Copy)]
pub struct RuleSpec {
    /// Stable rule id, for example `missing-tilt-handler`.
    pub id: &'static str,
    /// Default `warning` or `info`.
    pub severity: &'static str,
    pub title: &'static str,
    /// Why the shape matters.
    pub why: &'static str,
    /// What to do instead.
    pub fix: &'static str,
    /// Where the rule comes from.
    pub source: &'static str,
}

/// The rule table. A new rule is one row here plus its check in [`audit_with`].
pub const RULES: &[RuleSpec] = &[
    RuleSpec {
        id: "missing-tilt-handler",
        severity: "warning",
        title: "no tilt switch or nudge-tilt handler",
        why: "VPMU/Spike tables normally map a tilt switch or a vpmNudge/Tilt handler; a conversion that drops it leaves the nudge/tilt input unwired.",
        fix: "Wire the tilt switch or add the vpmNudge/Tilt handler expected by the controller script.",
        source: "VPMU/Spike conversion field report (docs/VPMU_CONVERSION_WORKFLOW.md) and core.vbs vpmNudge/Tilt convention",
    },
    RuleSpec {
        id: "missing-slam-handler",
        severity: "warning",
        title: "no slam switch or slam-tilt handler",
        why: "VPMU/Spike tables normally map the slam switch input; a conversion that drops it leaves the slam input unwired.",
        fix: "Map the slam switch input or add the slam-tilt handler expected by the controller script.",
        source: "VPMU/Spike conversion field report (docs/VPMU_CONVERSION_WORKFLOW.md)",
    },
    RuleSpec {
        id: "trough-recovery-absent",
        severity: "warning",
        title: "profile documents trough switches but the script has no trough recovery",
        why: "A controller profile that documents trough switches gives concrete evidence of a trough bank; a script that neither references a trough switch nor shows trough/ball-search recovery will not recover a drained or missing ball.",
        fix: "Reference the documented trough switches and add trough/ball-search recovery expected by the table's rules.",
        source: "Controller profile switch_matrix/rest_switches (docs/VPMU_CONVERSION_WORKFLOW.md FR-16)",
    },
    RuleSpec {
        id: "frametimer-per-frame",
        severity: "info",
        title: "FrameTimer polls every frame",
        why: "FrameTimer.Interval = -1 runs a polling loop every frame and can cost frame time where PinAMETimer or event-driven timing is available.",
        fix: "Use PinAMETimer or an event-driven timer for work that does not need per-frame polling.",
        source: "VPMU Spike 3 script convention (FrameTimer.Interval = -1 polling; PinAMETimer/event-driven timing)",
    },
    RuleSpec {
        id: "frametimer-polling-convention",
        severity: "warning",
        title: "FrameTimer polling conflicts with profiled VPMU/Spike timer conventions",
        why: "In a profile-backed VPMU/Spike context, or beside other timer usage, FrameTimer.Interval = -1 is a per-frame poll instead of controller-side PinAMETimer/event-driven timing.",
        fix: "Move periodic work to PinAMETimer or an event-driven timer, keeping per-frame polling only where it is demonstrably required.",
        source: "Controller profile controller/system metadata and VPMU FrameTimer/PinAMETimer convention",
    },
    RuleSpec {
        id: "display-mode-legacy-hidden",
        severity: "warning",
        title: "legacy ShowDMDOnly/Hidden display settings on Spike/VPMU",
        why: "ShowDMDOnly/Hidden settings can suppress a Spike/VPMU LCD display.",
        fix: "Remove the legacy DMD-only/hidden settings and rely on the Spike/VPMU display configuration and ScoreView sidecar.",
        source: "Spike/VPMU LCD display notes (docs/VPMU_CONVERSION_WORKFLOW.md and --doctor-table display hints)",
    },
    RuleSpec {
        id: "display-sidecar-missing",
        severity: "warning",
        title: "no .nix or .ini ScoreView display sidecar beside the table",
        why: "A Spike/VPMU table normally has a matching .nix or .ini sidecar with a ScoreView rectangle; without it the LCD placement is undefined.",
        fix: "Provide the matching .nix/.ini sidecar with the ScoreView rectangle, or confirm the table is intentionally sidecar-free.",
        source: "VPX ScoreView .nix/.ini sidecar convention (docs/VPMU_CONVERSION_WORKFLOW.md C10)",
    },
    RuleSpec {
        id: "sidecar-script-present",
        severity: "warning",
        title: "<table>.vbs sidecar overrides the embedded script",
        why: "Visual Pinball loads a <table>.vbs sidecar instead of the embedded script, so the audit reads a different script than the one that runs.",
        fix: "Remove or rename the sidecar, or import it into the table before auditing.",
        source: "Visual Pinball script sidecar precedence (vpxtool sidecar_script, docs/VPMU_CONVERSION_WORKFLOW.md FR-07)",
    },
    RuleSpec {
        id: "rest-switch-polarity-hint",
        severity: "info",
        title: "rest-state switch is assigned in the script",
        why: "The profile records the switch as a rest-state switch (trough, EOS, ...) rather than a playfield input, so a literal assignment deserves a polarity check.",
        fix: "Verify the assignment polarity matches the physical device and the profile's cited note.",
        source: "Controller profile rest_switches/switch_matrix entries (FR-16 field report)",
    },
    RuleSpec {
        id: "rest-switch-polarity-inconsistent",
        severity: "warning",
        title: "rest-state switch is assigned both True and False",
        why: "One of the two literal assignments to the same rest-state switch is likely wrong.",
        fix: "Keep the single polarity documented by the device source and remove the contradictory assignment.",
        source: "Controller profile rest_switches/switch_matrix entries (FR-16 field report)",
    },
    RuleSpec {
        id: "rest-switch-polarity-contradiction",
        severity: "warning",
        title: "rest-state switch assignment contradicts documented expected state",
        why: "The profile documents an expected rest-state polarity (for example true/false, 1/0, active-high/active-low) but every literal assignment in the script uses the opposite value.",
        fix: "Correct the Controller.Switch assignment to the documented rest-state polarity, or update the profile only when a cited source proves the expected state changed.",
        source: "Controller profile rest_switches/switch_matrix polarity (schemas/controller-profile-v1.schema.json)",
    },
    RuleSpec {
        id: "device-range",
        severity: "warning",
        title: "script device number is outside the matched profile range",
        why: "A literal switch, coil/driver or lamp number outside the matched profile range is not a valid controller API index for that system; documented rest-state switches are exempt.",
        fix: "Renumber the device to the profile range or correct the profile only with a cited source.",
        source: "Controller profile ranges (schemas/controller-profile-v1.schema.json) and conversion audit device-range",
    },
    RuleSpec {
        id: "profile-device-unused",
        severity: "warning",
        title: "profile-mapped switch number is never referenced by the script",
        why: "The profile maps the switch number to a cited role (switch_matrix or rest_switches) but the script never references it; a conversion may have dropped or misnumbered it.",
        fix: "Confirm the switch is intentionally unused, or restore/renumber its script reference.",
        source: "Controller profile switch_matrix/rest_switches cited mappings (FR-16 field report)",
    },
    RuleSpec {
        id: "switch-matrix-role-conflict",
        severity: "warning",
        title: "profile switch_matrix and rest_switches disagree on a switch role",
        why: "Two cited profile fields assign different roles to the same switch number, so the audit cannot trust either role without review.",
        fix: "Reconcile the profile's switch_matrix/rest_switches role using the cited source.",
        source: "Controller profile switch_matrix entries and rest_switches citations (schemas/controller-profile-v1.schema.json)",
    },
    RuleSpec {
        id: "switch-matrix-alias-conflict",
        severity: "warning",
        title: "duplicate or conflicting literal switch aliases for a profile-mapped switch",
        why: "Literal VBScript Const switch aliases either map one name to multiple numbers or give one documented switch number several different names, which makes switch wiring ambiguous.",
        fix: "Keep one literal alias per documented switch number and one number per alias.",
        source: "Controller profile switch_matrix/rest_switches mappings and literal VBScript Const aliases",
    },
    RuleSpec {
        id: "switch-matrix-handler-conflict",
        severity: "warning",
        title: "multiple handler Subs write the same profile-mapped switch",
        why: "Two distinct procedure blocks assign True/False to the same documented matrix/rest-state switch, so one handler may overwrite the other's state.",
        fix: "Keep one handler for the documented switch, or merge the logic into one routine.",
        source: "Controller profile switch_matrix/rest_switches entries and Controller.Switch True/False assignments",
    },
    RuleSpec {
        id: "shooter-lane-switch-range",
        severity: "warning",
        title: "shooter-lane handler uses a switch outside the profile switch range",
        why: "A shooter-lane trigger/handler references a literal switch number outside the matched profile's switch range (and not documented as a rest-state switch), which is not a valid playfield switch index.",
        fix: "Check the shooter-lane switch number against the profile range and correct the handler.",
        source: "Table Trigger shooter-lane handlers and controller profile switch range",
    },
    RuleSpec {
        id: "shooter-lane-switch-coil-lamp",
        severity: "info",
        title: "shooter-lane handler switch number also appears only as a coil or lamp",
        why: "The switch number referenced in a shooter-lane trigger handler is also used as a driver/coil or lamp number and nowhere else as a switch, so it may be a wrong-namespace number.",
        fix: "Verify the shooter-lane sensor uses the switch namespace number, not the coil/lamp number.",
        source: "Table Trigger shooter-lane handlers and the script device-symbol table (switch/driver/lamp namespaces)",
    },
    RuleSpec {
        id: "missing-handler",
        severity: "warning",
        title: "registered callback names a handler that is not declared",
        why: "SolCallback/SolMask, Lampz.OnLamp and Controller.ChangedLamps/ChangedSolenoids register a literal procedure name; a missing Sub/Function fails at the call site.",
        fix: "Declare the named Sub/Function or correct the registered handler name.",
        source: "Script callback registration semantics and conversion audit handler-target-missing",
    },
    RuleSpec {
        id: "missing-switch-assignment",
        severity: "info",
        title: "switch referenced without a literal True/False assignment",
        why: "A switch inside the matched profile range is referenced by the script but has no literal Controller.Switch(n) = True/False assignment, so the physical input may not be wired to the controller.",
        fix: "Add the Controller.Switch(n) = True/False assignment in the triggering handler, or confirm the switch is driven elsewhere.",
        source: "Controller profile switch range and VBScript Controller.Switch assignment pattern",
    },
    RuleSpec {
        id: "missing-coil-handler",
        severity: "info",
        title: "coil registration has an empty callback handler",
        why: "A driver/coil inside the matched profile driver range is registered with an empty SolCallback handler, so the solenoid has no script callback.",
        fix: "Register the intended handler or confirm the coil is intentionally script-free.",
        source: "Controller profile driver range and SolCallback registration semantics",
    },
    RuleSpec {
        id: "signature-note",
        severity: "info",
        title: "profile signature note matches a script procedure or callback",
        why: "The profile records a cited signature for a callback/helper name that collides with a declared procedure or registered handler in the script.",
        fix: "Compare the script procedure signature with the profile's cited signature and resolve any mismatch.",
        source: "Controller profile signature_notes cited note (docs/VPMU_CONVERSION_WORKFLOW.md FR-06)",
    },
];

/// Looks a rule up by id.
pub fn rule(id: &str) -> Option<&'static RuleSpec> {
    RULES.iter().find(|rule| rule.id == id)
}

/// A rule row as reported by `--vpmu-audit --rules`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RuleRow {
    pub id: String,
    pub severity: String,
    pub title: String,
    pub why: String,
    pub fix: String,
    pub source: String,
}

/// Every rule of the audit, in table order.
pub fn rows() -> Vec<RuleRow> {
    RULES
        .iter()
        .map(|rule| RuleRow {
            id: rule.id.to_string(),
            severity: rule.severity.to_string(),
            title: rule.title.to_string(),
            why: rule.why.to_string(),
            fix: rule.fix.to_string(),
            source: rule.source.to_string(),
        })
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Finding {
    /// Structured rule id from [`RULES`], for example `missing-tilt-handler`.
    pub rule: String,
    /// `warning` or `info` after any `--severity` override.
    pub severity: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    pub message: String,
    /// Rule title carried on every finding.
    #[serde(default)]
    pub title: String,
    /// Rule fix text carried on every finding.
    #[serde(default)]
    pub fix: String,
    /// Rule citation carried on every finding.
    #[serde(default)]
    pub source: String,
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

/// Counts by final severity after `--exclude` and `--severity` overrides.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Summary {
    pub warning: usize,
    pub info: usize,
    pub other: usize,
    pub total: usize,
    /// Findings hidden by `--exclude` or a severity override of `off`.
    #[serde(default)]
    pub excluded: usize,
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
    /// Additive schema field: finding counts after exclusions/overrides.
    #[serde(default)]
    pub summary: Summary,
    pub limitations: Vec<String>,
}

/// Options accepted by the CLI and library audit entry point.
#[derive(Debug, Clone, Default)]
pub struct AuditOptions {
    pub excluded: BTreeSet<String>,
    pub severity_overrides: BTreeMap<String, String>,
}

impl AuditOptions {
    pub fn validate(&self) -> Result<()> {
        for rule_id in self.excluded.iter().chain(self.severity_overrides.keys()) {
            if rule(rule_id).is_none() {
                bail!("unknown vpmu audit rule id '{rule_id}'");
            }
        }
        for (rule_id, level) in &self.severity_overrides {
            if !matches!(level.as_str(), "warning" | "info" | "off") {
                bail!("severity override for '{rule_id}' must be warning, info or off");
            }
        }
        Ok(())
    }
}

#[derive(Default)]
struct ScriptFacts {
    declared: BTreeSet<String>,
    procedures: BTreeSet<String>,
    words: BTreeSet<String>,
    frame_timer_per_frame_lines: Vec<usize>,
    switch_assignments: BTreeMap<u32, Vec<(usize, bool)>>,
    switch_assignment_subs: BTreeMap<u32, BTreeMap<String, Vec<usize>>>,
    switch_site_lines: BTreeMap<u32, Vec<usize>>,
    driver_site_lines: BTreeMap<u32, Vec<usize>>,
    lamp_site_lines: BTreeMap<u32, Vec<usize>>,
    aliases: BTreeMap<String, BTreeMap<u32, Vec<usize>>>,
    timer_evidence: Vec<usize>,
    has_unresolved_switch_sites: bool,
    sites: Vec<script_symbols::Site>,
}

fn push(findings: &mut Vec<Finding>, id: &str, line: Option<usize>, message: String) {
    let Some(spec) = rule(id) else {
        return;
    };
    findings.push(Finding {
        rule: spec.id.to_string(),
        severity: spec.severity.to_string(),
        line,
        message,
        title: spec.title.to_string(),
        fix: spec.fix.to_string(),
        source: spec.source.to_string(),
    });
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

fn is_end_procedure(tokens: &[Token<'_>]) -> bool {
    let Some(first) = word_lower(tokens.first()) else {
        return false;
    };
    if first != "end" {
        return false;
    }
    matches!(
        word_lower(tokens.get(1)).as_deref(),
        Some("sub" | "function" | "property")
    )
}

/// Literal `Const name = number` aliases declared by one statement.
fn const_numeric_aliases(tokens: &[Token<'_>]) -> Vec<(String, u32)> {
    let mut index = 0usize;
    while matches!(
        word_lower(tokens.get(index)).as_deref(),
        Some("public" | "private")
    ) {
        index += 1;
    }
    if word_lower(tokens.get(index)).as_deref() != Some("const") {
        return Vec::new();
    }
    index += 1;
    let mut aliases = Vec::new();
    while index < tokens.len() {
        let Some(Token::Word(name)) = tokens.get(index) else {
            break;
        };
        if !matches!(tokens.get(index + 1), Some(Token::Symbol(b'='))) {
            break;
        }
        let Some(Token::Number(number)) = tokens.get(index + 2) else {
            break;
        };
        if let Ok(number) = number.parse::<u32>() {
            aliases.push((name.to_ascii_lowercase(), number));
        }
        index += 3;
        if matches!(tokens.get(index), Some(Token::Symbol(b','))) {
            index += 1;
        } else {
            break;
        }
    }
    aliases
}

fn collect_facts(script: &str) -> Result<ScriptFacts> {
    let mut facts = ScriptFacts::default();
    let mut current_sub: Option<String> = None;
    scan_statements(script, |line, tokens| {
        if let Some((name, _)) = declaration(tokens) {
            let lower = name.to_ascii_lowercase();
            facts.declared.insert(lower.clone());
            facts.procedures.insert(lower.clone());
            current_sub = Some(lower);
        } else if is_end_procedure(tokens) {
            current_sub = None;
        }
        for token in tokens {
            if let Token::Word(value) = token {
                let lower = value.to_ascii_lowercase();
                if lower.contains("timer") && lower != "frametimer" {
                    facts.timer_evidence.push(line);
                }
                facts.words.insert(lower);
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
            if let Some(sub) = &current_sub {
                facts
                    .switch_assignment_subs
                    .entry(number)
                    .or_default()
                    .entry(sub.clone())
                    .or_default()
                    .push(line);
            }
        }
        for (alias, number) in const_numeric_aliases(tokens) {
            facts
                .aliases
                .entry(alias)
                .or_default()
                .entry(number)
                .or_default()
                .push(line);
        }
    })?;
    let sites = script_symbols::all_sites(script, "vpm-compatible")?;
    for site in &sites {
        match site.kind.as_str() {
            "switch" | "pulse" => {
                if let Some(number) = site.argument {
                    facts
                        .switch_site_lines
                        .entry(number)
                        .or_default()
                        .push(site.line);
                } else {
                    facts.has_unresolved_switch_sites = true;
                }
            }
            "driver" => {
                if let Some(number) = site.argument {
                    facts
                        .driver_site_lines
                        .entry(number)
                        .or_default()
                        .push(site.line);
                }
            }
            "lamp" | "setlamp" => {
                if let Some(number) = site.argument {
                    facts
                        .lamp_site_lines
                        .entry(number)
                        .or_default()
                        .push(site.line);
                }
            }
            _ => {}
        }
    }
    facts.sites = sites;
    facts.timer_evidence.sort_unstable();
    facts.timer_evidence.dedup();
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

/// Switch numbers with cited matrix or rest-state mappings in the profile.
fn profile_mapped_switch_numbers(profile: &ControllerProfile) -> BTreeSet<u32> {
    let mut numbers = profile_rest_switches(profile);
    if let Some(matrix) = &profile.switch_matrix {
        for entry in &matrix.entries {
            numbers.insert(entry.number);
        }
    }
    numbers
}

fn profile_mapped_role(profile: &ControllerProfile, number: u32) -> String {
    if let Some(entry) = profile.rest_switch(number) {
        return entry.role.trim().to_string();
    }
    if let Some(entry) = profile.matrix_entry(number) {
        if !entry.role.trim().is_empty() {
            return entry.role.trim().to_string();
        }
        if !entry.note.trim().is_empty() {
            return entry.note.trim().to_string();
        }
    }
    String::new()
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

fn table_trigger_names(table: &Path) -> Result<Vec<String>> {
    use vpin::vpx::gameitem::GameItemEnum;
    let mut file = vpin::vpx::open(table).context("Cannot open VPX")?;
    let items = file.read_gameitems().context("Cannot read game items")?;
    Ok(items
        .iter()
        .filter_map(|item| match item {
            GameItemEnum::Trigger(trigger) => Some(trigger.name.clone()),
            _ => None,
        })
        .collect())
}

fn device_kind(symbol_kind: &str) -> Option<&'static str> {
    match symbol_kind {
        "switch" | "pulse" => Some("switch"),
        "driver" => Some("driver"),
        "lamp" | "setlamp" => Some("lamp"),
        _ => None,
    }
}

/// Recognizes only unambiguous logical rest-state polarity words. Electrical
/// open/closed and active-high/low electrical terms need a source before they
/// can be compared with a VBScript Boolean.
fn expected_rest_polarity(polarity: &str) -> Option<bool> {
    let normalized = polarity
        .trim()
        .to_ascii_lowercase()
        .replace(['_', ' '], "-");
    match normalized.as_str() {
        "true" | "1" | "active-high" | "high" => Some(true),
        "false" | "0" | "active-low" | "low" => Some(false),
        _ => None,
    }
}

fn looks_like_switch_alias(alias: &str) -> bool {
    alias.starts_with("sw")
        || alias.contains("switch")
        || alias.contains("eos")
        || alias.contains("trough")
        || alias.contains("lane")
        || alias.contains("sensor")
        || alias.contains("matrix")
}

fn push_not_run(rules_not_run: &mut Vec<NotRun>, rule: &str, reason: impl Into<String>) {
    rules_not_run.push(NotRun {
        rule: rule.to_string(),
        reason: reason.into(),
    });
}

/// Runs the static VPMU/Spike convention audit on one table.
pub fn audit(table: &Path, supplied_profile: Option<&ControllerProfile>) -> Result<Report> {
    audit_with(table, supplied_profile, &AuditOptions::default())
}

/// Runs the audit with `--exclude` / `--severity` options.
pub fn audit_with(
    table: &Path,
    supplied_profile: Option<&ControllerProfile>,
    options: &AuditOptions,
) -> Result<Report> {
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
    let trigger_names = table_trigger_names(table)?;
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
            push(
                &mut findings,
                "missing-tilt-handler",
                None,
                "no tilt switch or nudge-tilt handler was found in the script; VPMU/Spike tables normally map a tilt switch or vpmNudge/Tilt handler".into(),
            );
        }
        rules_run.push("missing-slam-handler".into());
        if !words_contain(&facts, "slam") {
            push(
                &mut findings,
                "missing-slam-handler",
                None,
                "no slam switch or slam-tilt handler was found in the script; VPMU/Spike tables normally map a slam switch input".into(),
            );
        }
    } else {
        for rule in ["missing-tilt-handler", "missing-slam-handler"] {
            push_not_run(
                &mut rules_not_run,
                rule,
                format!(
                    "controller '{}' / system hint '{}' is not a VPMU/Spike context",
                    description.controller, description.system_hint
                ),
            );
        }
    }

    // trough-recovery-absent: only when the profile documents trough switches.
    let trough_numbers = profile
        .as_ref()
        .map(profile_trough_switches)
        .unwrap_or_default();
    if let Some(profile) = &profile {
        if trough_numbers.is_empty() {
            push_not_run(
                &mut rules_not_run,
                "trough-recovery-absent",
                format!(
                    "profile {} carries no trough rest_switches or trough switch_matrix entries",
                    profile.id
                ),
            );
        } else {
            rules_run.push("trough-recovery-absent".into());
            let uses_trough_number = trough_numbers
                .iter()
                .any(|number| facts.switch_site_lines.contains_key(number));
            let mentions_recovery = words_contain(&facts, "trough")
                || words_contain(&facts, "ballsearch")
                || (facts.words.contains("ball") && facts.words.contains("search"));
            if !uses_trough_number && !mentions_recovery {
                push(
                    &mut findings,
                    "trough-recovery-absent",
                    None,
                    format!(
                        "profile {} documents trough switch(es) {} but the script neither references a trough switch nor shows lexical trough/ball-search recovery",
                        profile.id,
                        trough_numbers
                            .iter()
                            .map(u32::to_string)
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                );
            }
        }
    } else {
        push_not_run(
            &mut rules_not_run,
            "trough-recovery-absent",
            "no controller profile matched the script ROM; provide --profile <id|profile.json> or set VPX_CONTROLLER_PROFILE(S)",
        );
    }

    // frametimer-per-frame: VPMU tables often use a -1 FrameTimer polling loop;
    // PinAMETimer is the convention for controller-side timing when available.
    rules_run.push("frametimer-per-frame".into());
    if let Some(line) = facts.frame_timer_per_frame_lines.first() {
        push(
            &mut findings,
            "frametimer-per-frame",
            Some(*line),
            format!(
                "FrameTimer.Interval = -1 ({} statement(s)); a per-frame polling timer can cost frame time where PinAMETimer/event-driven timing is available",
                facts.frame_timer_per_frame_lines.len()
            ),
        );
    }

    // frametimer-polling-convention: warn when a matched profile or other
    // script timer usage gives concrete evidence that PinAMETimer/event timing
    // is the convention.
    if spike {
        rules_run.push("frametimer-polling-convention".into());
        if let Some(line) = facts.frame_timer_per_frame_lines.first() {
            let evidence = profile
                .as_ref()
                .map(|profile| format!("matched profile {} (VPMU/Spike controller)", profile.id))
                .or_else(|| {
                    facts
                        .timer_evidence
                        .first()
                        .map(|line| format!("script timer reference at line {line}"))
                });
            if let Some(evidence) = evidence {
                push(
                    &mut findings,
                    "frametimer-polling-convention",
                    Some(*line),
                    format!(
                        "FrameTimer.Interval = -1 polls every frame despite {evidence}; prefer PinAMETimer or event-driven timing for periodic work"
                    ),
                );
            }
        }
    } else {
        push_not_run(
            &mut rules_not_run,
            "frametimer-polling-convention",
            format!(
                "controller '{}' / system hint '{}' is not a VPMU/Spike context",
                description.controller, description.system_hint
            ),
        );
    }

    // Display sidecar and legacy hidden hints (shared with --doctor-table).
    let display = display_summary(table, &script, &description);
    if spike {
        rules_run.push("display-mode-legacy-hidden".into());
        if display.showdmdonly_hint && display.hidden_hint {
            push(
                &mut findings,
                "display-mode-legacy-hidden",
                None,
                "the script contains ShowDMDOnly/Hidden settings that may suppress a Spike/VPMU LCD display".into(),
            );
        }
        rules_run.push("display-sidecar-missing".into());
        if !display.nix_sidecar_present && display.scoreview_rect.is_none() {
            push(
                &mut findings,
                "display-sidecar-missing",
                None,
                format!(
                    "no matching .nix or .ini ScoreView display sidecar was found beside {}",
                    table
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default()
                ),
            );
        }
    } else {
        for rule in ["display-mode-legacy-hidden", "display-sidecar-missing"] {
            push_not_run(
                &mut rules_not_run,
                rule,
                "the table is not a VPMU/Spike context",
            );
        }
    }
    if display.sidecar_script.is_some() {
        rules_run.push("sidecar-script-present".into());
        push(
            &mut findings,
            "sidecar-script-present",
            None,
            "a <table>.vbs sidecar overrides the embedded table script in Visual Pinball".into(),
        );
    }

    // rest-switch-polarity-hint / rest-switch-polarity-inconsistent: only when
    // the profile carries rest_switches (or rest-role switch_matrix entries).
    if let Some(profile) = &profile {
        let rest_numbers = profile_rest_switches(profile);
        if rest_numbers.is_empty() {
            push_not_run(
                &mut rules_not_run,
                "rest-switch-polarity-hint",
                format!("profile {} carries no rest_switches", profile.id),
            );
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
                    push(
                        &mut findings,
                        "rest-switch-polarity-hint",
                        first_line,
                        format!(
                            "profile {} records switch {number} as a rest-state switch (role {}{polarity}); verify the script assignment polarity matches the device",
                            profile.id, state.role
                        ),
                    );
                    let mut values: BTreeSet<bool> = BTreeSet::new();
                    for (_, value) in assignments {
                        values.insert(*value);
                    }
                    if values.len() > 1 {
                        rules_run.push("rest-switch-polarity-inconsistent".into());
                        push(
                            &mut findings,
                            "rest-switch-polarity-inconsistent",
                            first_line,
                            format!(
                                "rest-state switch {number} is assigned both True and False in the script; one polarity is likely wrong"
                            ),
                        );
                    }
                }
            }
        }

        // rest-switch-polarity-contradiction: compare only unambiguous logical
        // expected-state words with literal True/False assignments.
        let expected: Vec<(u32, bool, String, String)> = rest_numbers
            .iter()
            .filter_map(|number| {
                let state = profile.rest_state(*number)?;
                let value = expected_rest_polarity(state.polarity)?;
                Some((
                    *number,
                    value,
                    state.role.to_string(),
                    state.polarity.trim().to_string(),
                ))
            })
            .collect();
        if expected.is_empty() {
            push_not_run(
                &mut rules_not_run,
                "rest-switch-polarity-contradiction",
                format!(
                    "profile {} rest-state entries carry no recognized expected polarity (true/false/1/0/active-high/active-low/high/low)",
                    profile.id
                ),
            );
        } else {
            rules_run.push("rest-switch-polarity-contradiction".into());
            for (number, expected_value, role, polarity) in expected {
                let Some(assignments) = facts.switch_assignments.get(&number) else {
                    continue;
                };
                let any_match = assignments
                    .iter()
                    .any(|(_, value)| *value == expected_value);
                let opposite: Vec<usize> = assignments
                    .iter()
                    .filter(|(_, value)| *value != expected_value)
                    .map(|(line, _)| *line)
                    .collect();
                if !any_match && !opposite.is_empty() {
                    push(
                        &mut findings,
                        "rest-switch-polarity-contradiction",
                        opposite.first().copied(),
                        format!(
                            "profile {} documents rest-state switch {number} (role {role}) with expected state {expected_value} (polarity '{polarity}'), but the script assigns {} at line(s) {}",
                            profile.id,
                            !expected_value,
                            opposite
                                .iter()
                                .map(usize::to_string)
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                    );
                }
            }
        }
    } else {
        for rule in [
            "rest-switch-polarity-hint",
            "rest-switch-polarity-contradiction",
        ] {
            push_not_run(
                &mut rules_not_run,
                rule,
                "no controller profile matched the script ROM",
            );
        }
    }

    // device-range: literal switch/coil/lamp numbers against the matched
    // profile's documented ranges; documented rest-state switches are exempt.
    if let Some(profile) = &profile {
        let has_any_range = ["switch", "driver", "lamp"]
            .iter()
            .any(|kind| profile.ranges.for_kind(kind).is_some());
        if !has_any_range {
            push_not_run(
                &mut rules_not_run,
                "device-range",
                format!(
                    "profile {} carries no switch/driver/lamp ranges",
                    profile.id
                ),
            );
        } else {
            rules_run.push("device-range".into());
            for site in &facts.sites {
                let (Some(argument), Some(kind)) = (site.argument, device_kind(&site.kind)) else {
                    continue;
                };
                let Some(range) = profile.ranges.for_kind(kind) else {
                    continue;
                };
                if kind == "switch" && profile.rest_state(argument).is_some() {
                    continue;
                }
                if !range.contains(argument) {
                    push(
                        &mut findings,
                        "device-range",
                        Some(site.line),
                        format!(
                            "{} uses {kind} {argument}, which is outside profile {} ({}-{})",
                            site.pattern, profile.id, range.low, range.high
                        ),
                    );
                }
            }
        }
    } else {
        push_not_run(
            &mut rules_not_run,
            "device-range",
            "no controller profile matched the script ROM; provide --profile <id|profile.json> or set VPX_CONTROLLER_PROFILE(S)",
        );
    }

    // profile-device-unused: profile-mapped switch numbers the script never
    // references; skipped when switch expressions are unresolved.
    if let Some(profile) = &profile {
        let mapped = profile_mapped_switch_numbers(profile);
        if mapped.is_empty() {
            push_not_run(
                &mut rules_not_run,
                "profile-device-unused",
                format!(
                    "profile {} carries no switch_matrix or rest_switches mappings",
                    profile.id
                ),
            );
        } else if facts.has_unresolved_switch_sites {
            push_not_run(
                &mut rules_not_run,
                "profile-device-unused",
                "the script has unresolved switch expressions; mapped-number usage cannot be determined",
            );
        } else {
            rules_run.push("profile-device-unused".into());
            for number in mapped {
                if facts.switch_site_lines.contains_key(&number) {
                    continue;
                }
                let role = profile_mapped_role(profile, number);
                let role = if role.is_empty() {
                    "documented".to_string()
                } else {
                    format!("role {role}")
                };
                push(
                    &mut findings,
                    "profile-device-unused",
                    None,
                    format!(
                        "profile {} maps switch {number} ({role}) but the script never references that switch; verify conversion numbering or confirm it is intentionally unused",
                        profile.id
                    ),
                );
            }
        }
    } else {
        push_not_run(
            &mut rules_not_run,
            "profile-device-unused",
            "no controller profile matched the script ROM",
        );
    }

    // switch-matrix-role-conflict: profile cross-check between switch_matrix
    // entries and rest_switches entries for the same number.
    if let Some(profile) = &profile {
        let matrix_entries = profile
            .switch_matrix
            .as_ref()
            .map(|matrix| matrix.entries.as_slice())
            .unwrap_or(&[]);
        if matrix_entries.is_empty() || profile.rest_switches.is_empty() {
            push_not_run(
                &mut rules_not_run,
                "switch-matrix-role-conflict",
                format!(
                    "profile {} lacks both switch_matrix entries and rest_switches to cross-check",
                    profile.id
                ),
            );
        } else {
            rules_run.push("switch-matrix-role-conflict".into());
            for entry in matrix_entries {
                let Some(rest) = profile.rest_switch(entry.number) else {
                    continue;
                };
                let matrix_role = entry.role.trim();
                let rest_role = rest.role.trim();
                if !matrix_role.is_empty()
                    && !rest_role.is_empty()
                    && !matrix_role.eq_ignore_ascii_case(rest_role)
                {
                    push(
                        &mut findings,
                        "switch-matrix-role-conflict",
                        None,
                        format!(
                            "profile {} documents switch {} as '{matrix_role}' in switch_matrix but '{rest_role}' in rest_switches",
                            profile.id, entry.number
                        ),
                    );
                }
            }
        }
    } else {
        push_not_run(
            &mut rules_not_run,
            "switch-matrix-role-conflict",
            "no controller profile matched the script ROM",
        );
    }

    // switch-matrix-alias-conflict: literal numeric Const aliases and
    // documented profile switch numbers.
    if let Some(profile) = &profile {
        let documented = profile_mapped_switch_numbers(profile);
        if documented.is_empty() {
            push_not_run(
                &mut rules_not_run,
                "switch-matrix-alias-conflict",
                format!(
                    "profile {} carries no documented switch_matrix/rest_switches numbers",
                    profile.id
                ),
            );
        } else {
            rules_run.push("switch-matrix-alias-conflict".into());
            for (alias, numbers) in &facts.aliases {
                if !looks_like_switch_alias(alias) || numbers.len() < 2 {
                    continue;
                }
                if !numbers.keys().any(|number| documented.contains(number)) {
                    continue;
                }
                let line = numbers
                    .values()
                    .filter_map(|lines| lines.first())
                    .min()
                    .copied();
                let detail = numbers
                    .iter()
                    .map(|(number, lines)| {
                        format!(
                            "switch {number} (line {})",
                            lines.first().copied().unwrap_or_default()
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                push(
                    &mut findings,
                    "switch-matrix-alias-conflict",
                    line,
                    format!(
                        "literal alias '{alias}' maps to multiple numbers including a switch documented in profile {}: {detail}",
                        profile.id
                    ),
                );
            }
            for number in &documented {
                let aliases: Vec<(&String, &Vec<usize>)> = facts
                    .aliases
                    .iter()
                    .filter(|(alias, numbers)| {
                        looks_like_switch_alias(alias) && numbers.contains_key(number)
                    })
                    .filter_map(|(alias, numbers)| numbers.get(number).map(|lines| (alias, lines)))
                    .collect();
                if aliases.len() > 1 {
                    let names = aliases
                        .iter()
                        .map(|(alias, _)| alias.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    let line = aliases
                        .get(1)
                        .and_then(|(_, lines)| lines.first().copied())
                        .or_else(|| {
                            aliases
                                .first()
                                .and_then(|(_, lines)| lines.first().copied())
                        });
                    let role = profile_mapped_role(profile, *number);
                    let role = if role.is_empty() {
                        String::new()
                    } else {
                        format!(" ({role})")
                    };
                    push(
                        &mut findings,
                        "switch-matrix-alias-conflict",
                        line,
                        format!(
                            "documented switch {number}{role} in profile {} has multiple literal aliases: {names}",
                            profile.id
                        ),
                    );
                }
            }
        }
    } else {
        push_not_run(
            &mut rules_not_run,
            "switch-matrix-alias-conflict",
            "no controller profile matched the script ROM",
        );
    }

    // switch-matrix-handler-conflict: distinct procedure blocks assigning the
    // same profile-mapped switch.
    if let Some(profile) = &profile {
        let documented = profile_mapped_switch_numbers(profile);
        if documented.is_empty() {
            push_not_run(
                &mut rules_not_run,
                "switch-matrix-handler-conflict",
                format!(
                    "profile {} carries no documented switch_matrix/rest_switches numbers",
                    profile.id
                ),
            );
        } else {
            rules_run.push("switch-matrix-handler-conflict".into());
            for number in documented {
                let Some(subs) = facts.switch_assignment_subs.get(&number) else {
                    continue;
                };
                if subs.len() < 2 {
                    continue;
                }
                let detail = subs
                    .iter()
                    .map(|(sub, lines)| {
                        format!(
                            "{sub} (line {})",
                            lines.first().copied().unwrap_or_default()
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                let line = subs
                    .values()
                    .filter_map(|lines| lines.first())
                    .nth(1)
                    .copied();
                push(
                    &mut findings,
                    "switch-matrix-handler-conflict",
                    line,
                    format!(
                        "profile {} documents switch {number} but multiple handler blocks assign True/False to it: {detail}",
                        profile.id
                    ),
                );
            }
        }
    } else {
        push_not_run(
            &mut rules_not_run,
            "switch-matrix-handler-conflict",
            "no controller profile matched the script ROM",
        );
    }

    // shooter-lane trigger sanity: table Trigger/handler names that look like
    // shooter/plunger/lane events and their literal switch references.
    let trigger_bases: BTreeSet<String> = trigger_names
        .iter()
        .map(|name| name.to_ascii_lowercase())
        .collect();
    let shooter_handlers: BTreeSet<String> = facts
        .procedures
        .iter()
        .filter(|procedure| {
            let Some(base) = procedure
                .strip_suffix("_hit")
                .or_else(|| procedure.strip_suffix("_unhit"))
            else {
                return false;
            };
            ["shoot", "plunge", "lane", "launch"]
                .iter()
                .any(|needle| base.contains(needle))
                || trigger_bases.contains(base)
        })
        .cloned()
        .collect();
    if shooter_handlers.is_empty() {
        for rule in ["shooter-lane-switch-range", "shooter-lane-switch-coil-lamp"] {
            push_not_run(
                &mut rules_not_run,
                rule,
                "no table Trigger or _Hit/_UnHit handler names a shooter/plunger/lane event",
            );
        }
    } else {
        let switch_used_outside_shooter: BTreeSet<u32> = facts
            .sites
            .iter()
            .filter(|site| matches!(site.kind.as_str(), "switch" | "pulse"))
            .filter_map(|site| {
                let sub = site.sub.as_deref().unwrap_or_default().to_ascii_lowercase();
                (!shooter_handlers.contains(&sub))
                    .then_some(site.argument)
                    .flatten()
            })
            .collect();
        let mut reported_coil_lamp: BTreeSet<(String, u32)> = BTreeSet::new();
        let mut reported_range: BTreeSet<(String, u32)> = BTreeSet::new();
        if let Some(profile) = &profile {
            if let Some(range) = profile.ranges.for_kind("switch") {
                rules_run.push("shooter-lane-switch-range".into());
                for site in &facts.sites {
                    if !matches!(site.kind.as_str(), "switch" | "pulse") {
                        continue;
                    }
                    let sub = site.sub.as_deref().unwrap_or_default().to_ascii_lowercase();
                    if !shooter_handlers.contains(&sub) {
                        continue;
                    }
                    let Some(number) = site.argument else {
                        continue;
                    };
                    if profile.rest_state(number).is_some() || range.contains(number) {
                        continue;
                    }
                    if !reported_range.insert((sub.clone(), number)) {
                        continue;
                    }
                    push(
                        &mut findings,
                        "shooter-lane-switch-range",
                        Some(site.line),
                        format!(
                            "shooter-lane handler '{sub}' uses switch {number}, outside profile {} switch range {}-{} and not a documented rest-state switch",
                            profile.id, range.low, range.high
                        ),
                    );
                }
            } else {
                push_not_run(
                    &mut rules_not_run,
                    "shooter-lane-switch-range",
                    format!("profile {} carries no switch range", profile.id),
                );
            }
        } else {
            push_not_run(
                &mut rules_not_run,
                "shooter-lane-switch-range",
                "no controller profile matched the script ROM",
            );
        }

        rules_run.push("shooter-lane-switch-coil-lamp".into());
        for site in &facts.sites {
            if !matches!(site.kind.as_str(), "switch" | "pulse") {
                continue;
            }
            let sub = site.sub.as_deref().unwrap_or_default().to_ascii_lowercase();
            if !shooter_handlers.contains(&sub) {
                continue;
            }
            let Some(number) = site.argument else {
                continue;
            };
            if switch_used_outside_shooter.contains(&number) {
                continue;
            }
            let driver_lines = facts.driver_site_lines.get(&number);
            let lamp_lines = facts.lamp_site_lines.get(&number);
            if driver_lines.is_none() && lamp_lines.is_none() {
                continue;
            }
            if !reported_coil_lamp.insert((sub.clone(), number)) {
                continue;
            }
            let mut evidence = Vec::new();
            if let Some(lines) = driver_lines {
                evidence.push(format!("coil/driver line {}", lines[0]));
            }
            if let Some(lines) = lamp_lines {
                evidence.push(format!("lamp line {}", lines[0]));
            }
            push(
                &mut findings,
                "shooter-lane-switch-coil-lamp",
                Some(site.line),
                format!(
                    "shooter-lane handler '{sub}' references switch {number}, which appears elsewhere only as {} ({})",
                    if driver_lines.is_some() && lamp_lines.is_some() {
                        "coil/lamp"
                    } else if driver_lines.is_some() {
                        "coil/driver"
                    } else {
                        "lamp"
                    },
                    evidence.join(", ")
                ),
            );
        }
    }

    // missing-handler: registered callback literals must be declared procedures.
    if spike {
        rules_run.push("missing-handler".into());
        for site in &facts.sites {
            let Some(handler) = site.handler.as_deref().map(str::trim) else {
                continue;
            };
            if handler.is_empty() {
                continue;
            }
            let relevant = matches!(site.kind.as_str(), "driver" | "event")
                || (site.kind == "lamp" && site.pattern.contains("OnLamp"));
            if !relevant {
                continue;
            }
            if !facts.declared.contains(&handler.to_ascii_lowercase()) {
                push(
                    &mut findings,
                    "missing-handler",
                    Some(site.line),
                    format!(
                        "{} registers \"{handler}\", which is not a Sub or Function in this script",
                        site.pattern
                    ),
                );
            }
        }
    } else {
        push_not_run(
            &mut rules_not_run,
            "missing-handler",
            "the table is not a VPMU/Spike context",
        );
    }

    // missing-switch-assignment: switches in the profile range with no literal
    // True/False assignment anywhere in the script.
    if let Some(profile) = &profile {
        if let Some(range) = profile.ranges.for_kind("switch") {
            rules_run.push("missing-switch-assignment".into());
            let mut seen = BTreeSet::new();
            for site in &facts.sites {
                if site.kind != "switch" {
                    continue;
                }
                let Some(number) = site.argument else {
                    continue;
                };
                if !range.contains(number) || profile.rest_state(number).is_some() {
                    continue;
                }
                if !seen.insert(number) {
                    continue;
                }
                if facts.switch_assignments.contains_key(&number) {
                    continue;
                }
                push(
                    &mut findings,
                    "missing-switch-assignment",
                    Some(site.line),
                    format!(
                        "switch {number} is referenced by {} but the script has no literal Controller.Switch({number}) = True/False assignment; verify the switch input is wired",
                        site.pattern
                    ),
                );
            }
        } else {
            push_not_run(
                &mut rules_not_run,
                "missing-switch-assignment",
                format!("profile {} carries no switch range", profile.id),
            );
        }
    } else {
        push_not_run(
            &mut rules_not_run,
            "missing-switch-assignment",
            "no controller profile matched the script ROM",
        );
    }

    // missing-coil-handler: driver range coil registered with only empty
    // literal callbacks.
    if let Some(profile) = &profile {
        if let Some(range) = profile.ranges.for_kind("driver") {
            rules_run.push("missing-coil-handler".into());
            let mut by_number: BTreeMap<u32, Vec<(usize, Option<&str>)>> = BTreeMap::new();
            for site in &facts.sites {
                if site.kind != "driver" {
                    continue;
                }
                let Some(number) = site.argument else {
                    continue;
                };
                if !range.contains(number) {
                    continue;
                }
                by_number
                    .entry(number)
                    .or_default()
                    .push((site.line, site.handler.as_deref()));
            }
            for (number, entries) in by_number {
                let all_empty_literal = entries
                    .iter()
                    .all(|(_, handler)| handler.is_some_and(|value| value.trim().is_empty()));
                let any_unknown = entries.iter().any(|(_, handler)| handler.is_none());
                if all_empty_literal && !any_unknown {
                    push(
                        &mut findings,
                        "missing-coil-handler",
                        entries.first().map(|(line, _)| *line),
                        format!(
                            "driver/coil {number} is registered with an empty SolCallback handler; verify the solenoid is intentionally script-free"
                        ),
                    );
                }
            }
        } else {
            push_not_run(
                &mut rules_not_run,
                "missing-coil-handler",
                format!("profile {} carries no driver range", profile.id),
            );
        }
    } else {
        push_not_run(
            &mut rules_not_run,
            "missing-coil-handler",
            "no controller profile matched the script ROM",
        );
    }

    // signature-note: profile callback/helper signatures matching a declared
    // procedure or registered handler in the script.
    if let Some(profile) = &profile {
        if profile.signature_notes.is_empty() {
            push_not_run(
                &mut rules_not_run,
                "signature-note",
                format!("profile {} carries no signature_notes", profile.id),
            );
        } else {
            rules_run.push("signature-note".into());
            let mut callback_names: BTreeSet<String> = facts.declared.clone();
            for site in &facts.sites {
                if matches!(site.kind.as_str(), "driver" | "event")
                    && let Some(handler) = &site.handler
                {
                    callback_names.insert(handler.to_ascii_lowercase());
                }
            }
            for note in &profile.signature_notes {
                let name = note.name.to_ascii_lowercase();
                if !callback_names.contains(&name) {
                    continue;
                }
                let registered = facts.sites.iter().find(|site| {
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
                push(
                    &mut findings,
                    "signature-note",
                    line,
                    format!(
                        "profile {} notes {kind} {}{}{}",
                        profile.id, note.name, note.signature, detail
                    ),
                );
            }
        }
    } else {
        push_not_run(
            &mut rules_not_run,
            "signature-note",
            "no controller profile matched the script ROM",
        );
    }

    // Apply exclusions and severity overrides only after rules have run, so
    // rules_run/rules_not_run describe the static analysis that executed.
    let mut excluded = 0usize;
    findings.retain_mut(|finding| {
        if options.excluded.contains(&finding.rule)
            || options
                .severity_overrides
                .get(&finding.rule)
                .is_some_and(|level| level == "off")
        {
            excluded += 1;
            return false;
        }
        if let Some(level) = options.severity_overrides.get(&finding.rule) {
            finding.severity = level.clone();
        }
        true
    });
    let mut summary = Summary {
        total: findings.len(),
        excluded,
        ..Summary::default()
    };
    for finding in &findings {
        match finding.severity.as_str() {
            "warning" => summary.warning += 1,
            "info" => summary.info += 1,
            _ => summary.other += 1,
        }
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
        summary,
        limitations: vec![
            "All checks are static and lexical; the script is never executed and runtime behavior is not verified.".into(),
            "Tilt/slam, trough recovery, display, shooter-lane and device-mapping checks are conservative lexical hints, not proof that an input is unwired or a display is broken.".into(),
            "FrameTimer/PinAMETimer guidance is informational except when a matched profile or other timer evidence triggers the polling-convention warning; either timer style can be valid for a specific table.".into(),
            "Switch matrix, alias and polarity checks use only literal profile entries and literal VBScript Const/True/False assignments; expressions and unresolved symbols are never guessed.".into(),
            "Device-range and unused-mapped-number checks are driven by the matched controller profile; documented rest-state switches are exempt from the range check and unresolved switch expressions suppress the unused-number check.".into(),
        ],
    })
}

struct Options {
    table: std::path::PathBuf,
    profile: Option<String>,
    json: bool,
    excluded: BTreeSet<String>,
    severity_overrides: BTreeMap<String, String>,
}

fn parse(args: Vec<std::ffi::OsString>) -> Result<Options> {
    let mut args = args.into_iter();
    let mut table = None;
    let mut profile = None;
    let mut json = false;
    let mut excluded = BTreeSet::new();
    let mut severity_overrides = BTreeMap::new();
    let next = |args: &mut std::vec::IntoIter<std::ffi::OsString>, name: &str| -> Result<String> {
        args.next()
            .and_then(|value| value.into_string().ok())
            .ok_or_else(|| anyhow::anyhow!("{name} requires a value"))
    };
    while let Some(value) = args.next() {
        let text = value
            .into_string()
            .map_err(|_| anyhow::anyhow!("arguments must be Unicode"))?;
        match text.as_str() {
            "--profile" => {
                let value = next(&mut args, "--profile")?;
                if profile.replace(value).is_some() {
                    bail!("--profile may be supplied once");
                }
            }
            "--json" => json = true,
            "--exclude" => {
                for entry in next(&mut args, "--exclude")?.split(',') {
                    let entry = entry.trim();
                    if entry.is_empty() {
                        bail!("--exclude needs a rule id");
                    }
                    excluded.insert(entry.to_string());
                }
            }
            "--severity" => {
                let value = next(&mut args, "--severity")?;
                let Some((rule_id, level)) = value.split_once('=') else {
                    bail!("--severity expects rule=warning|info|off");
                };
                let level = level.trim().to_ascii_lowercase();
                if !matches!(level.as_str(), "warning" | "info" | "off") {
                    bail!("--severity level must be warning, info or off");
                }
                severity_overrides.insert(rule_id.trim().to_string(), level);
            }
            other if other.starts_with("--") => bail!("unknown option {other}"),
            other => {
                if table.replace(std::path::PathBuf::from(other)).is_some() {
                    bail!("exactly one table path is accepted");
                }
            }
        }
    }
    let options = Options {
        table: table.ok_or_else(|| anyhow::anyhow!("a table path is required"))?,
        profile,
        json,
        excluded,
        severity_overrides,
    };
    let audit_options = AuditOptions {
        excluded: options.excluded.clone(),
        severity_overrides: options.severity_overrides.clone(),
    };
    audit_options.validate()?;
    Ok(options)
}

/// Entry point for `--vpmu-audit <table.vpx> [--profile <id|file>] [--exclude
/// <rule>]... [--severity <rule>=warning|info|off]... [--json]` and
/// `--vpmu-audit --rules`. Returns 0 clean/info-only, 3 warning findings, 2
/// invalid input, 4 execution or output error.
pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    if args.len() == 1 && args[0].to_str() == Some("--rules") {
        let text = serde_json::json!({
            "schema_version": 1,
            "rules": rows(),
            "note": "Each rule states its default severity, rationale, fix and cited source. Static lexical/profile checks only; the script is never executed.",
        });
        match serde_json::to_string_pretty(&text) {
            Ok(text) => {
                println!("{text}");
                return 0;
            }
            Err(error) => {
                eprintln!("VPX_VPMU_AUDIT_OUTPUT_ERROR: {error}");
                return 4;
            }
        }
    }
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
    let audit_options = AuditOptions {
        excluded: options.excluded,
        severity_overrides: options.severity_overrides,
    };
    let report = match audit_with(&table, profile.as_ref(), &audit_options) {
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
            "vpmu-audit table={} controller={} system={} profile={} findings={} warnings={} info={} excluded={}",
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
                .count(),
            report.summary.info,
            report.summary.excluded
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

    fn rules(report: &Report) -> Vec<&str> {
        report
            .findings
            .iter()
            .map(|finding| finding.rule.as_str())
            .collect()
    }

    #[test]
    fn the_rule_table_is_complete_and_unique() {
        let mut seen = BTreeSet::new();
        for rule in RULES {
            assert!(seen.insert(rule.id), "duplicate rule id {}", rule.id);
            assert!(!rule.title.is_empty() && !rule.why.is_empty());
            assert!(!rule.fix.is_empty() && !rule.source.is_empty());
            assert!(matches!(rule.severity, "warning" | "info"));
        }
        assert_eq!(rows().len(), RULES.len());
    }

    #[test]
    fn missing_tilt_slam_and_trough_are_reported_for_spike_script() -> Result<()> {
        let script = "Option Explicit\r\nConst cGameName = \"acdr_087h\"\r\n\
Sub Init()\r\n  Set Controller = CreateObject(\"VPMU.Controller\")\r\nEnd Sub\r\n";
        let path = table(script)?;
        let report = audit(&path, Some(&profile()))?;
        let rules = rules(&report);
        assert!(rules.contains(&"missing-tilt-handler"), "{rules:?}");
        assert!(rules.contains(&"missing-slam-handler"), "{rules:?}");
        assert!(rules.contains(&"trough-recovery-absent"), "{rules:?}");
        assert!(rules.contains(&"display-sidecar-missing"), "{rules:?}");
        assert!(
            report
                .findings
                .iter()
                .all(|finding| !finding.title.is_empty()
                    && !finding.fix.is_empty()
                    && !finding.source.is_empty())
        );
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
                .any(|finding| finding.rule == "frametimer-polling-convention"
                    && finding.severity == "warning")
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

    #[test]
    fn device_range_and_unused_profile_mappings_are_reported() -> Result<()> {
        let script = "Option Explicit\r\nConst cGameName = \"acdr_087h\"\r\n\
Sub Init()\r\n  Set Controller = CreateObject(\"VPMU.Controller\")\r\n\
  Controller.Switch(200) = True\r\n  SolCallback(99) = \"SolFlipper\"\r\n\
  Lampz.MassAssign(999) = \"L999\"\r\nEnd Sub\r\nSub SolFlipper(enabled)\r\nEnd Sub\r\n";
        let path = table(script)?;
        let report = audit(&path, Some(&profile()))?;
        let range: Vec<_> = report
            .findings
            .iter()
            .filter(|finding| finding.rule == "device-range")
            .collect();
        assert_eq!(range.len(), 3, "{range:#?}");
        assert!(range.iter().all(|finding| finding.severity == "warning"));
        // Mapped profile switches such as 15-20 are not referenced.
        assert!(
            report
                .findings
                .iter()
                .any(|finding| finding.rule == "profile-device-unused"
                    && finding.message.contains("switch 15"))
        );
        Ok(())
    }

    #[test]
    fn switch_matrix_profile_and_script_conflicts_are_reported() -> Result<()> {
        let custom = controller_profiles::parse(
            r#"{
                "schema_version": 1,
                "id": "custom",
                "system": "spike3",
                "rom_family": ["acdr_087h"],
                "controller": "vpmu",
                "api_profile": "vpm-compatible",
                "ranges": { "switch": [1, 101], "driver": [1, 27], "lamp": [1, 960] },
                "switch_matrix": {
                    "system": "spike3",
                    "sources": ["test source"],
                    "entries": [
                        { "number": 11, "role": "eos", "source": "test source" },
                        { "number": 12, "role": "trough", "source": "test source" }
                    ]
                },
                "rest_switches": [
                    { "number": 11, "role": "trough", "source": "test source" },
                    { "number": 12, "role": "trough", "polarity": "false", "source": "test source" },
                    { "number": 13, "role": "rest", "polarity": "true", "source": "test source" }
                ],
                "sources": ["test source"]
            }"#,
        )?;
        let script = "Option Explicit\r\nConst cGameName = \"acdr_087h\"\r\n\
Const SW_EOS_A = 11\r\nConst SW_EOS_B = 11\r\nConst SW_OTHER = 12\r\n\
Sub Init()\r\n  Set Controller = CreateObject(\"VPMU.Controller\")\r\n\
  Controller.Switch(12) = True\r\n  Controller.Switch(13) = False\r\nEnd Sub\r\n\
Sub HandlerA()\r\n  Controller.Switch(11) = True\r\nEnd Sub\r\n\
Sub HandlerB()\r\n  Controller.Switch(11) = False\r\nEnd Sub\r\n";
        let path = table(script)?;
        let report = audit(&path, Some(&custom))?;
        let rules = rules(&report);
        assert!(rules.contains(&"switch-matrix-role-conflict"), "{rules:?}");
        assert!(rules.contains(&"switch-matrix-alias-conflict"), "{rules:?}");
        assert!(
            rules.contains(&"switch-matrix-handler-conflict"),
            "{rules:?}"
        );
        assert!(
            rules.contains(&"rest-switch-polarity-contradiction"),
            "{rules:?}"
        );
        assert!(report.findings.iter().any(|finding| finding.rule
            == "rest-switch-polarity-contradiction"
            && finding.message.contains("switch 12")));
        Ok(())
    }

    #[test]
    fn shooter_lane_rules_detect_range_and_coil_only_switches() -> Result<()> {
        let script = "Option Explicit\r\nConst cGameName = \"acdr_087h\"\r\n\
Sub Init()\r\n  Set Controller = CreateObject(\"VPMU.Controller\")\r\n\
  SolCallback(3) = \"SolFire\"\r\nEnd Sub\r\n\
Sub SolFire(enabled)\r\nEnd Sub\r\n\
Sub ShooterLane_Hit()\r\n  Controller.Switch(200) = True\r\n\
  Controller.Switch(3) = True\r\nEnd Sub\r\n";
        let path = table(script)?;
        let report = audit(&path, Some(&profile()))?;
        let rules = rules(&report);
        assert!(rules.contains(&"shooter-lane-switch-range"), "{rules:?}");
        assert!(
            rules.contains(&"shooter-lane-switch-coil-lamp"),
            "{rules:?}"
        );
        assert!(
            report
                .findings
                .iter()
                .any(|finding| finding.rule == "shooter-lane-switch-coil-lamp"
                    && finding.severity == "info"
                    && finding.message.contains("coil/driver"))
        );
        Ok(())
    }

    #[test]
    fn missing_handlers_switches_coils_and_signature_notes_are_reported() -> Result<()> {
        let script = "Option Explicit\r\nConst cGameName = \"acdr_087h\"\r\n\
Sub Init()\r\n  Set Controller = CreateObject(\"VPMU.Controller\")\r\n\
  SolCallback(5) = \"MissingCallback\"\r\n  SolCallback(6) = \"\"\r\n\
  Controller.Switch(30) = Controller.Switch(30)\r\nEnd Sub\r\n\
Sub SolAutoPlunger(p, e)\r\nEnd Sub\r\n";
        let path = table(script)?;
        let report = audit(&path, Some(&profile()))?;
        let rules = rules(&report);
        assert!(rules.contains(&"missing-handler"), "{rules:?}");
        // The self-assignment counts as a literal True/False? No: RHS is not
        // literal, so missing-switch-assignment still fires.
        assert!(rules.contains(&"missing-switch-assignment"), "{rules:?}");
        assert!(rules.contains(&"missing-coil-handler"), "{rules:?}");
        assert!(rules.contains(&"signature-note"), "{rules:?}");
        Ok(())
    }

    #[test]
    fn exclude_and_severity_overrides_filter_findings_and_summary() -> Result<()> {
        let script = "Option Explicit\r\nConst cGameName = \"acdr_087h\"\r\n\
Sub Init()\r\n  Set Controller = CreateObject(\"VPMU.Controller\")\r\n\
  FrameTimer.Interval = -1\r\nEnd Sub\r\n";
        let path = table(script)?;
        let options = AuditOptions {
            excluded: BTreeSet::from(["missing-slam-handler".to_string()]),
            severity_overrides: BTreeMap::from([
                ("missing-tilt-handler".to_string(), "info".to_string()),
                ("frametimer-per-frame".to_string(), "off".to_string()),
            ]),
        };
        options.validate()?;
        let report = audit_with(&path, Some(&profile()), &options)?;
        assert!(
            report
                .findings
                .iter()
                .all(|finding| finding.rule != "missing-slam-handler"
                    && finding.rule != "frametimer-per-frame")
        );
        assert!(
            report
                .findings
                .iter()
                .any(|finding| finding.rule == "missing-tilt-handler"
                    && finding.severity == "info")
        );
        assert!(report.summary.excluded >= 2, "{:?}", report.summary);
        assert_eq!(report.summary.total, report.findings.len());
        Ok(())
    }
}
