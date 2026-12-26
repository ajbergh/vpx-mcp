//! Phase 11 (lightmap slice): CinemaGI lighting plans, the generated
//! `GcBindAll` block and static audits for baked-light tables.
//!
//! A plan is one table of facts for a baked-light table: the lamp binds (key,
//! kind, lamp numbers, linear colour, trim, fades), the part, air and lens
//! layers and the table lights a bake produced. The coordinator checks the plan
//! against the limits and the silent failure modes of the table-independent
//! `CinemaGI.vbs` runtime script (256 lamp slots, 64 part or shell layers per
//! lamp, 4 air sheets and 4 lenses per lamp, 1001 table lights, one bind per
//! key), audits the binds against the manual's lamp table and emits the
//! deterministic `Sub GcBindAll()` block the host script pastes. With
//! `--host-script` it also lints the host table script for the rules that only
//! fail at run time: `Controller.ChangedLamps` read once, the required CinemaGI
//! calls and `GcApply` after the options were set.
//!
//! The bake itself — Blender Cycles and LuxCore renders, VLM's importer, the
//! in-VPX looks — stays outside this checkout: a plan, a generated block and a
//! lexical host-script check are not a render, a lit frame or a player session.
use crate::change_plan::sha;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
};

const MAX_REQUEST_BYTES: u64 = 256 * 1024;
const MAX_HOST_SCRIPT_BYTES: u64 = 8 * 1024 * 1024;
const MAX_LAMPS: usize = 1024;
const MAX_LAYERS: usize = 4096;
const MAX_MANUAL_ROWS: usize = 4096;
const MAX_EXCEPTIONS: usize = 1024;
const MAX_MANUAL_RANGE: u16 = 1024;
/// `GC_MAXLAMP = 255`: 256 lamp slots (`0..=255`); later binds are refused.
const MAX_BINDS: usize = 256;
/// `GC_MAXPART = 63`: 64 part or shell layers per lamp (`0..=63`).
const MAX_PART_LAYERS_PER_LAMP: usize = 64;
/// `gcWO(255, 3)` / `gcXN(255, 3)`: 4 air sheets and 4 lenses per lamp.
const MAX_AIR_SHEETS_PER_LAMP: usize = 4;
const MAX_LENSES_PER_LAMP: usize = 4;
/// `gcTL(1000)`: 1001 table lights; the next one is refused.
const MAX_TABLE_LIGHTS: usize = 1001;
const MIN_FADE_MS: u32 = 1;
const MAX_FADE_MS: u32 = 60_000;
const MIN_GAIN: f32 = 0.001;
const MAX_GAIN: f32 = 100.0;
/// The audit codes an exception may answer.
const AUDIT_CODES: [&str; 3] = ["manual_not_bound", "bound_not_in_manual", "bound_twice"];

/// A typed CinemaGI lighting plan.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub schema_version: u32,
    pub plan_id: String,
    #[serde(default)]
    pub lamps: Vec<LampBind>,
    #[serde(default)]
    pub parts: Vec<PartLayer>,
    #[serde(default)]
    pub air_sheets: Vec<AirSheet>,
    #[serde(default)]
    pub lenses: Vec<LensLayer>,
    #[serde(default)]
    pub table_lights: Vec<TableLight>,
    /// The manual's lamp table: `lamp` is one number or a range like `63-65`.
    #[serde(default)]
    pub manual_lamps: Vec<ManualLamp>,
    /// Answers to audit lines: one reason per lamp and audit code.
    #[serde(default)]
    pub exceptions: Vec<Exception>,
}

/// What a lamp is; the number is the `kind` argument of `GcBind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Kind 0: one lamp, fixed colour.
    Insert,
    /// Kind 1: an RGB lamp, three lamp numbers, colour computed live.
    Rgb,
    /// Kind 2: a GI string, one lamp, gel colour.
    Gi,
    /// Kind 3: RGB hardware shown in one fixed colour.
    RgbFixed,
}

impl Kind {
    fn number(self) -> u8 {
        match self {
            Kind::Insert => 0,
            Kind::Rgb => 1,
            Kind::Gi => 2,
            Kind::RgbFixed => 3,
        }
    }
    fn is_rgb(self) -> bool {
        matches!(self, Kind::Rgb | Kind::RgbFixed)
    }
    fn live_colour(self) -> bool {
        matches!(self, Kind::Rgb)
    }
}

/// The lamp a bind drives; chooses the default fade times.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LampType {
    LedInsert,
    LedFlasher,
    LedGi,
    /// Old-style bulb.
    Bulb,
}

impl LampType {
    /// Start values in milliseconds (up, down), from the guide's fade table.
    fn fades(self) -> (u32, u32) {
        match self {
            LampType::LedInsert => (20, 55),
            LampType::LedFlasher => (8, 40),
            LampType::LedGi => (35, 90),
            LampType::Bulb => (45, 140),
        }
    }
}

/// What the render itself carries: white is tinted by the script, tinted means
/// the script colour has to stay white.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Bake {
    #[default]
    White,
    Tinted,
}

/// One `GcBind` line and its optional flasher mark.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LampBind {
    /// The lamp's key: the number every layer registers under.
    pub key: u16,
    /// The lamp's name from the manual; emitted as the line's comment.
    pub name: String,
    pub kind: Kind,
    pub lamp_type: LampType,
    /// The lamp numbers that drive this bind (three for RGB kinds).
    pub lamps: Vec<u16>,
    /// The `projector` flasher in the table; absent means `Nothing`.
    #[serde(default)]
    pub projector: Option<String>,
    /// Linear RGB written into `RGB(r,g,b)`; absent means white.
    #[serde(default)]
    pub color: Option<[u8; 3]>,
    #[serde(default = "one")]
    pub trim: f32,
    #[serde(default)]
    pub bake: Bake,
    /// Emits `GcIsFlasher <key>`: the lamp follows flash strength, not output.
    #[serde(default)]
    pub flasher: bool,
    #[serde(default)]
    pub fade_up_ms: Option<u32>,
    #[serde(default)]
    pub fade_down_ms: Option<u32>,
}

/// One `GcPart` line: a layer on a static part, or a mover shell when `gate`
/// names the real part it hides with.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartLayer {
    pub key: u16,
    pub object: String,
    #[serde(default = "one")]
    pub strength: f32,
    #[serde(default)]
    pub gate: Option<String>,
}

/// One `GcAirSheet` line: a faint haze layer for coloured GI.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AirSheet {
    pub key: u16,
    pub object: String,
}

/// One `GcLensAdd` line: the lit insert or pop cap itself.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LensLayer {
    pub key: u16,
    pub object: String,
    #[serde(default = "one")]
    pub strength: f32,
}

/// One `GcTableLight` line: a table light turned down while CinemaGI is on.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableLight {
    pub key: u16,
    pub object: String,
    /// `True` for a GI light, `False` for an insert light.
    #[serde(default)]
    pub gi: bool,
}

/// One row of the manual's lamp table.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManualLamp {
    /// One lamp number or a range, `"21"` or `"63-65"`.
    pub lamp: String,
    pub name: String,
    #[serde(rename = "type")]
    pub lamp_kind: String,
}

/// One answer to an audit line.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Exception {
    pub lamp: u16,
    /// One of `manual_not_bound`, `bound_not_in_manual`, `bound_twice`.
    pub code: String,
    pub reason: String,
}

fn one() -> f32 {
    1.0
}

