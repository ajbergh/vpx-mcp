//! Phase D: typed rules IR and deterministic VBScript generation.
//!
//! The rules document maps one event to ordered actions. Event names are
//! unique, so the generated module has a single owner for each event and can
//! be extended by hardware and sound modules without duplicate handlers.
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, fs, io::Write, path::PathBuf};

pub const MAX_RULES_BYTES: u64 = 512 * 1024;
const MAX_EVENTS: usize = 4096;
const MAX_RULES: usize = 16_384;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RulesDoc {
    pub schema_version: u32,
    #[serde(default = "default_balls")]
    pub balls: u32,
    #[serde(default = "default_skill_shot_award")]
    pub skill_shot_award: u32,
    #[serde(default)]
    pub modes: Vec<Mode>,
    #[serde(default)]
    pub combos: Vec<Combo>,
    #[serde(default)]
    pub events: Vec<EventRule>,
}

fn default_balls() -> u32 {
    3
}

fn default_skill_shot_award() -> u32 {
    1000
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mode {
    pub id: String,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    #[serde(default = "default_multiplier")]
    pub scoring_multiplier: f32,
}

fn default_multiplier() -> f32 {
    1.0
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Combo {
    pub id: String,
    pub award: u32,
    pub window_ms: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventRule {
    pub event: String,
    #[serde(default)]
    pub rules: Vec<Rule>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub id: String,
    #[serde(default)]
    pub award: u32,
    #[serde(default)]
    pub start_mode: Option<String>,
    #[serde(default)]
    pub stop_mode: Option<String>,
    #[serde(default)]
    pub add_balls: u32,
    #[serde(default)]
    pub lock_ball: bool,
    #[serde(default)]
    pub unlock_ball: bool,
    #[serde(default)]
    pub skill_shot: bool,
    #[serde(default)]
    pub combo: Option<String>,
}

fn safe_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

fn safe_event(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

pub const RESERVED_EVENTS: [&str; 7] = [
    "rulesinit",
    "rulestick",
    "rulesonevent",
    "rulesnewball",
    "rulesballserved",
    "rulesballdrained",
    "rulesmodemultiplier",
];

fn validate(doc: &RulesDoc) -> Result<()> {
    if doc.schema_version != 1 {
        bail!("unsupported rules schema_version");
    }
    if !(1..=10).contains(&doc.balls) {
        bail!("balls must be between 1 and 10");
    }
    if doc.skill_shot_award == 0 {
        bail!("skill_shot_award must be at least 1");
    }
    if doc.events.len() > MAX_EVENTS {
        bail!("events exceed the {MAX_EVENTS}-entry limit");
    }
    let mut mode_ids = BTreeSet::new();
    for mode in &doc.modes {
        if !safe_identifier(&mode.id) {
            bail!(
                "mode id '{}' must use ASCII letters, digits or '_'",
                mode.id
            );
        }
        if !mode_ids.insert(mode.id.to_ascii_lowercase()) {
            bail!("duplicate mode id '{}'", mode.id);
        }
        if !mode.scoring_multiplier.is_finite() || !(0.0..=100.0).contains(&mode.scoring_multiplier)
        {
            bail!(
                "mode '{}' scoring_multiplier must be between 0 and 100",
                mode.id
            );
        }
        if mode.timeout_ms == Some(0) {
            bail!("mode '{}' timeout_ms must be greater than 0", mode.id);
        }
    }
    let mut combo_ids = BTreeSet::new();
    for combo in &doc.combos {
        if !safe_identifier(&combo.id) {
            bail!(
                "combo id '{}' must use ASCII letters, digits or '_'",
                combo.id
            );
        }
        if !combo_ids.insert(combo.id.to_ascii_lowercase()) {
            bail!("duplicate combo id '{}'", combo.id);
        }
        if combo.award == 0 {
            bail!("combo '{}' award must be at least 1", combo.id);
        }
        if combo.window_ms == 0 {
            bail!("combo '{}' window_ms must be greater than 0", combo.id);
        }
    }
    let mut event_names = BTreeSet::new();
    let mut rule_ids = BTreeSet::new();
    let mut started_modes = BTreeSet::new();
    let mut total_rules = 0usize;
    for entry in &doc.events {
        if !safe_event(&entry.event) {
            bail!(
                "event '{}' must use ASCII letters, digits or '_'",
                entry.event
            );
        }
        if RESERVED_EVENTS.contains(&entry.event.to_ascii_lowercase().as_str()) {
            bail!("event '{}' is reserved by the rules module", entry.event);
        }
        if !event_names.insert(entry.event.to_ascii_lowercase()) {
            bail!(
                "duplicate event '{}'; one owner per event is required",
                entry.event
            );
        }
        if entry.rules.is_empty() {
            bail!("event '{}' must declare at least one rule", entry.event);
        }
        for rule in &entry.rules {
            total_rules += 1;
            if !safe_identifier(&rule.id) {
                bail!(
                    "rule id '{}' must use ASCII letters, digits or '_'",
                    rule.id
                );
            }
            if !rule_ids.insert(rule.id.to_ascii_lowercase()) {
                bail!("duplicate rule id '{}'", rule.id);
            }
            if let Some(mode) = &rule.start_mode {
                if !mode_ids.contains(&mode.to_ascii_lowercase()) {
                    bail!("rule '{}' starts unknown mode '{mode}'", rule.id);
                }
                started_modes.insert(mode.to_ascii_lowercase());
            }
            if let Some(mode) = &rule.stop_mode
                && !mode_ids.contains(&mode.to_ascii_lowercase())
            {
                bail!("rule '{}' stops unknown mode '{mode}'", rule.id);
            }
            if let (Some(start), Some(stop)) = (&rule.start_mode, &rule.stop_mode)
                && start.eq_ignore_ascii_case(stop)
            {
                bail!(
                    "rule '{}' cannot start and stop the same mode '{start}'",
                    rule.id
                );
            }
            if let Some(combo) = &rule.combo
                && !combo_ids.contains(&combo.to_ascii_lowercase())
            {
                bail!("rule '{}' references unknown combo '{combo}'", rule.id);
            }
        }
    }
    for entry in &doc.events {
        for rule in &entry.rules {
            if let Some(mode) = &rule.stop_mode
                && !started_modes.contains(&mode.to_ascii_lowercase())
            {
                bail!("rule '{}' stops mode '{mode}' that no rule starts", rule.id);
            }
        }
    }
    if total_rules > MAX_RULES {
        bail!("rules exceed the {MAX_RULES}-entry limit");
    }
    Ok(())
}

fn mode_var(id: &str) -> String {
    format!("RulesMode_{}", id.to_ascii_lowercase())
}

fn mode_remaining_var(id: &str) -> String {
    format!("RulesModeRemaining_{}", id.to_ascii_lowercase())
}

fn combo_var(id: &str) -> String {
    format!("RulesCombo_{}", id.to_ascii_lowercase())
}

fn combo_remaining_var(id: &str) -> String {
    format!("RulesComboRemaining_{}", id.to_ascii_lowercase())
}

pub fn generate(doc: &RulesDoc) -> Result<String> {
    validate(doc)?;
    let mut script = String::new();
    script.push_str(
        "' Generated by vpx-mcp rules compiler. Deterministic typed rules module.\r\n\
         ' Host contract: call RulesInit once, RulesNewBall at each ball start,\r\n\
         ' RulesTick(elapsedMs) periodically and RulesOnEvent(eventName) for events.\r\n\
         ' Action order per rule: mode start/stop, award, combo, skill shot, balls, locks.\r\n\
         ' This module declares its own globals; do not include it inside Option Explicit scope.\r\n\
         Option Explicit\r\n\r\n\
         Dim RulesScore\r\n\
         Dim RulesBallsRemaining\r\n\
         Dim RulesBallsInPlay\r\n\
         Dim RulesBallsLocked\r\n\
         Dim RulesSkillShotActive\r\n",
    );
    for mode in &doc.modes {
        script.push_str(&format!("Dim {}\r\n", mode_var(&mode.id)));
        script.push_str(&format!("Dim {}\r\n", mode_remaining_var(&mode.id)));
    }
    for combo in &doc.combos {
        script.push_str(&format!("Dim {}\r\n", combo_var(&combo.id)));
        script.push_str(&format!("Dim {}\r\n", combo_remaining_var(&combo.id)));
    }
    script.push_str(&format!(
        "\r\nSub RulesInit()\r\n\
         \x20   RulesScore = 0\r\n\
         \x20   RulesBallsRemaining = {}\r\n\
         \x20   RulesBallsInPlay = 0\r\n\
         \x20   RulesBallsLocked = 0\r\n\
         \x20   RulesSkillShotActive = True\r\n",
        doc.balls
    ));
    for mode in &doc.modes {
        script.push_str(&format!(
            "    {} = False\r\n    {} = 0\r\n",
            mode_var(&mode.id),
            mode_remaining_var(&mode.id)
        ));
    }
    for combo in &doc.combos {
        script.push_str(&format!(
            "    {} = False\r\n    {} = 0\r\n",
            combo_var(&combo.id),
            combo_remaining_var(&combo.id)
        ));
    }
    script.push_str("End Sub\r\n\r\n");

    script.push_str(
        "Sub RulesNewBall()\r\n    RulesSkillShotActive = True\r\nEnd Sub\r\n\r\n\
         Sub RulesBallServed()\r\n\
         \x20   If RulesBallsRemaining > 0 Then\r\n\
         \x20       RulesBallsRemaining = RulesBallsRemaining - 1\r\n\
         \x20       RulesBallsInPlay = RulesBallsInPlay + 1\r\n\
         \x20   End If\r\n\
         End Sub\r\n\r\n\
         Sub RulesBallDrained()\r\n\
         \x20   If RulesBallsInPlay > 0 Then RulesBallsInPlay = RulesBallsInPlay - 1\r\n\
         End Sub\r\n\r\n",
    );

    script.push_str("Function RulesModeMultiplier()\r\n    RulesModeMultiplier = 1\r\n");
    for mode in &doc.modes {
        if (mode.scoring_multiplier - 1.0).abs() > f32::EPSILON {
            script.push_str(&format!(
                "    If {} Then RulesModeMultiplier = RulesModeMultiplier * {}\r\n",
                mode_var(&mode.id),
                mode.scoring_multiplier
            ));
        }
    }
    script.push_str("End Function\r\n\r\n");

    script.push_str("Sub RulesTick(ByVal elapsedMs)\r\n");
    for mode in &doc.modes {
        if mode.timeout_ms.is_some() {
            let var = mode_var(&mode.id);
            let remaining = mode_remaining_var(&mode.id);
            script.push_str(&format!(
                "    If {var} Then\r\n\
                 \x20       {remaining} = {remaining} - elapsedMs\r\n\
                 \x20       If {remaining} <= 0 Then\r\n\
                 \x20           {var} = False\r\n\
                 \x20           {remaining} = 0\r\n\
                 \x20       End If\r\n\
                 \x20   End If\r\n"
            ));
        }
    }
    for combo in &doc.combos {
        let var = combo_var(&combo.id);
        let remaining = combo_remaining_var(&combo.id);
        script.push_str(&format!(
            "    If {var} Then\r\n\
             \x20       {remaining} = {remaining} - elapsedMs\r\n\
             \x20       If {remaining} <= 0 Then\r\n\
             \x20           {var} = False\r\n\
             \x20           {remaining} = 0\r\n\
             \x20       End If\r\n\
             \x20   End If\r\n"
        ));
    }
    script.push_str("End Sub\r\n\r\n");

    script.push_str(
        "Sub RulesOnEvent(ByVal eventName)\r\n\
         \x20   Select Case LCase(eventName)\r\n",
    );
    for entry in &doc.events {
        script.push_str(&format!(
            "        Case \"{}\"\r\n",
            entry.event.to_ascii_lowercase()
        ));
        for rule in &entry.rules {
            if let Some(mode) = &rule.start_mode {
                let mode_def = doc
                    .modes
                    .iter()
                    .find(|candidate| candidate.id.eq_ignore_ascii_case(mode))
                    .expect("validated mode");
                script.push_str(&format!(
                    "            {} = True\r\n            {} = {}\r\n",
                    mode_var(&mode_def.id),
                    mode_remaining_var(&mode_def.id),
                    mode_def.timeout_ms.unwrap_or(0)
                ));
            }
            if let Some(mode) = &rule.stop_mode {
                let mode_def = doc
                    .modes
                    .iter()
                    .find(|candidate| candidate.id.eq_ignore_ascii_case(mode))
                    .expect("validated mode");
                script.push_str(&format!(
                    "            {} = False\r\n            {} = 0\r\n",
                    mode_var(&mode_def.id),
                    mode_remaining_var(&mode_def.id)
                ));
            }
            if rule.award > 0 {
                script.push_str(&format!(
                    "            RulesScore = RulesScore + {} * RulesModeMultiplier()\r\n",
                    rule.award
                ));
            }
            if let Some(combo_id) = &rule.combo {
                let combo = doc
                    .combos
                    .iter()
                    .find(|combo| combo.id.eq_ignore_ascii_case(combo_id))
                    .expect("validated combo");
                let active = combo_var(&combo.id);
                let remaining = combo_remaining_var(&combo.id);
                script.push_str(&format!(
                    "            If {active} Then\r\n\
                     \x20               RulesScore = RulesScore + {} * RulesModeMultiplier()\r\n\
                     \x20               {remaining} = {}\r\n\
                     \x20           Else\r\n\
                     \x20               {active} = True\r\n\
                     \x20               {remaining} = {}\r\n\
                     \x20           End If\r\n",
                    combo.award, combo.window_ms, combo.window_ms
                ));
            }
            if rule.skill_shot {
                script.push_str(&format!(
                    "            If RulesSkillShotActive Then\r\n\
                     \x20               RulesSkillShotActive = False\r\n\
                     \x20               RulesScore = RulesScore + {} * RulesModeMultiplier()\r\n\
                     \x20           End If\r\n",
                    doc.skill_shot_award
                ));
            }
            if rule.add_balls > 0 {
                script.push_str(&format!(
                    "            RulesBallsInPlay = RulesBallsInPlay + {}\r\n",
                    rule.add_balls
                ));
            }
            if rule.lock_ball {
                script.push_str(
                    "            If RulesBallsInPlay > 0 Then\r\n\
                     \x20               RulesBallsInPlay = RulesBallsInPlay - 1\r\n\
                     \x20               RulesBallsLocked = RulesBallsLocked + 1\r\n\
                     \x20           End If\r\n",
                );
            }
            if rule.unlock_ball {
                script.push_str(
                    "            If RulesBallsLocked > 0 Then\r\n\
                     \x20               RulesBallsLocked = RulesBallsLocked - 1\r\n\
                     \x20               RulesBallsInPlay = RulesBallsInPlay + 1\r\n\
                     \x20           End If\r\n",
                );
            }
        }
    }
    script.push_str(
        "        Case Else\r\n\
         \x20           ' Unknown events are ignored.\r\n\
         \x20   End Select\r\n\
         End Sub\r\n",
    );
    Ok(script)
}

#[derive(Debug, Serialize)]
struct Report {
    schema_version: u32,
    status: &'static str,
    events: usize,
    rules: usize,
    modes: usize,
    combos: usize,
    output: String,
    bytes: usize,
    note: &'static str,
}

struct Options {
    rules: PathBuf,
    out: PathBuf,
}

fn parse_args(args: Vec<std::ffi::OsString>) -> Result<Options> {
    let mut args = args.into_iter();
    let mut rules = None;
    let mut out = None;
    while let Some(value) = args.next() {
        let text = value
            .into_string()
            .map_err(|_| anyhow::anyhow!("arguments must be Unicode"))?;
        let flag = match text.as_str() {
            "--rules" => "--rules",
            "--out" => "--out",
            other => bail!("unknown option {other}"),
        };
        let value = args
            .next()
            .and_then(|value| value.into_string().ok())
            .with_context(|| format!("{flag} requires a value"))?;
        match flag {
            "--rules" => {
                if rules.replace(PathBuf::from(value)).is_some() {
                    bail!("--rules may be supplied once");
                }
            }
            _ => {
                if out.replace(PathBuf::from(value)).is_some() {
                    bail!("--out may be supplied once");
                }
            }
        }
    }
    Ok(Options {
        rules: rules.context("--rules is required")?,
        out: out.context("--out is required")?,
    })
}

pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    let options = match parse_args(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_RULES_COMPILE_INVALID_INPUT: {error}");
            return 2;
        }
    };
    if let Ok(metadata) = fs::metadata(&options.rules)
        && metadata.len() > MAX_RULES_BYTES
    {
        eprintln!("VPX_RULES_COMPILE_INVALID_INPUT: rules file exceeds the 512 KiB limit");
        return 2;
    }
    let bytes = match fs::read(&options.rules) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("VPX_RULES_COMPILE_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let doc: RulesDoc = match serde_json::from_slice(&bytes) {
        Ok(doc) => doc,
        Err(error) => {
            eprintln!("VPX_RULES_COMPILE_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let script = match generate(&doc) {
        Ok(script) => script,
        Err(error) => {
            eprintln!("VPX_RULES_COMPILE_INVALID_INPUT: {error}");
            return 2;
        }
    };
    if options.out.is_dir() {
        eprintln!(
            "VPX_RULES_COMPILE_INVALID_INPUT: output path {} is a directory",
            options.out.display()
        );
        return 2;
    }
    if let Some(parent) = options.out.parent()
        && !parent.as_os_str().is_empty()
        && !parent.is_dir()
    {
        eprintln!(
            "VPX_RULES_COMPILE_INVALID_INPUT: output directory {} does not exist",
            parent.display()
        );
        return 2;
    }
    if options.out.exists() {
        eprintln!(
            "VPX_RULES_COMPILE_OUTPUT_ERROR: {} already exists",
            options.out.display()
        );
        return 4;
    }
    let mut file = match fs::File::create_new(&options.out) {
        Ok(file) => file,
        Err(error) => {
            eprintln!("VPX_RULES_COMPILE_OUTPUT_ERROR: {error}");
            return 4;
        }
    };
    if let Err(error) = file
        .write_all(script.as_bytes())
        .and_then(|()| file.sync_all())
    {
        let _ = fs::remove_file(&options.out);
        eprintln!("VPX_RULES_COMPILE_OUTPUT_ERROR: {error}");
        return 4;
    }
    let report = Report {
        schema_version: 1,
        status: "compiled",
        events: doc.events.len(),
        rules: doc.events.iter().map(|entry| entry.rules.len()).sum(),
        modes: doc.modes.len(),
        combos: doc.combos.len(),
        output: options.out.display().to_string(),
        bytes: script.len(),
        note: "Static VBScript rules module only. No table or player was launched.",
    };
    let text = match serde_json::to_vec_pretty(&report) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("VPX_RULES_COMPILE_OUTPUT_ERROR: {error}");
            return 4;
        }
    };
    let mut stdout = std::io::stdout().lock();
    if let Err(error) = stdout
        .write_all(&text)
        .and_then(|()| stdout.write_all(b"\n"))
        .and_then(|()| stdout.flush())
    {
        eprintln!("VPX_RULES_COMPILE_OUTPUT_ERROR: {error}");
        return 4;
    }
    0
}
