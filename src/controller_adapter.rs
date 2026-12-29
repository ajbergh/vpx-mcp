//! Phase 08 (static slice): hardware manifest validation for a ROM-driven
//! controller and a synthetic mock trace.
//!
//! A manifest lists the switches, coils and lamps with their emulator numbers,
//! the script bindings between switch events and handlers, and the script
//! includes. The adapter validates that manifest and reports numbered faults:
//! a missing ROM, a missing include, an inverted opto, a trough that cannot
//! hold the balls in play, duplicate numbers, a duplicate callback, a binding to
//! a disabled coil and a drain with no binding. It also replays declared mock
//! inputs into a trace that is labelled `mock`: the trace is a self-test of the
//! manifest, never player evidence.
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const MAX_DEVICES: usize = 1024;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub schema_version: u32,
    /// ROM set name the controller loads; empty means the table is ROM-free.
    pub rom: String,
    /// Controller platform, for example `vpinmame`.
    pub platform: String,
    #[serde(default)]
    pub switches: Vec<Switch>,
    #[serde(default)]
    pub coils: Vec<Coil>,
    #[serde(default)]
    pub lamps: Vec<Lamp>,
    #[serde(default)]
    pub bindings: Vec<Binding>,
    /// Script files the table includes, and which of them are present.
    #[serde(default)]
    pub includes: Vec<String>,
    #[serde(default)]
    pub present: Vec<String>,
    /// How many ball positions the trough switch bank has.
    #[serde(default)]
    pub trough_positions: u32,
    /// How many balls the table can hold at once.
    #[serde(default)]
    pub balls_in_play: u32,
    /// Mock inputs replayed into the synthetic trace.
    #[serde(default)]
    pub mock_inputs: Vec<MockInput>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Switch {
    pub id: String,
    /// Emulator switch number.
    pub number: u16,
    pub function: String,
    /// `button`, `opto` or `rollover`.
    pub kind: String,
    /// State the switch reports at rest: `open` or `closed`.
    pub rest_state: String,
    /// Script event name raised when the switch activates.
    pub event: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Coil {
    pub id: String,
    pub number: u16,
    pub function: String,
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
}

fn enabled_by_default() -> bool {
    true
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Lamp {
    pub id: String,
    pub number: u16,
    pub function: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    /// Switch event that fires the binding.
    pub event: String,
    /// Switch, coil or lamp id the binding drives or reads.
    pub target: String,
    /// Script handler the event calls.
    pub handler: String,
    #[serde(default)]
    pub delay_ms: u64,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MockInput {
    pub t_ms: u64,
    pub event: String,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub schema_version: u32,
    /// `pass` when the manifest is consistent, otherwise `blocked`.
    pub status: &'static str,
    pub rom: String,
    pub platform: String,
    /// The trace below is synthetic and can never stand in for a player session.
    pub source: &'static str,
    pub counts: Counts,
    pub issues: Vec<Issue>,
    pub trace: Vec<TraceEvent>,
    pub unbound_inputs: Vec<String>,
    pub note: &'static str,
}

#[derive(Debug, Serialize)]
pub struct Counts {
    pub switches: usize,
    pub coils: usize,
    pub lamps: usize,
    pub bindings: usize,
    pub includes: usize,
    pub missing_includes: usize,
}

#[derive(Debug, Serialize)]
pub struct Issue {
    pub code: &'static str,
    pub message: String,
    pub ids: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct TraceEvent {
    pub t_ms: u64,
    pub event: String,
    pub target: String,
    pub handler: String,
    pub synthetic: bool,
}

fn validate(request: &Request) -> Result<()> {
    if request.schema_version != 1 {
        bail!("schema_version must be 1");
    }
    if request.switches.len() + request.coils.len() + request.lamps.len() > MAX_DEVICES {
        bail!("at most {MAX_DEVICES} switches, coils and lamps are accepted");
    }
    if request.bindings.len() > MAX_DEVICES || request.mock_inputs.len() > MAX_DEVICES {
        bail!("at most {MAX_DEVICES} bindings and mock inputs are accepted");
    }
    for switch in &request.switches {
        if switch.id.trim().is_empty() || switch.event.trim().is_empty() {
            bail!("every switch needs an id and an event");
        }
        if !matches!(switch.rest_state.as_str(), "open" | "closed") {
            bail!("switch '{}' rest_state must be open or closed", switch.id);
        }
        if !matches!(switch.kind.as_str(), "button" | "opto" | "rollover") {
            bail!(
                "switch '{}' kind is not button, opto or rollover",
                switch.id
            );
        }
    }
    for coil in &request.coils {
        if coil.id.trim().is_empty() {
            bail!("every coil needs an id");
        }
    }
    for lamp in &request.lamps {
        if lamp.id.trim().is_empty() {
            bail!("every lamp needs an id");
        }
    }
    Ok(())
}

fn duplicates(pairs: &[(u16, String)], code: &'static str, what: &str, issues: &mut Vec<Issue>) {
    let mut seen: BTreeMap<u16, &str> = BTreeMap::new();
    for (number, id) in pairs {
        if let Some(first) = seen.get(number) {
            issues.push(Issue {
                code,
                message: format!("{what} number {number} is used by '{first}' and '{id}'"),
                ids: vec![(*first).to_owned(), id.clone()],
            });
        } else {
            seen.insert(*number, id);
        }
    }
}

fn collected<T>(
    items: &[T],
    number: impl Fn(&T) -> u16,
    label: impl Fn(&T) -> String,
) -> Vec<(u16, String)> {
    items
        .iter()
        .map(|item| (number(item), label(item)))
        .collect()
}

/// Validates the manifest and replays the declared mock inputs.
pub fn evaluate(request: &Request) -> Result<Report> {
    validate(request)?;
    let mut issues = Vec::new();
    if request.rom.trim().is_empty() {
        issues.push(Issue {
            code: "missing_rom",
            message: "the manifest declares no ROM set".into(),
            ids: Vec::new(),
        });
    }
    if request.platform.trim().is_empty() {
        issues.push(Issue {
            code: "missing_platform",
            message: "the manifest declares no controller platform".into(),
            ids: Vec::new(),
        });
    }
    let present: BTreeSet<&str> = request.present.iter().map(String::as_str).collect();
    let mut missing_includes = 0;
    for include in &request.includes {
        if !present.contains(include.as_str()) {
            missing_includes += 1;
            issues.push(Issue {
                code: "missing_include",
                message: format!("the table includes '{include}' but it is not present"),
                ids: vec![include.clone()],
            });
        }
    }
    duplicates(
        &collected(
            &request.switches,
            |switch| switch.number,
            |switch| switch.id.clone(),
        ),
        "duplicate_switch_number",
        "switch",
        &mut issues,
    );
    duplicates(
        &collected(
            &request.switches,
            |switch| switch.number,
            |switch| switch.event.clone(),
        ),
        "duplicate_switch_event",
        "switch event",
        &mut issues,
    );
    duplicates(
        &collected(&request.coils, |coil| coil.number, |coil| coil.id.clone()),
        "duplicate_coil_number",
        "coil",
        &mut issues,
    );
    duplicates(
        &collected(&request.lamps, |lamp| lamp.number, |lamp| lamp.id.clone()),
        "duplicate_lamp_number",
        "lamp",
        &mut issues,
    );
    for switch in &request.switches {
        if switch.number > 255 {
            issues.push(Issue {
                code: "switch_number_out_of_range",
                message: format!(
                    "switch '{}' uses number {} above 255",
                    switch.id, switch.number
                ),
                ids: vec![switch.id.clone()],
            });
        }
        if switch.kind == "opto" && switch.rest_state == "closed" {
            issues.push(Issue {
                code: "inverted_opto",
                message: format!(
                    "opto switch '{}' reports closed at rest; the beam is only broken when a ball passes",
                    switch.id
                ),
                ids: vec![switch.id.clone()],
            });
        }
    }
    for coil in &request.coils {
        if coil.number > 255 {
            issues.push(Issue {
                code: "coil_number_out_of_range",
                message: format!(
                    "coil '{}' ({}) uses number {} above 255",
                    coil.id, coil.function, coil.number
                ),
                ids: vec![coil.id.clone()],
            });
        }
    }
    for lamp in &request.lamps {
        if lamp.number > 255 {
            issues.push(Issue {
                code: "lamp_number_out_of_range",
                message: format!(
                    "lamp '{}' ({}) uses number {} above 255",
                    lamp.id, lamp.function, lamp.number
                ),
                ids: vec![lamp.id.clone()],
            });
        }
    }
    let trough: Vec<&Switch> = request
        .switches
        .iter()
        .filter(|switch| switch.function.to_ascii_lowercase().contains("trough"))
        .collect();
    if request.balls_in_play > 0 && (trough.len() as u32) < request.balls_in_play {
        issues.push(Issue {
            code: "jammed_trough",
            message: format!(
                "the trough reports {} positions for {} balls in play",
                trough.len(),
                request.balls_in_play
            ),
            ids: trough.iter().map(|switch| switch.id.clone()).collect(),
        });
    }
    if request.trough_positions > 0 && trough.len() as u32 > request.trough_positions {
        issues.push(Issue {
            code: "trough_binding_mismatch",
            message: format!(
                "the trough declares {} positions but {} trough switches exist",
                request.trough_positions,
                trough.len()
            ),
            ids: trough.iter().map(|switch| switch.id.clone()).collect(),
        });
    }
    check_bindings(request, &mut issues);
    let (trace, unbound_inputs) = mock_trace(request, &mut issues);
    let counts = Counts {
        switches: request.switches.len(),
        coils: request.coils.len(),
        lamps: request.lamps.len(),
        bindings: request.bindings.len(),
        includes: request.includes.len(),
        missing_includes,
    };
    Ok(Report {
        schema_version: 1,
        status: if issues.is_empty() { "pass" } else { "blocked" },
        rom: request.rom.clone(),
        platform: request.platform.clone(),
        source: "mock",
        counts,
        issues,
        trace,
        unbound_inputs,
        note: "The manifest checks are static and the trace is a synthetic replay of the declared bindings. Neither is a player session: runtime receipts must come from an approved worker with a running player.",
    })
}

/// Checks the script bindings against the declared devices.
fn check_bindings(request: &Request, issues: &mut Vec<Issue>) {
    let switches: BTreeMap<&str, &Switch> = request
        .switches
        .iter()
        .map(|switch| (switch.id.as_str(), switch))
        .collect();
    let coils: BTreeMap<&str, &Coil> = request
        .coils
        .iter()
        .map(|coil| (coil.id.as_str(), coil))
        .collect();
    let lamps: BTreeSet<&str> = request.lamps.iter().map(|lamp| lamp.id.as_str()).collect();
    let mut callbacks: BTreeMap<(String, String), usize> = BTreeMap::new();
    for binding in &request.bindings {
        if !switches.contains_key(binding.target.as_str())
            && !coils.contains_key(binding.target.as_str())
            && !lamps.contains(binding.target.as_str())
        {
            issues.push(Issue {
                code: "unknown_binding_target",
                message: format!(
                    "binding '{}' -> '{}' names a device the manifest does not declare",
                    binding.event, binding.target
                ),
                ids: vec![binding.event.clone(), binding.target.clone()],
            });
        }
        if let Some(coil) = coils.get(binding.target.as_str()) {
            if !coil.enabled {
                issues.push(Issue {
                    code: "disabled_coil_referenced",
                    message: format!(
                        "binding '{}' drives coil '{}' which is disabled in the manifest",
                        binding.event, coil.id
                    ),
                    ids: vec![binding.event.clone(), coil.id.clone()],
                });
            }
        }
        let key = (
            binding.event.to_ascii_lowercase(),
            binding.handler.to_ascii_lowercase(),
        );
        let count = callbacks.entry(key).or_insert(0);
        *count += 1;
        if *count == 2 {
            issues.push(Issue {
                code: "duplicate_callback",
                message: format!(
                    "event '{}' calls '{}' twice; one callback per switch event",
                    binding.event, binding.handler
                ),
                ids: vec![binding.event.clone(), binding.handler.clone()],
            });
        }
    }
    let bound: BTreeSet<&str> = request
        .bindings
        .iter()
        .map(|binding| binding.event.as_str())
        .collect();
    for switch in &request.switches {
        if !bound.contains(switch.event.as_str()) {
            issues.push(Issue {
                code: "unbound_switch",
                message: format!(
                    "switch '{}' raises '{}' but no binding handles it",
                    switch.id, switch.event
                ),
                ids: vec![switch.id.clone(), switch.event.clone()],
            });
        }
    }
    let drain: Vec<&Switch> = request
        .switches
        .iter()
        .filter(|switch| {
            let function = switch.function.to_ascii_lowercase();
            function.contains("drain")
                || function.contains("outhole")
                || function.contains("outlane")
        })
        .collect();
    if drain.is_empty() {
        issues.push(Issue {
            code: "missing_drain_binding",
            message: "the manifest declares no drain, outhole or outlane switch".into(),
            ids: Vec::new(),
        });
    } else if !drain
        .iter()
        .any(|switch| bound.contains(switch.event.as_str()))
    {
        issues.push(Issue {
            code: "missing_drain_binding",
            message: "the drain switch raises an event that nothing handles".into(),
            ids: drain.iter().map(|switch| switch.id.clone()).collect(),
        });
    }
}

/// Replays the declared mock inputs through the bindings.
fn mock_trace(request: &Request, issues: &mut Vec<Issue>) -> (Vec<TraceEvent>, Vec<String>) {
    let mut trace = Vec::new();
    let mut unbound = Vec::new();
    for input in &request.mock_inputs {
        let matching: Vec<&Binding> = request
            .bindings
            .iter()
            .filter(|binding| binding.event.eq_ignore_ascii_case(&input.event))
            .collect();
        if matching.is_empty() {
            unbound.push(input.event.clone());
            issues.push(Issue {
                code: "unbound_input",
                message: format!("mock input '{}' has no binding", input.event),
                ids: vec![input.event.clone()],
            });
            continue;
        }
        for binding in matching {
            trace.push(TraceEvent {
                t_ms: input.t_ms + binding.delay_ms,
                event: binding.event.clone(),
                target: binding.target.clone(),
                handler: binding.handler.clone(),
                synthetic: true,
            });
        }
    }
    trace.sort_by(|a, b| (a.t_ms, &a.event, &a.handler).cmp(&(b.t_ms, &b.event, &b.handler)));
    (trace, unbound)
}

fn parse_args(args: Vec<std::ffi::OsString>) -> Result<std::path::PathBuf> {
    let mut request: Option<std::path::PathBuf> = None;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.to_string_lossy().as_ref() {
            "--controller-adapter" => {}
            "--request" => {
                request = Some(std::path::PathBuf::from(
                    args.next().context("--request needs a path")?,
                ))
            }
            other => bail!("unexpected argument: {other}"),
        }
    }
    request.context("--request <hardware manifest json> is required")
}

pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    let path = match parse_args(args) {
        Ok(path) => path,
        Err(error) => {
            eprintln!("VPX_CONTROLLER_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let metadata = match std::fs::metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) => {
            eprintln!("VPX_CONTROLLER_INVALID_INPUT: {error}");
            return 2;
        }
    };
    if metadata.len() > 1024 * 1024 {
        eprintln!("VPX_CONTROLLER_INVALID_INPUT: the manifest is larger than 1 MiB");
        return 2;
    }
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("VPX_CONTROLLER_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let request: Request = match serde_json::from_slice(&bytes) {
        Ok(request) => request,
        Err(error) => {
            eprintln!("VPX_CONTROLLER_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let report = match evaluate(&request) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("VPX_CONTROLLER_INVALID_INPUT: {error:#}");
            return 2;
        }
    };
    match serde_json::to_string_pretty(&report) {
        Ok(text) => {
            println!("{text}");
            if report.status == "pass" { 0 } else { 3 }
        }
        Err(error) => {
            eprintln!("VPX_CONTROLLER_OUTPUT_ERROR: {error}");
            4
        }
    }
}