/// Validates the plan, audits it and emits the bind block. Host-script issues
/// are appended to the same list; `--host-script` is optional.
pub fn evaluate(plan: &Plan, plan_sha256: &str, host: Option<&HostSource>) -> Result<Report> {
    validate(plan)?;
    let mut issues: Vec<Issue> = Vec::new();
    let mut advisories: Vec<Advisory> = Vec::new();
    if plan.lamps.len() > MAX_BINDS {
        issues.push(Issue {
            code: "too_many_binds",
            message: format!(
                "{} lamp binds: CinemaGI.vbs holds {MAX_BINDS} lamp slots (GC_MAXLAMP = 255) and refuses the rest as bad lines",
                plan.lamps.len()
            ),
            ids: Vec::new(),
        });
    }
    let mut seen_keys: BTreeMap<u16, usize> = BTreeMap::new();
    for (index, lamp) in plan.lamps.iter().enumerate() {
        if let Some(first) = seen_keys.get(&lamp.key) {
            issues.push(Issue {
                code: "duplicate_key",
                message: format!(
                    "key {} is bound twice (binds {first} and {index}): GcBind refuses the second bind, so every layer of that key drives the first lamp",
                    lamp.key
                ),
                ids: vec![lamp.key.to_string()],
            });
        } else {
            seen_keys.insert(lamp.key, index);
        }
        if lamp.kind.is_rgb() && lamp.lamps.len() < 3 {
            issues.push(Issue {
                code: "rgb_needs_three_lamps",
                message: format!(
                    "lamp {} is kind {} with {} lamp number(s): GcBind silently turns it into a single-lamp fixed-colour bind",
                    lamp.key,
                    label_kind(lamp.kind),
                    lamp.lamps.len()
                ),
                ids: vec![lamp.key.to_string()],
            });
        }
        if !lamp.kind.is_rgb() && lamp.lamps.len() > 1 {
            issues.push(Issue {
                code: "extra_lamps_ignored",
                message: format!(
                    "lamp {} lists {} lamp numbers, but kind {} drives one lamp and GcBind keeps only the first",
                    lamp.key,
                    lamp.lamps.len(),
                    label_kind(lamp.kind)
                ),
                ids: vec![lamp.key.to_string()],
            });
        }
        let mut numbers: BTreeSet<u16> = BTreeSet::new();
        for number in &lamp.lamps {
            if !numbers.insert(*number) {
                issues.push(Issue {
                    code: "duplicate_lamp_number",
                    message: format!(
                        "lamp {} lists lamp number {number} more than once",
                        lamp.key
                    ),
                    ids: vec![lamp.key.to_string(), number.to_string()],
                });
            }
        }
        if lamp.kind.live_colour()
            && let Some(colour) = lamp.color
            && colour != [255, 255, 255]
        {
            issues.push(Issue {
                code: "rgb_colour_is_live",
                message: format!(
                    "lamp {} is kind rgb: its colour is computed from the three lamp levels and {} is replaced at the first lit level; use kind rgb_fixed for one fixed colour",
                    lamp.key,
                    rgb_text(colour)
                ),
                ids: vec![lamp.key.to_string()],
            });
        }
        let script_tints = lamp.kind.live_colour() || colour_of(lamp) != [255, 255, 255];
        if lamp.bake == Bake::Tinted && script_tints {
            issues.push(Issue {
                code: "double_tint",
                message: format!(
                    "lamp {} is baked tinted and CinemaGI tints it as well: tint once — bake white and tint in the bind, or bake the colour and keep the bind white",
                    lamp.key
                ),
                ids: vec![lamp.key.to_string()],
            });
        }
        if !lamp.kind.live_colour()
            && lamp.bake == Bake::White
            && deep_colour(colour_of(lamp))
            && lamp.trim < 1.5
        {
            advisories.push(Advisory {
                code: "deep_colour_low_trim",
                message: format!(
                    "lamp {} tints a white bake with a deep colour at trim {}: a deep gel cuts most of a white bake's light — the guide fitted red and blue GI trims of 3.4 to 4.0 against a white string at 0.8",
                    lamp.key,
                    g(lamp.trim)
                ),
            });
        }
    }
    let bound: BTreeSet<u16> = seen_keys.keys().copied().collect();
    let mut shared: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut part_counts: BTreeMap<u16, usize> = BTreeMap::new();
    for part in &plan.parts {
        *part_counts.entry(part.key).or_insert(0) += 1;
        if !bound.contains(&part.key) {
            issues.push(Issue {
                code: "unbound_layer_key",
                message: format!(
                    "GcPart {} {} names key {} which no GcBind drives: GcSlot logs 'no lamp bound for key {}' and the layer stays dark",
                    part.key, part.object, part.key, part.key
                ),
                ids: vec![part.key.to_string(), part.object.clone()],
            });
        }
        shared
            .entry(part.object.as_str())
            .or_default()
            .push(format!("GcPart {}", part.key));
    }
    for (key, count) in &part_counts {
        if *count > MAX_PART_LAYERS_PER_LAMP {
            issues.push(Issue {
                code: "too_many_part_layers",
                message: format!(
                    "key {key} has {count} part layers: CinemaGI.vbs holds {MAX_PART_LAYERS_PER_LAMP} per lamp (GC_MAXPART = 63) and refuses the rest",
                ),
                ids: vec![key.to_string()],
            });
        }
    }
    let mut sheet_counts: BTreeMap<u16, usize> = BTreeMap::new();
    for sheet in &plan.air_sheets {
        *sheet_counts.entry(sheet.key).or_insert(0) += 1;
        if !bound.contains(&sheet.key) {
            issues.push(Issue {
                code: "unbound_layer_key",
                message: format!(
                    "GcAirSheet {} {} names key {} which no GcBind drives: GcSlot logs 'no lamp bound for key {}' and the sheet stays dark",
                    sheet.key, sheet.object, sheet.key, sheet.key
                ),
                ids: vec![sheet.key.to_string(), sheet.object.clone()],
            });
        }
        shared
            .entry(sheet.object.as_str())
            .or_default()
            .push(format!("GcAirSheet {}", sheet.key));
    }
    for (key, count) in &sheet_counts {
        if *count > MAX_AIR_SHEETS_PER_LAMP {
            issues.push(Issue {
                code: "too_many_air_sheets",
                message: format!(
                    "key {key} has {count} air sheets: CinemaGI.vbs holds {MAX_AIR_SHEETS_PER_LAMP} per lamp and refuses the rest",
                ),
                ids: vec![key.to_string()],
            });
        }
    }
    let mut lens_counts: BTreeMap<u16, usize> = BTreeMap::new();
    for lens in &plan.lenses {
        *lens_counts.entry(lens.key).or_insert(0) += 1;
        if !bound.contains(&lens.key) {
            issues.push(Issue {
                code: "unbound_layer_key",
                message: format!(
                    "GcLensAdd {} {} names key {} which no GcBind drives: GcSlot logs 'no lamp bound for key {}' and the lens stays dark",
                    lens.key, lens.object, lens.key, lens.key
                ),
                ids: vec![lens.key.to_string(), lens.object.clone()],
            });
        }
        shared
            .entry(lens.object.as_str())
            .or_default()
            .push(format!("GcLensAdd {}", lens.key));
    }
    for (key, count) in &lens_counts {
        if *count > MAX_LENSES_PER_LAMP {
            issues.push(Issue {
                code: "too_many_lenses",
                message: format!(
                    "key {key} has {count} lenses: CinemaGI.vbs holds {MAX_LENSES_PER_LAMP} per lamp and refuses the rest",
                ),
                ids: vec![key.to_string()],
            });
        }
    }
    for (object, users) in &shared {
        if users.len() > 1 {
            issues.push(Issue {
                code: "shared_layer_object",
                message: format!(
                    "{object} is registered {} times ({}): one object cannot follow two lamps — every frame the last writer wins",
                    users.len(),
                    users.join(", ")
                ),
                ids: users.clone(),
            });
        }
    }
    if plan.table_lights.len() > MAX_TABLE_LIGHTS {
        issues.push(Issue {
            code: "too_many_table_lights",
            message: format!(
                "{} table lights: CinemaGI.vbs holds {MAX_TABLE_LIGHTS} and refuses the rest",
                plan.table_lights.len()
            ),
            ids: Vec::new(),
        });
    }
    let mut light_objects: BTreeSet<&str> = BTreeSet::new();
    for light in &plan.table_lights {
        if !bound.contains(&light.key) {
            issues.push(Issue {
                code: "unbound_table_light_key",
                message: format!(
                    "GcTableLight {} {} names key {} which no GcBind drives, so no lens of that lamp can ever replace it",
                    light.key, light.object, light.key
                ),
                ids: vec![light.key.to_string(), light.object.clone()],
            });
        }
        if !light_objects.insert(light.object.as_str()) {
            issues.push(Issue {
                code: "duplicate_table_light",
                message: format!("table light {} is registered more than once", light.object),
                ids: vec![light.object.clone()],
            });
        }
    }
    // The manual's lamp table against the binds: the static half of the
    // guide's lamp audit (its third column comes from a real play log).
    let mut manual: BTreeMap<u16, String> = BTreeMap::new();
    for row in &plan.manual_lamps {
        let label = format!("{} ({})", row.name, row.lamp_kind);
        for number in manual_numbers(row)? {
            manual.entry(number).or_insert_with(|| label.clone());
        }
    }
    let mut uses: BTreeMap<u16, usize> = BTreeMap::new();
    for lamp in &plan.lamps {
        // One lamp number counts once per bind, as the reference audit does.
        let numbers: BTreeSet<u16> = lamp.lamps.iter().copied().collect();
        for number in numbers {
            *uses.entry(number).or_insert(0) += 1;
        }
    }
    let mut audit: Vec<(&'static str, u16, String)> = Vec::new();
    for (number, label) in &manual {
        if !uses.contains_key(number) {
            audit.push((
                "manual_not_bound",
                *number,
                format!(
                    "lamp {number} ({label}) is in the manual lamp table and no bind drives it"
                ),
            ));
        }
    }
    for (number, count) in &uses {
        if !manual.is_empty() && !manual.contains_key(number) {
            audit.push((
                "bound_not_in_manual",
                *number,
                format!("lamp {number} is bound and the manual lamp table does not list it"),
            ));
        }
        if *count > 1 {
            audit.push((
                "bound_twice",
                *number,
                format!(
                    "lamp {number} is in {count} binds: one lamp drives every bind it appears in"
                ),
            ));
        }
    }
    let mut used_exceptions: BTreeSet<usize> = BTreeSet::new();
    for (code, number, message) in audit {
        let answer = plan
            .exceptions
            .iter()
            .enumerate()
            .find(|(index, exception)| {
                !used_exceptions.contains(index)
                    && exception.lamp == number
                    && exception.code == code
            });
        match answer {
            Some((index, _)) => {
                used_exceptions.insert(index);
            }
            None => issues.push(Issue {
                code,
                message,
                ids: vec![number.to_string()],
            }),
        }
    }
    let applied_exceptions: Vec<Exception> = plan
        .exceptions
        .iter()
        .enumerate()
        .filter(|(index, _)| used_exceptions.contains(index))
        .map(|(_, exception)| exception.clone())
        .collect();
    let unused_exceptions: Vec<Exception> = plan
        .exceptions
        .iter()
        .enumerate()
        .filter(|(index, _)| !used_exceptions.contains(index))
        .map(|(_, exception)| exception.clone())
        .collect();
    let host_script = match host {
        Some(source) => {
            let (report, host_issues) = lint_host(source);
            issues.extend(host_issues);
            Some(report)
        }
        None => None,
    };
    let script = generate(plan);
    let bind_all = BindBlock {
        sha256: sha(script.as_bytes()),
        lines: script.lines().count(),
        script,
    };
    let counts = Counts {
        binds: plan.lamps.len(),
        flashers: plan.lamps.iter().filter(|lamp| lamp.flasher).count(),
        part_layers: plan.parts.len(),
        mover_shells: plan
            .parts
            .iter()
            .filter(|part| {
                part.gate
                    .as_deref()
                    .is_some_and(|gate| !gate.eq_ignore_ascii_case("nothing"))
            })
            .count(),
        air_sheets: plan.air_sheets.len(),
        lenses: plan.lenses.len(),
        table_lights: plan.table_lights.len(),
        manual_lamps: manual.len(),
        exceptions: plan.exceptions.len(),
        exceptions_applied: applied_exceptions.len(),
    };
    Ok(Report {
        schema_version: 1,
        status: if issues.is_empty() { "pass" } else { "blocked" },
        plan_id: plan.plan_id.clone(),
        plan_sha256: plan_sha256.to_string(),
        counts,
        issues,
        advisories,
        applied_exceptions,
        unused_exceptions,
        bind_all,
        host_script,
        note: NOTE,
    })
}

/// A lower-case word of cleaned VBScript code and the byte offset just past it
/// in the cleaned line.
struct Word {
    text: String,
    end: usize,
}

/// Splits a single physical line into logical VBScript statements separated by
/// `:`, stripping string literal contents (preserving length/positions with
/// spaces) and stopping at `'` comments or statement-leading `Rem` comments.
fn split_statements(line: &str) -> Vec<String> {
    let mut statements = Vec::new();
    let mut current = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    let mut in_string = false;
    let push_if_code = |out: &mut Vec<String>, seg: &mut String| {
        let trimmed = seg.trim_start();
        let first: String = trimmed
            .chars()
            .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
            .collect();
        if !trimmed.is_empty() && !first.eq_ignore_ascii_case("rem") {
            out.push(std::mem::take(seg));
        } else {
            seg.clear();
        }
    };
    while let Some(ch) = chars.next() {
        if in_string {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                } else {
                    in_string = false;
                }
            }
            current.push(' ');
        } else if ch == '"' {
            in_string = true;
            current.push(' ');
        } else if ch == '\'' {
            break;
        } else if ch == ':' {
            push_if_code(&mut statements, &mut current);
        } else {
            current.push(ch);
        }
    }
    push_if_code(&mut statements, &mut current);
    statements
}

/// The words (letters, digits and `_`) of a cleaned line, lower-cased.
fn words(line: &str) -> Vec<Word> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    for (index, ch) in line.char_indices() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            if start.is_none() {
                start = Some(index);
            }
        } else if let Some(from) = start.take() {
            out.push(Word {
                text: line[from..index].to_ascii_lowercase(),
                end: index,
            });
        }
    }
    if let Some(from) = start {
        out.push(Word {
            text: line[from..].to_ascii_lowercase(),
            end: line.len(),
        });
    }
    out
}

/// The option globals a host sets from `Table1.Option`.
const OPTION_GLOBALS: [&str; 7] = [
    "gcopt", "gcgain", "gcflash", "gctab", "gctabgi", "gcair", "gclens",
];

/// Lexical evidence, not a VBScript parser: comments and string literals are
/// stripped, colon-separated statements (including one-line procedures) are
/// split, and procedure headers are tracked so the runtime script's own
/// definitions and its `GcApply` inside `GcInit` are not counted as host calls.
fn lint_host(host: &HostSource) -> (HostReport, Vec<Issue>) {
    let mut definitions: BTreeSet<String> = BTreeSet::new();
    let mut changed_lamps_reads = 0usize;
    let mut gc_init = 0usize;
    let mut gc_frame = 0usize;
    let mut gc_input = 0usize;
    let mut gc_apply = 0usize;
    let mut options_assigned = false;
    let mut current_proc: Option<String> = None;
    let mut code_lines = 0usize;
    for raw in host.source.lines() {
        let statements = split_statements(raw);
        if statements.is_empty() {
            continue;
        }
        code_lines += 1;
        for line in statements {
            let tokens = words(&line);
            if tokens.is_empty() {
                continue;
            }
            if tokens.first().is_some_and(|word| word.text == "end")
                && tokens
                    .get(1)
                    .is_some_and(|word| word.text == "sub" || word.text == "function")
            {
                current_proc = None;
                continue;
            }
            let mut header = 0usize;
            while tokens.get(header).is_some_and(|word| {
                matches!(
                    word.text.as_str(),
                    "public" | "private" | "default" | "static"
                )
            }) {
                header += 1;
            }
            if tokens
                .get(header)
                .is_some_and(|word| word.text == "sub" || word.text == "function")
            {
                if let Some(name) = tokens.get(header + 1) {
                    definitions.insert(name.text.clone());
                    current_proc = Some(name.text.clone());
                }
                continue;
            }
            for word in &tokens {
                match word.text.as_str() {
                    "changedlamps" => changed_lamps_reads += 1,
                    "gcinit" => gc_init += 1,
                    "gcframe" => gc_frame += 1,
                    "gcinput" => gc_input += 1,
                    "gcapply" => {
                        if !matches!(current_proc.as_deref(), Some("gcinit" | "gcapply")) {
                            gc_apply += 1;
                        }
                    }
                    other => {
                        // Option globals are set from host handlers such as
                        // Table1_OptionEvent; the runtime's own procedures and its
                        // module-level init are not host option assignments.
                        let runtime_proc = matches!(
                            current_proc.as_deref(),
                            Some(
                                "gcinit"
                                    | "gcapply"
                                    | "gcframe"
                                    | "gceval"
                                    | "gcshow"
                                    | "gcshowparts"
                                    | "gcgates"
                                    | "gcinput"
                            )
                        );
                        if OPTION_GLOBALS.contains(&other)
                            && current_proc.is_some()
                            && !runtime_proc
                            && line[word.end..].trim_start().starts_with('=')
                        {
                            options_assigned = true;
                        }
                    }
                }
            }
        }
    }
    let definitions_report = HostDefinitions {
        gc_level: definitions.contains("gclevel"),
        gc_bind_all: definitions.contains("gcbindall"),
        gc_follow: definitions.contains("gcfollow"),
    };
    let mut issues = Vec::new();
    if changed_lamps_reads > 1 {
        issues.push(Issue {
            code: "changed_lamps_read_twice",
            message: format!(
                "Controller.ChangedLamps is read {changed_lamps_reads} times: reading it clears it, so every reader gets only part of the changes and lamps randomly stay dark"
            ),
            ids: Vec::new(),
        });
    }
    if gc_init == 0 {
        issues.push(Issue {
            code: "missing_gc_init",
            message: "the host script never calls GcInit: call it once in the table's init, after its lamps exist".into(),
            ids: Vec::new(),
        });
    } else if gc_init > 1 {
        issues.push(Issue {
            code: "gc_init_repeated",
            message: format!("the host script calls GcInit {gc_init} times: it binds the whole plan again, so call it once"),
            ids: Vec::new(),
        });
    }
    if gc_frame == 0 {
        issues.push(Issue {
            code: "missing_gc_frame",
            message: "the host script never calls GcFrame: the baked layers would not ease toward their lamps or follow movers".into(),
            ids: Vec::new(),
        });
    }
    if gc_input == 0 {
        issues.push(Issue {
            code: "missing_gc_input",
            message: "the host script never calls GcInput: lamp levels never reach CinemaGI and every layer stays dark".into(),
            ids: Vec::new(),
        });
    }
    if !definitions_report.gc_level {
        issues.push(Issue {
            code: "missing_gc_level",
            message:
                "the host script defines no GcLevel: CinemaGI.vbs reads every lamp level through it"
                    .into(),
            ids: Vec::new(),
        });
    }
    if !definitions_report.gc_bind_all {
        issues.push(Issue {
            code: "missing_gc_bind_all",
            message:
                "the host script defines no GcBindAll: paste the block --cinemagi-plan generates"
                    .into(),
            ids: Vec::new(),
        });
    }
    if !definitions_report.gc_follow {
        issues.push(Issue {
            code: "missing_gc_follow",
            message: "the host script defines no GcFollow: CinemaGI.vbs calls it once per frame, even when it only copies mover positions".into(),
            ids: Vec::new(),
        });
    }
    if options_assigned && gc_apply == 0 {
        issues.push(Issue {
            code: "options_without_apply",
            message: "the host sets CinemaGI option globals and never calls GcApply: a changed option would not apply until GcInit runs again".into(),
            ids: Vec::new(),
        });
    }
    let report = HostReport {
        path: host.path.clone(),
        sha256: host.sha256.clone(),
        bytes: host.bytes,
        lines: code_lines,
        changed_lamps_reads,
        calls: HostCalls {
            gc_init,
            gc_frame,
            gc_input,
            gc_apply,
        },
        definitions: definitions_report,
        options_assigned,
    };
    (report, issues)
}

/// One blocking finding: the plan cannot be trusted as it stands.
#[derive(Debug, Serialize)]
pub struct Issue {
    pub code: &'static str,
    pub message: String,
    pub ids: Vec<String>,
}

/// A note for the author that does not block: it follows a tuning heuristic,
/// not a rule the runtime enforces.
#[derive(Debug, Serialize)]
pub struct Advisory {
    pub code: &'static str,
    pub message: String,
}

#[derive(Debug, Serialize)]
pub struct Counts {
    pub binds: usize,
    pub flashers: usize,
    pub part_layers: usize,
    pub mover_shells: usize,
    pub air_sheets: usize,
    pub lenses: usize,
    pub table_lights: usize,
    pub manual_lamps: usize,
    pub exceptions: usize,
    pub exceptions_applied: usize,
}

/// The generated `Sub GcBindAll()` block and its digest.
#[derive(Debug, Serialize)]
pub struct BindBlock {
    pub sha256: String,
    pub lines: usize,
    pub script: String,
}

#[derive(Debug, Serialize)]
pub struct HostCalls {
    pub gc_init: usize,
    pub gc_frame: usize,
    pub gc_input: usize,
    pub gc_apply: usize,
}

/// The host-side definitions `CinemaGI.vbs` calls but does not supply.
#[derive(Debug, Serialize)]
pub struct HostDefinitions {
    pub gc_level: bool,
    pub gc_bind_all: bool,
    pub gc_follow: bool,
}

/// What the lexical host-script check saw.
#[derive(Debug, Serialize)]
pub struct HostReport {
    pub path: String,
    pub sha256: String,
    pub bytes: u64,
    pub lines: usize,
    pub changed_lamps_reads: usize,
    pub calls: HostCalls,
    pub definitions: HostDefinitions,
    pub options_assigned: bool,
}

/// A host table script handed to the coordinator.
pub struct HostSource {
    pub path: String,
    pub sha256: String,
    pub bytes: u64,
    pub source: String,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub schema_version: u32,
    /// `pass` when the plan and the optional host script raise no issue.
    pub status: &'static str,
    pub plan_id: String,
    pub plan_sha256: String,
    pub counts: Counts,
    pub issues: Vec<Issue>,
    pub advisories: Vec<Advisory>,
    pub applied_exceptions: Vec<Exception>,
    pub unused_exceptions: Vec<Exception>,
    pub bind_all: BindBlock,
    pub host_script: Option<HostReport>,
    pub note: &'static str,
}

const NOTE: &str = "The plan checks, the generated GcBindAll block and the host-script lint are static: nothing here renders a light, decodes a layer or runs a player. The bake (Blender Cycles, LuxCore, VLM's importer) and the in-VPX checks (the log's '0 bad lines', all-off and all-on looks, a full game) stay manual.";

/// A plan id is a label, not VBScript: it only has to be safe in a comment.
fn plan_identifier(value: &str) -> Result<()> {
    if value.trim().is_empty() || value.len() > 128 {
        bail!("plan_id must be between 1 and 128 characters");
    }
    if !value
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
    {
        bail!("plan_id may only use letters, digits, '.', '_' and '-'");
    }
    Ok(())
}

fn identifier(label: &str, value: &str) -> Result<()> {
    if value.is_empty() || value.len() > 64 {
        bail!("{label} must be between 1 and 64 characters");
    }
    let mut chars = value.chars();
    let first = chars.next().unwrap_or_default();
    if !(first.is_ascii_alphabetic() || first == '_') {
        bail!("{label} '{value}' is not a VBScript identifier: it starts with a letter or '_'");
    }
    if !chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_') {
        bail!("{label} '{value}' is not a VBScript identifier: letters, digits and '_' only");
    }
    Ok(())
}

fn label_text(label: &str, value: &str) -> Result<()> {
    if value.trim().is_empty() || value.len() > 64 {
        bail!("{label} must be between 1 and 64 characters");
    }
    if value.chars().any(|ch| ch.is_control()) {
        bail!("{label} must be a single line of printable text");
    }
    Ok(())
}

fn gain(label: &str, value: f32) -> Result<()> {
    if !value.is_finite() || !(MIN_GAIN..=MAX_GAIN).contains(&value) {
        bail!("{label} {value} is outside {MIN_GAIN}..={MAX_GAIN}");
    }
    Ok(())
}

fn fade(label: &str, value: Option<u32>) -> Result<()> {
    if let Some(ms) = value {
        if !(MIN_FADE_MS..=MAX_FADE_MS).contains(&ms) {
            bail!("{label} {ms} is outside {MIN_FADE_MS}..={MAX_FADE_MS} ms");
        }
    }
    Ok(())
}

/// `"21"` or `"63-65"` to the lamp numbers it covers.
fn manual_numbers(row: &ManualLamp) -> Result<Vec<u16>> {
    let parse = |part: &str| -> Result<u16> {
        part.trim().parse::<u16>().with_context(|| {
            format!(
                "manual lamp \"{}\" is not a number or a range a-b",
                row.lamp
            )
        })
    };
    let (first, last) = match row.lamp.trim().split_once('-') {
        Some((a, b)) => (parse(a)?, parse(b)?),
        None => {
            let number = parse(&row.lamp)?;
            (number, number)
        }
    };
    if first > last {
        bail!("manual lamp \"{}\" runs backwards", row.lamp);
    }
    if u32::from(last) - u32::from(first) >= u32::from(MAX_MANUAL_RANGE) {
        bail!(
            "manual lamp \"{}\" covers more than {MAX_MANUAL_RANGE} numbers",
            row.lamp
        );
    }
    Ok((first..=last).collect())
}

fn label_kind(kind: Kind) -> &'static str {
    match kind {
        Kind::Insert => "insert",
        Kind::Rgb => "rgb",
        Kind::Gi => "gi",
        Kind::RgbFixed => "rgb_fixed",
    }
}

/// Formats a bounded positive number the way the reference generator's `%g`
/// does in the accepted 0.001..=100 range: at most six decimals, trailing
/// zeros and a trailing point dropped.
fn g(value: f32) -> String {
    let mut text = format!("{value:.6}");
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    if text.is_empty() {
        text.push('0');
    }
    text
}

fn projector_of(lamp: &LampBind) -> String {
    match lamp.projector.as_deref() {
        Some(name) if !name.eq_ignore_ascii_case("nothing") => name.to_string(),
        _ => "Nothing".to_string(),
    }
}

/// The colour a bind carries into `RGB(r,g,b)`. A live RGB lamp is tinted from
/// its three lamp levels, so its bind colour stays white.
fn colour_of(lamp: &LampBind) -> [u8; 3] {
    if lamp.kind.live_colour() {
        [255, 255, 255]
    } else {
        lamp.color.unwrap_or([255, 255, 255])
    }
}

fn rgb_text(colour: [u8; 3]) -> String {
    format!("RGB({},{},{})", colour[0], colour[1], colour[2])
}

fn fade_ms(lamp: &LampBind) -> (u32, u32) {
    let (up, down) = lamp.lamp_type.fades();
    (
        lamp.fade_up_ms.unwrap_or(up),
        lamp.fade_down_ms.unwrap_or(down),
    )
}

/// A deep gel: the brightest channel is high and both others sit at or below a
/// quarter of it, the colours that lose most of a white bake's light.
fn deep_colour(colour: [u8; 3]) -> bool {
    let max = colour[0].max(colour[1]).max(colour[2]);
    if max < 128 {
        return false;
    }
    let mut sorted = colour;
    sorted.sort_unstable();
    let limit = 0.25 * f32::from(max);
    f32::from(sorted[0]) <= limit && f32::from(sorted[1]) <= limit
}

/// The deterministic `Sub GcBindAll()` block: binds in key order with their
/// flasher marks, then part and shell layers, air sheets, lenses and table
/// lights, each ordered by key and object, so input order never changes a byte.
fn generate(plan: &Plan) -> String {
    let mut lines = vec![
        format!(
            "' ==== GcBindAll generated by vpx-mcp --cinemagi-plan for plan {} ====",
            plan.plan_id
        ),
        "' Change the plan and regenerate: do not edit these lines by hand.".to_string(),
        "Sub GcBindAll()".to_string(),
    ];
    let mut lamps: Vec<&LampBind> = plan.lamps.iter().collect();
    lamps.sort_by_key(|lamp| lamp.key);
    for lamp in lamps {
        let (up, down) = fade_ms(lamp);
        let numbers = lamp
            .lamps
            .iter()
            .map(u16::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        lines.push(format!(
            "    GcBind {}, {}, {}, {}, {}, {}, {}, Array({})   ' {}",
            lamp.key,
            projector_of(lamp),
            lamp.kind.number(),
            g(lamp.trim),
            rgb_text(colour_of(lamp)),
            up,
            down,
            numbers,
            lamp.name
        ));
        if lamp.flasher {
            lines.push(format!("    GcIsFlasher {}", lamp.key));
        }
    }
    let mut parts: Vec<&PartLayer> = plan.parts.iter().collect();
    parts.sort_by(|a, b| (a.key, a.object.as_str()).cmp(&(b.key, b.object.as_str())));
    for part in parts {
        let gate = match part.gate.as_deref() {
            Some(name) if !name.eq_ignore_ascii_case("nothing") => name.to_string(),
            _ => "Nothing".to_string(),
        };
        lines.push(format!(
            "    GcPart {}, {}, {}, {}",
            part.key,
            part.object,
            g(part.strength),
            gate
        ));
    }
    let mut sheets: Vec<&AirSheet> = plan.air_sheets.iter().collect();
    sheets.sort_by(|a, b| (a.key, a.object.as_str()).cmp(&(b.key, b.object.as_str())));
    for sheet in sheets {
        lines.push(format!("    GcAirSheet {}, {}", sheet.key, sheet.object));
    }
    let mut lenses: Vec<&LensLayer> = plan.lenses.iter().collect();
    lenses.sort_by(|a, b| (a.key, a.object.as_str()).cmp(&(b.key, b.object.as_str())));
    for lens in lenses {
        lines.push(format!(
            "    GcLensAdd {}, {}, {}",
            lens.key,
            lens.object,
            g(lens.strength)
        ));
    }
    let mut lights: Vec<&TableLight> = plan.table_lights.iter().collect();
    lights.sort_by(|a, b| (a.key, a.object.as_str()).cmp(&(b.key, b.object.as_str())));
    for light in lights {
        let flag = if light.gi { "True" } else { "False" };
        lines.push(format!(
            "    GcTableLight {}, {}, {}",
            light.key, light.object, flag
        ));
    }
    lines.push("End Sub".to_string());
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

fn validate(plan: &Plan) -> Result<()> {
    if plan.schema_version != 1 {
        bail!("schema_version must be 1");
    }
    plan_identifier(&plan.plan_id)?;
    if plan.lamps.len() > MAX_LAMPS {
        bail!("at most {MAX_LAMPS} lamp binds are accepted");
    }
    if plan.parts.len() > MAX_LAYERS
        || plan.air_sheets.len() > MAX_LAYERS
        || plan.lenses.len() > MAX_LAYERS
        || plan.table_lights.len() > MAX_LAYERS
    {
        bail!("at most {MAX_LAYERS} layers of each kind are accepted");
    }
    if plan.manual_lamps.len() > MAX_MANUAL_ROWS || plan.exceptions.len() > MAX_EXCEPTIONS {
        bail!("at most {MAX_MANUAL_ROWS} manual rows and {MAX_EXCEPTIONS} exceptions are accepted");
    }
    for lamp in &plan.lamps {
        label_text(&format!("lamp {} name", lamp.key), &lamp.name)?;
        if lamp.lamps.is_empty() {
            bail!("lamp {} needs at least one lamp number", lamp.key);
        }
        if let Some(projector) = &lamp.projector {
            identifier(&format!("lamp {} projector", lamp.key), projector)?;
        }
        gain(&format!("lamp {} trim", lamp.key), lamp.trim)?;
        fade(&format!("lamp {} fade_up_ms", lamp.key), lamp.fade_up_ms)?;
        fade(
            &format!("lamp {} fade_down_ms", lamp.key),
            lamp.fade_down_ms,
        )?;
    }
    for part in &plan.parts {
        identifier(&format!("part {} object", part.key), &part.object)?;
        gain(&format!("part {} strength", part.key), part.strength)?;
        if let Some(gate) = &part.gate {
            identifier(&format!("part {} gate", part.key), gate)?;
        }
    }
    for sheet in &plan.air_sheets {
        identifier(&format!("air sheet {} object", sheet.key), &sheet.object)?;
    }
    for lens in &plan.lenses {
        identifier(&format!("lens {} object", lens.key), &lens.object)?;
        gain(&format!("lens {} strength", lens.key), lens.strength)?;
    }
    for light in &plan.table_lights {
        identifier(&format!("table light {} object", light.key), &light.object)?;
    }
    for row in &plan.manual_lamps {
        label_text("manual lamp name", &row.name)?;
        label_text("manual lamp type", &row.lamp_kind)?;
        manual_numbers(row)?;
    }
    for exception in &plan.exceptions {
        if !AUDIT_CODES.contains(&exception.code.as_str()) {
            bail!(
                "exception code '{}' is not one of {}",
                exception.code,
                AUDIT_CODES.join(", ")
            );
        }
        let reason = exception.reason.trim();
        if reason.len() < 3 || reason.chars().count() > 200 {
            bail!(
                "the exception for lamp {} needs a reason between 3 and 200 characters",
                exception.lamp
            );
        }
    }
    Ok(())
}

struct Options {
    request: PathBuf,
    out: Option<PathBuf>,
    host_script: Option<PathBuf>,
}

fn parse_args(args: Vec<std::ffi::OsString>) -> Result<Options> {
    let mut request: Option<PathBuf> = None;
    let mut out: Option<PathBuf> = None;
    let mut host_script: Option<PathBuf> = None;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.to_string_lossy().as_ref() {
            "--cinemagi-plan" => {}
            "--request" => {
                request = Some(PathBuf::from(
                    args.next().context("--request needs a path")?,
                ))
            }
            "--out" => out = Some(PathBuf::from(args.next().context("--out needs a path")?)),
            "--host-script" => {
                host_script = Some(PathBuf::from(
                    args.next().context("--host-script needs a path")?,
                ))
            }
            other => bail!("unexpected argument: {other}"),
        }
    }
    Ok(Options {
        request: request.context("--request <plan json> is required")?,
        out,
        host_script,
    })
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .with_context(|| format!("cannot create {}", path.display()))?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

fn load_host(path: &Path) -> Result<HostSource> {
    let metadata = fs::metadata(path).with_context(|| format!("cannot read {}", path.display()))?;
    if !metadata.is_file() {
        bail!("{} is not a file", path.display());
    }
    if metadata.len() > MAX_HOST_SCRIPT_BYTES {
        bail!(
            "{} is larger than {} MiB",
            path.display(),
            MAX_HOST_SCRIPT_BYTES / (1024 * 1024)
        );
    }
    let bytes = fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    Ok(HostSource {
        path: path.display().to_string(),
        sha256: sha(&bytes),
        bytes: bytes.len() as u64,
        source: String::from_utf8_lossy(&bytes).into_owned(),
    })
}

/// Entry point for `--cinemagi-plan`. Exit codes: `0` pass (and the block was
/// written when `--out` was given), `2` invalid input, `3` blocked, `4` output
/// error.
pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    let options = match parse_args(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_CINEMAGI_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let bytes = match fs::metadata(&options.request) {
        Ok(metadata) if metadata.len() <= MAX_REQUEST_BYTES => match fs::read(&options.request) {
            Ok(bytes) => bytes,
            Err(error) => {
                eprintln!("VPX_CINEMAGI_INVALID_INPUT: {error}");
                return 2;
            }
        },
        Ok(_) => {
            eprintln!("VPX_CINEMAGI_INVALID_INPUT: the plan is larger than 256 KiB");
            return 2;
        }
        Err(error) => {
            eprintln!("VPX_CINEMAGI_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let plan: Plan = match serde_json::from_slice(&bytes) {
        Ok(plan) => plan,
        Err(error) => {
            eprintln!("VPX_CINEMAGI_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let host = match &options.host_script {
        Some(path) => match load_host(path) {
            Ok(host) => Some(host),
            Err(error) => {
                eprintln!("VPX_CINEMAGI_INVALID_INPUT: {error:#}");
                return 2;
            }
        },
        None => None,
    };
    let report = match evaluate(&plan, &sha(&bytes), host.as_ref()) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("VPX_CINEMAGI_INVALID_INPUT: {error:#}");
            return 2;
        }
    };
    let text = match serde_json::to_string_pretty(&report) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("VPX_CINEMAGI_OUTPUT_ERROR: {error}");
            return 4;
        }
    };
    if let Some(path) = &options.out
        && report.status == "pass"
    {
        if path.exists() {
            eprintln!(
                "VPX_CINEMAGI_OUTPUT_ERROR: {} already exists",
                path.display()
            );
            return 4;
        }
        if let Err(error) = write_new(path, report.bind_all.script.as_bytes()) {
            eprintln!("VPX_CINEMAGI_OUTPUT_ERROR: {error:#}");
            return 4;
        }
    }
    println!("{text}");
    if report.status == "pass" { 0 } else { 3 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    const EXAMPLE: &str = include_str!("../examples/cinemagi/strip-lighting.json");
    const HOST: &str = include_str!("../examples/cinemagi/host-hooks.vbs");

    fn parsed(value: Value) -> Result<Plan> {
        Ok(serde_json::from_value(value)?)
    }

    fn evaluate_json(value: Value) -> Result<Report> {
        let plan = parsed(value)?;
        evaluate(&plan, "test", None)
    }

    fn codes(report: &Report) -> Vec<&'static str> {
        let mut codes: Vec<&'static str> = report.issues.iter().map(|issue| issue.code).collect();
        codes.sort_unstable();
        codes
    }

    fn host(source: &str) -> HostSource {
        HostSource {
            path: "host.vbs".into(),
            sha256: "test".into(),
            bytes: source.len() as u64,
            source: source.to_string(),
        }
    }

    fn evaluate_with_host(value: Value, source: &str) -> Result<Report> {
        let plan = parsed(value)?;
        evaluate(&plan, "test", Some(&host(source)))
    }

    /// One white insert bound to lamp 21 under key 21.
    fn simple() -> Value {
        json!({
            "schema_version": 1,
            "plan_id": "test.plan",
            "lamps": [{
                "key": 21, "name": "START", "kind": "insert",
                "lamp_type": "led_insert", "lamps": [21]
            }]
        })
    }

    #[test]
    fn the_published_example_emits_the_expected_block() -> Result<()> {
        let plan: Plan = serde_json::from_str(EXAMPLE)?;
        let report = evaluate(&plan, "test", None)?;
        assert_eq!(report.status, "pass", "{:?}", codes(&report));
        assert!(report.advisories.is_empty());
        let expected = [
            "' ==== GcBindAll generated by vpx-mcp --cinemagi-plan for plan strip.lighting ====",
            "' Change the plan and regenerate: do not edit these lines by hand.",
            "Sub GcBindAll()",
            "    GcBind 21, DCG21, 0, 1, RGB(255,255,255), 20, 55, Array(21)   ' START",
            "    GcBind 30, DCG30, 1, 1, RGB(255,255,255), 20, 55, Array(30, 31, 32)   ' MODE",
            "    GcBind 101, DCG101, 2, 0.8, RGB(255,226,190), 35, 90, Array(101)   ' GI_WARM",
            "    GcBind 170, DCF170, 0, 1, RGB(255,255,255), 8, 40, Array(170)   ' FLASH_LEFT",
            "    GcIsFlasher 170",
            "    GcPart 101, DCP_0_101, 1, Nothing",
            "    GcPart 170, DCM_Toy_170, 1, Toy",
            "    GcAirSheet 101, DCW_101",
            "    GcLensAdd 21, DIN21, 0.8",
            "    GcTableLight 21, L21, False",
            "    GcTableLight 101, GI001, True",
            "End Sub",
        ]
        .join("\n")
            + "\n";
        assert_eq!(report.bind_all.script, expected);
        assert_eq!(report.bind_all.lines, 15);
        assert_eq!(
            report.bind_all.sha256,
            "69257e61b9129decae4d9c99180da210b046805714b5e03f156480eadc0e327e"
        );
        assert_eq!(report.applied_exceptions.len(), 1);
        assert!(report.unused_exceptions.is_empty());
        assert_eq!(report.counts.binds, 4);
        assert_eq!(report.counts.flashers, 1);
        assert_eq!(report.counts.mover_shells, 1);
        assert_eq!(report.counts.manual_lamps, 7);
        Ok(())
    }

    #[test]
    fn the_published_host_hooks_pass() -> Result<()> {
        let plan: Plan = serde_json::from_str(EXAMPLE)?;
        let report = evaluate(&plan, "test", Some(&host(HOST)))?;
        assert_eq!(report.status, "pass", "{:?}", codes(&report));
        let seen = report.host_script.expect("host report");
        assert_eq!(seen.changed_lamps_reads, 0);
        assert_eq!(seen.calls.gc_init, 1);
        assert_eq!(seen.calls.gc_frame, 1);
        assert_eq!(seen.calls.gc_input, 1);
        assert_eq!(seen.calls.gc_apply, 1);
        assert!(seen.definitions.gc_level);
        assert!(seen.definitions.gc_bind_all);
        assert!(seen.definitions.gc_follow);
        assert!(seen.options_assigned);
        Ok(())
    }

    #[test]
    fn input_order_never_changes_the_block() -> Result<()> {
        let mut plan: Value = serde_json::from_str(EXAMPLE)?;
        for key in ["lamps", "parts", "air_sheets", "lenses", "table_lights"] {
            plan[key].as_array_mut().expect(key).reverse();
        }
        let original: Plan = serde_json::from_str(EXAMPLE)?;
        let reordered = parsed(plan)?;
        let first = evaluate(&original, "test", None)?;
        let second = evaluate(&reordered, "test", None)?;
        assert_eq!(first.bind_all.script, second.bind_all.script);
        assert_eq!(first.bind_all.sha256, second.bind_all.sha256);
        Ok(())
    }

    #[test]
    fn a_duplicate_key_is_refused_like_the_runtime() -> Result<()> {
        let mut plan = simple();
        plan["lamps"].as_array_mut().expect("lamps").push(json!({
            "key": 21, "name": "OTHER", "kind": "insert",
            "lamp_type": "led_insert", "lamps": [22]
        }));
        let report = evaluate_json(plan)?;
        assert_eq!(report.status, "blocked");
        assert_eq!(codes(&report), ["duplicate_key"]);
        Ok(())
    }

    #[test]
    fn rgb_and_single_binds_are_checked_against_the_lamp_numbers() -> Result<()> {
        let mut plan = simple();
        plan["lamps"] = json!([
            {"key": 21, "name": "A", "kind": "insert", "lamp_type": "led_insert", "lamps": [21, 22]},
            {"key": 30, "name": "B", "kind": "rgb", "lamp_type": "led_insert", "lamps": [30, 31]},
            {"key": 40, "name": "C", "kind": "rgb", "lamp_type": "led_insert", "lamps": [40, 41, 41]}
        ]);
        let report = evaluate_json(plan)?;
        assert_eq!(
            codes(&report),
            [
                "duplicate_lamp_number",
                "extra_lamps_ignored",
                "rgb_needs_three_lamps"
            ]
        );
        Ok(())
    }

    #[test]
    fn tint_once_is_enforced() -> Result<()> {
        // A tinted bake with a coloured bind tints twice.
        let mut plan = simple();
        plan["lamps"] = json!([{
            "key": 21, "name": "START", "kind": "gi", "lamp_type": "led_gi",
            "lamps": [21], "color": [255, 226, 190], "bake": "tinted"
        }]);
        assert_eq!(codes(&evaluate_json(plan)?), ["double_tint"]);
        // A tinted bake with a white bind is correct.
        let mut plan = simple();
        plan["lamps"] = json!([{
            "key": 21, "name": "START", "kind": "insert",
            "lamp_type": "led_insert", "lamps": [21], "bake": "tinted"
        }]);
        assert_eq!(evaluate_json(plan)?.status, "pass");
        // A live RGB lamp is always tinted by the script, so it must be baked white.
        let mut plan = simple();
        plan["lamps"] = json!([{
            "key": 30, "name": "MODE", "kind": "rgb", "lamp_type": "led_insert",
            "lamps": [30, 31, 32], "bake": "tinted"
        }]);
        assert_eq!(codes(&evaluate_json(plan)?), ["double_tint"]);
        // The bind's own colour is replaced for a live RGB lamp.
        let mut plan = simple();
        plan["lamps"] = json!([{
            "key": 30, "name": "MODE", "kind": "rgb", "lamp_type": "led_insert",
            "lamps": [30, 31, 32], "color": [255, 0, 0]
        }]);
        let report = evaluate_json(plan)?;
        assert_eq!(codes(&report), ["rgb_colour_is_live"]);
        assert!(report.bind_all.script.contains(
            "GcBind 30, Nothing, 1, 1, RGB(255,255,255), 20, 55, Array(30, 31, 32)   ' MODE"
        ));
        Ok(())
    }

    #[test]
    fn fades_default_to_the_lamp_type() -> Result<()> {
        let mut plan = simple();
        plan["lamps"] = json!([
            {"key": 1, "name": "A", "kind": "insert", "lamp_type": "bulb", "lamps": [1]},
            {"key": 2, "name": "B", "kind": "gi", "lamp_type": "led_gi", "lamps": [2]},
            {"key": 3, "name": "C", "kind": "insert", "lamp_type": "led_flasher", "lamps": [3], "flasher": true},
            {"key": 4, "name": "D", "kind": "insert", "lamp_type": "led_insert", "lamps": [4], "fade_up_ms": 12}
        ]);
        let report = evaluate_json(plan)?;
        assert_eq!(report.status, "pass", "{:?}", codes(&report));
        let script = &report.bind_all.script;
        assert!(
            script.contains("GcBind 1, Nothing, 0, 1, RGB(255,255,255), 45, 140, Array(1)   ' A")
        );
        assert!(
            script.contains("GcBind 2, Nothing, 2, 1, RGB(255,255,255), 35, 90, Array(2)   ' B")
        );
        assert!(
            script.contains("GcBind 3, Nothing, 0, 1, RGB(255,255,255), 8, 40, Array(3)   ' C")
        );
        assert!(
            script.contains("GcBind 4, Nothing, 0, 1, RGB(255,255,255), 12, 55, Array(4)   ' D")
        );
        assert!(script.contains("GcIsFlasher 3"));
        Ok(())
    }

    #[test]
    fn a_deep_colour_at_a_low_trim_advises_gain() -> Result<()> {
        let mut plan = simple();
        plan["lamps"] = json!([{
            "key": 152, "name": "GI_RED", "kind": "gi", "lamp_type": "led_gi",
            "lamps": [152], "color": [255, 6, 2], "trim": 1.0
        }]);
        let report = evaluate_json(plan)?;
        assert_eq!(report.status, "pass");
        assert_eq!(report.advisories.len(), 1);
        assert_eq!(report.advisories[0].code, "deep_colour_low_trim");
        // The guide's fitted red trim is not advised against.
        let mut plan = simple();
        plan["lamps"] = json!([{
            "key": 152, "name": "GI_RED", "kind": "gi", "lamp_type": "led_gi",
            "lamps": [152], "color": [255, 6, 2], "trim": 3.4
        }]);
        assert!(evaluate_json(plan)?.advisories.is_empty());
        // A warm white gel is not a deep colour.
        let mut plan = simple();
        plan["lamps"] = json!([{
            "key": 151, "name": "GI_WARM", "kind": "gi", "lamp_type": "led_gi",
            "lamps": [151], "color": [255, 226, 190], "trim": 0.8
        }]);
        assert!(evaluate_json(plan)?.advisories.is_empty());
        Ok(())
    }

    #[test]
    fn layer_limits_follow_the_runtime_script() -> Result<()> {
        // 64 part layers per lamp are accepted, the 65th is refused.
        let mut plan = simple();
        plan["parts"] = json!(
            (0..64)
                .map(|index| json!({"key": 21, "object": format!("P{index}")}))
                .collect::<Vec<_>>()
        );
        assert_eq!(evaluate_json(plan.clone())?.status, "pass");
        plan["parts"]
            .as_array_mut()
            .expect("parts")
            .push(json!({"key": 21, "object": "P64"}));
        assert_eq!(codes(&evaluate_json(plan)?), ["too_many_part_layers"]);
        // 4 air sheets and 4 lenses per lamp are accepted, the 5th is refused.
        let mut plan = simple();
        plan["air_sheets"] = json!(
            (0..5)
                .map(|index| json!({"key": 21, "object": format!("W{index}")}))
                .collect::<Vec<_>>()
        );
        plan["lenses"] = json!(
            (0..5)
                .map(|index| json!({"key": 21, "object": format!("N{index}")}))
                .collect::<Vec<_>>()
        );
        assert_eq!(
            codes(&evaluate_json(plan)?),
            ["too_many_air_sheets", "too_many_lenses"]
        );
        // 1001 table lights are accepted, the 1002nd is refused.
        let mut plan = simple();
        plan["table_lights"] = json!(
            (0..1001)
                .map(|index| json!({"key": 21, "object": format!("L{index}")}))
                .collect::<Vec<_>>()
        );
        assert_eq!(evaluate_json(plan.clone())?.status, "pass");
        plan["table_lights"]
            .as_array_mut()
            .expect("table lights")
            .push(json!({"key": 21, "object": "L1001"}));
        assert_eq!(codes(&evaluate_json(plan)?), ["too_many_table_lights"]);
        // 256 binds are accepted, the 257th is refused.
        let binds = |count: u16| {
            json!(
                (0..count)
                    .map(|key| json!({
                        "key": key, "name": format!("L{key}"), "kind": "insert",
                        "lamp_type": "led_insert", "lamps": [key]
                    }))
                    .collect::<Vec<_>>()
            )
        };
        let mut plan = simple();
        plan["lamps"] = binds(256);
        assert_eq!(evaluate_json(plan.clone())?.status, "pass");
        plan["lamps"] = binds(257);
        assert_eq!(codes(&evaluate_json(plan)?), ["too_many_binds"]);
        Ok(())
    }

    #[test]
    fn layers_need_a_bound_key_and_one_owner_object() -> Result<()> {
        let mut plan = simple();
        plan["lamps"].as_array_mut().expect("lamps").push(json!({
            "key": 22, "name": "SECOND", "kind": "insert",
            "lamp_type": "led_insert", "lamps": [22]
        }));
        plan["parts"] = json!([
            {"key": 999, "object": "P_LOST"},
            {"key": 21, "object": "P_SHARED"},
            {"key": 22, "object": "P_SHARED"}
        ]);
        plan["table_lights"] = json!([
            {"key": 999, "object": "L_LOST"},
            {"key": 21, "object": "L_TWICE"},
            {"key": 21, "object": "L_TWICE"}
        ]);
        let report = evaluate_json(plan)?;
        assert_eq!(
            codes(&report),
            [
                "duplicate_table_light",
                "shared_layer_object",
                "unbound_layer_key",
                "unbound_table_light_key"
            ]
        );
        Ok(())
    }

    #[test]
    fn the_manual_audit_asks_for_an_answer_on_every_line() -> Result<()> {
        let mut plan = simple();
        plan["lamps"] = json!([
            {"key": 21, "name": "START", "kind": "insert", "lamp_type": "led_insert", "lamps": [21]},
            {"key": 50, "name": "ALIAS", "kind": "insert", "lamp_type": "led_insert", "lamps": [21]},
            {"key": 70, "name": "EXTRA", "kind": "insert", "lamp_type": "led_insert", "lamps": [70]}
        ]);
        plan["manual_lamps"] = json!([
            {"lamp": "21", "name": "START", "type": "Insert"},
            {"lamp": "22-23", "name": "MODE", "type": "RGB"}
        ]);
        let report = evaluate_json(plan.clone())?;
        assert_eq!(
            codes(&report),
            [
                "bound_not_in_manual",
                "bound_twice",
                "manual_not_bound",
                "manual_not_bound"
            ],
            "{:?}",
            report.issues
        );
        assert!(report.applied_exceptions.is_empty());
        // Every line answered: 70 is absent from the manual, 22 and 23 are
        // unbound and 21 is driven by two binds on purpose. A fifth exception
        // answers nothing and is reported as unused.
        plan["exceptions"] = json!([
            {"lamp": 70, "code": "bound_not_in_manual", "reason": "coil-driven flasher, not in the lamp table"},
            {"lamp": 22, "code": "manual_not_bound", "reason": "cabinet lamp, not baked"},
            {"lamp": 23, "code": "manual_not_bound", "reason": "cabinet lamp, not baked"},
            {"lamp": 21, "code": "bound_twice", "reason": "two layers share the lamp on purpose"},
            {"lamp": 99, "code": "manual_not_bound", "reason": "left over from an earlier plan"}
        ]);
        let report = evaluate_json(plan)?;
        assert_eq!(report.status, "pass", "{:?}", report.issues);
        assert_eq!(report.applied_exceptions.len(), 4);
        assert_eq!(report.unused_exceptions.len(), 1);
        assert_eq!(report.unused_exceptions[0].lamp, 99);
        Ok(())
    }

    #[test]
    fn unusable_plans_are_refused_before_any_check() {
        let bad = |edit: &dyn Fn(&mut Value)| {
            let mut plan = simple();
            edit(&mut plan);
            let outcome = parsed(plan).and_then(|plan| evaluate(&plan, "test", None));
            assert!(outcome.is_err(), "the plan should have been refused");
        };
        bad(&|plan| plan["schema_version"] = json!(2));
        bad(&|plan| plan["plan_id"] = json!("strip lighting"));
        bad(&|plan| plan["lamps"][0]["lamps"] = json!([]));
        bad(&|plan| plan["lamps"][0]["trim"] = json!(0.0));
        bad(&|plan| plan["lamps"][0]["fade_up_ms"] = json!(0));
        bad(&|plan| plan["lamps"][0]["projector"] = json!("DCG 21"));
        bad(&|plan| plan["parts"] = json!([{"key": 21, "object": "P 1"}]));
        bad(&|plan| plan["manual_lamps"] = json!([{"lamp": "23-22", "name": "M", "type": "RGB"}]));
        bad(&|plan| plan["exceptions"] = json!([{"lamp": 21, "code": "too_dark", "reason": "no"}]));
        bad(&|plan| {
            plan["exceptions"] = json!([{"lamp": 21, "code": "bound_twice", "reason": "x"}])
        });
        bad(&|plan| plan["lamps"][0]["extra_field"] = json!(1));
    }

    const HOST_BASE: &str = "Dim MyLamps(400)\n\
Function GcLevel(ByVal n)\n    GcLevel = CDbl(MyLamps(n))\nEnd Function\n\
Sub Table1_Init()\n    GcInit\nEnd Sub\n\
Sub Table1_Timer_Timer()\n    If gcReady Then GcFrame\nEnd Sub\n\
Sub UpdateLamps()\n    Dim chg, i, n\n    chg = Controller.ChangedLamps\n\
    If IsEmpty(chg) Then Exit Sub\n    For i = 0 To UBound(chg)\n\
        n = CLng(chg(i, 0)) : MyLamps(n) = CDbl(chg(i, 1)) : GcInput n\n    Next\nEnd Sub\n\
Sub GcFollow()\nEnd Sub\nSub GcBindAll()\nEnd Sub\n";

    #[test]
    fn one_line_sub_and_midline_rem_are_handled() {
        let host = HostSource {
            path: "host.vbs".into(),
            sha256: sha(b""),
            bytes: 0,
            source: "Sub GcLevel() : End Sub\n\
Sub GcBindAll() : End Sub\n\
Sub GcFollow() : End Sub\n\
Sub Table1_Init() : GcInit : End Sub\n\
Sub Table1_OptionEvent()\n\
    gcGain = 1.0 : Rem GcApply\n\
End Sub\n\
Sub Frame()\n\
    GcFrame\n\
    GcInput\n\
End Sub\n"
                .into(),
        };
        let (report, issues) = lint_host(&host);
        assert!(report.definitions.gc_level);
        assert!(report.definitions.gc_bind_all);
        assert!(report.definitions.gc_follow);
        assert_eq!(report.calls.gc_init, 1);
        assert_eq!(report.calls.gc_apply, 0);
        assert!(report.options_assigned);
        assert!(issues.iter().any(|i| i.code == "options_without_apply"));
    }

    #[test]
    fn a_clean_host_script_passes_the_lexical_checks() -> Result<()> {
        let report = evaluate_with_host(simple(), HOST_BASE)?;
        assert_eq!(report.status, "pass", "{:?}", report.issues);
        let seen = report.host_script.expect("host report");
        assert_eq!(seen.changed_lamps_reads, 1);
        assert_eq!(seen.calls.gc_init, 1);
        assert_eq!(seen.calls.gc_frame, 1);
        assert_eq!(seen.calls.gc_input, 1);
        assert_eq!(seen.calls.gc_apply, 0);
        assert!(!seen.options_assigned);
        Ok(())
    }

    #[test]
    fn deep_colour_advisory_skips_tinted_bakes() -> Result<()> {
        let mut plan = simple();
        plan["lamps"][0]["color"] = json!([255, 0, 0]);
        plan["lamps"][0]["trim"] = json!(0.8);
        plan["lamps"][0]["bake"] = json!("tinted");
        let report = evaluate(&parsed(plan)?, "test", None)?;
        assert!(report.issues.iter().any(|i| i.code == "double_tint"));
        assert!(
            !report
                .advisories
                .iter()
                .any(|a| a.code == "deep_colour_low_trim")
        );
        Ok(())
    }

    #[test]
    fn a_second_changed_lamps_reader_is_blocked() -> Result<()> {
        let host = format!(
            "{HOST_BASE}Sub SecondReader()\n    Dim again\n    again = Controller.ChangedLamps\nEnd Sub\n"
        );
        let report = evaluate_with_host(simple(), &host)?;
        assert_eq!(codes(&report), ["changed_lamps_read_twice"]);
        assert_eq!(report.host_script.expect("host").changed_lamps_reads, 2);
        Ok(())
    }

    #[test]
    fn the_required_host_hooks_are_checked() -> Result<()> {
        let without = |needle: &str| {
            let host = HOST_BASE.replacen(needle, "", 1);
            evaluate_with_host(simple(), &host).expect("evaluation")
        };
        assert_eq!(codes(&without("    GcInit\n")), ["missing_gc_init"]);
        assert_eq!(
            codes(&without("    If gcReady Then GcFrame\n")),
            ["missing_gc_frame"]
        );
        assert_eq!(codes(&without(" : GcInput n")), ["missing_gc_input"]);
        assert_eq!(
            codes(&without(
                "Function GcLevel(ByVal n)\n    GcLevel = CDbl(MyLamps(n))\nEnd Function\n"
            )),
            ["missing_gc_level"]
        );
        assert_eq!(
            codes(&without("Sub GcBindAll()\nEnd Sub\n")),
            ["missing_gc_bind_all"]
        );
        assert_eq!(
            codes(&without("Sub GcFollow()\nEnd Sub\n")),
            ["missing_gc_follow"]
        );
        Ok(())
    }

    #[test]
    fn comments_and_strings_do_not_count_as_calls() -> Result<()> {
        let host = HOST_BASE.replacen(
            "    If gcReady Then GcFrame\n",
            "    ' GcFrame\n    Dim label : label = \"GcFrame\"\n    Rem GcFrame\n",
            1,
        );
        let report = evaluate_with_host(simple(), &host)?;
        assert_eq!(codes(&report), ["missing_gc_frame"]);
        Ok(())
    }

    #[test]
    fn gcinittwice_and_options_without_apply_are_blocked() -> Result<()> {
        let twice = HOST_BASE.replacen(
            "Sub Table1_Init()\n    GcInit\nEnd Sub\n",
            "Sub Table1_Init()\n    GcInit\n    GcInit\nEnd Sub\n",
            1,
        );
        assert_eq!(
            codes(&evaluate_with_host(simple(), &twice)?),
            ["gc_init_repeated"]
        );
        let options = format!(
            "{HOST_BASE}Sub Table1_OptionEvent(ByVal eventId)\n\
    gcOpt = (Table1.Option(\"CinemaGI baked light\", 0, 1, 1, 1, 0, Array(\"Off\", \"On\")) = 1)\n\
End Sub\n"
        );
        let report = evaluate_with_host(simple(), &options)?;
        assert_eq!(codes(&report), ["options_without_apply"]);
        assert!(report.host_script.expect("host").options_assigned);
        // The same options with GcApply at the end of the handler pass.
        let applied = options.replacen(
            "Array(\"Off\", \"On\")) = 1)\nEnd Sub\n",
            "Array(\"Off\", \"On\")) = 1)\n    GcApply\nEnd Sub\n",
            1,
        );
        assert_eq!(evaluate_with_host(simple(), &applied)?.status, "pass");
        Ok(())
    }

    #[test]
    fn a_pasted_runtime_is_not_counted_as_host_calls() -> Result<()> {
        // The runtime's own Sub GcInit() calls GcApply and its module level
        // initialises gcOpt: neither may hide a missing host call or read as a
        // host option assignment.
        let runtime = "\nDim gcOpt, gcGain\n\
gcOpt = True : gcGain = 1\n\
Sub GcInit()\n    GcApply\nEnd Sub\n\
Sub GcApply()\n    If gcOpt Then gcGain = gcGain\nEnd Sub\n\
Sub GcFrame()\n    If gcOpt Then GcFollow\nEnd Sub\n\
Sub GcInput(ByVal n)\nEnd Sub\n";
        let report = evaluate_with_host(simple(), &format!("{HOST_BASE}{runtime}"))?;
        assert_eq!(report.status, "pass", "{:?}", report.issues);
        let seen = report.host_script.expect("host report");
        assert_eq!(seen.calls.gc_apply, 0);
        assert!(!seen.options_assigned);
        // A public procedure header is still a definition, not a call.
        let host = format!("{HOST_BASE}Public Sub Extra()\n    GcApply\nEnd Sub\n{runtime}");
        assert_eq!(evaluate_with_host(simple(), &host)?.status, "pass");
        Ok(())
    }
}
