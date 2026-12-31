//! Phase 10: bounded automated repair of typed design fields.
//!
//! The coordinator reads a design, analyses it with the phase-07 layout check
//! and repairs one allowlisted numeric field per attempt: a narrow lane or an
//! overlapping collider is separated by nudging the movable device away from its
//! neighbour, a reversed gate is rotated half a turn and a flipper pivot outside
//! the playfield is clamped back inside with a length above its base. It stops
//! on a repeated failure signature, on an edit that does not improve the
//! signature, on an issue it may not repair and on budget exhaustion. Expected
//! outcomes, protected fields and the donor sources are never edited.
use crate::{design::parse, layout_check};
use anyhow::{Context, Result, bail};
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeSet;

/// At most three repairs after the first build.
const DEFAULT_BUDGET: usize = 3;
const BALL_DIAMETER: f64 = 50.0;
const CLEARANCE_MARGIN: f64 = 2.0;
const MAX_NUDGE: f64 = 80.0;
const MIN_FLIPPER_LENGTH: f64 = 2.0 * 21.5 + 10.0;

/// Top-level keys that no repair may change.
const PROTECTED_KEYS: [&str; 10] = [
    "schema_version",
    "profile",
    "format_version",
    "table",
    "bounds",
    "balls",
    "assumptions",
    "modules",
    "slope_degrees",
    "glass_top_height",
];

#[derive(Debug, Serialize)]
pub struct Report {
    pub schema_version: u32,
    /// `clean`, `repaired`, `repeated_signature`, `no_improvement`,
    /// `unrepairable_issue` or `budget_exhausted`.
    pub status: &'static str,
    pub budget: usize,
    pub attempts: Vec<Attempt>,
    pub initial_signature: Vec<String>,
    pub final_signature: Vec<String>,
    /// True when every protected field is byte identical before and after.
    pub protected_unchanged: bool,
    pub note: &'static str,
}

#[derive(Debug, Serialize)]
pub struct Attempt {
    pub attempt: usize,
    pub issue: String,
    pub edits: Vec<Edit>,
    pub signature_before: Vec<String>,
    pub signature_after: Vec<String>,
    /// True when the new signature is smaller and introduces no new issue code.
    pub improved: bool,
    /// Kept or rolled back.
    pub kept: bool,
}

#[derive(Debug, Serialize)]
pub struct Edit {
    /// Dotted path of the edited field, for example `devices[3].x`.
    pub path: String,
    pub from: f64,
    pub to: f64,
    pub reason: String,
}

/// Failure signature: every issue as `code:ids`, sorted and deduplicated.
fn signature(issues: &[layout_check::Issue]) -> Vec<String> {
    let mut names: BTreeSet<String> = BTreeSet::new();
    for issue in issues {
        names.insert(format!("{}:{}", issue.code, issue.ids.join(",")));
    }
    names.into_iter().collect()
}

fn issue_codes(signature: &[String]) -> BTreeSet<String> {
    signature
        .iter()
        .filter_map(|entry| entry.split(':').next().map(str::to_owned))
        .collect()
}

fn devices(value: &Value) -> Result<&Vec<Value>> {
    value
        .get("devices")
        .and_then(Value::as_array)
        .context("the design has no devices array")
}

fn device_index(value: &Value, id: &str) -> Option<usize> {
    devices(value).ok()?.iter().position(|device| {
        device
            .get("id")
            .and_then(Value::as_str)
            .is_some_and(|name| name == id)
    })
}

fn kind_rank(kind: &str) -> u8 {
    match kind {
        "trigger" => 0,
        "target" => 1,
        "rubber" => 2,
        "kicker" => 3,
        "plunger" => 4,
        "gate" => 5,
        "flipper" => 6,
        _ => 7,
    }
}

/// Centre of a device: its `x`/`y` or the mean of its polygon points.
fn centre(device: &Value) -> Option<[f64; 2]> {
    if let (Some(x), Some(y)) = (
        device.get("x").and_then(Value::as_f64),
        device.get("y").and_then(Value::as_f64),
    ) {
        return Some([x, y]);
    }
    let points = device.get("points")?.as_array()?;
    let mut sum = [0.0; 2];
    let mut count = 0.0;
    for point in points {
        let pair = point.as_array()?;
        sum[0] += pair.first()?.as_f64()?;
        sum[1] += pair.get(1)?.as_f64()?;
        count += 1.0;
    }
    if count == 0.0 {
        None
    } else {
        Some([sum[0] / count, sum[1] / count])
    }
}

fn round_to(value: f64, step: f64) -> f64 {
    (value / step).round() * step
}

fn set_number(value: &mut Value, index: usize, field: &str, number: f64) -> Result<f64> {
    let device = value["devices"]
        .as_array_mut()
        .and_then(|devices| devices.get_mut(index))
        .context("device index is gone")?;
    let slot = device
        .get_mut(field)
        .with_context(|| format!("device has no field '{field}'"))?;
    let from = slot.as_f64().context("field is not a number")?;
    *slot = Value::from(number);
    Ok(from)
}

fn change(
    value: &mut Value,
    index: usize,
    field: &str,
    number: f64,
    reason: String,
) -> Result<Edit> {
    let from = set_number(value, index, field, number)?;
    Ok(Edit {
        path: format!("devices[{index}].{field}"),
        from,
        to: number,
        reason,
    })
}

fn first_of(value: &Value, index: usize) -> String {
    value["devices"][index]["id"]
        .as_str()
        .unwrap_or("?")
        .to_owned()
}

/// Separates two colliding devices by nudging the more movable one.
fn repair_collision(
    value: &mut Value,
    issue: &layout_check::Issue,
    clearances: &[layout_check::Clearance],
) -> Result<Option<Vec<Edit>>> {
    let (first, second) = (issue.ids[0].as_str(), issue.ids[1].as_str());
    let gap = clearances
        .iter()
        .find(|entry| {
            (entry.a == first && entry.b == second) || (entry.a == second && entry.b == first)
        })
        .map(|entry| entry.gap_vpu)
        .unwrap_or(0.0);
    let (Some(a), Some(b)) = (device_index(value, first), device_index(value, second)) else {
        return Ok(None);
    };
    let devices = devices(value)?;
    let (kind_a, kind_b) = (
        devices[a].get("kind").and_then(Value::as_str).unwrap_or(""),
        devices[b].get("kind").and_then(Value::as_str).unwrap_or(""),
    );
    // Move the more movable device; walls stay where they are.
    let (mover, other) = if kind_rank(kind_a) < kind_rank(kind_b)
        || (kind_rank(kind_a) == kind_rank(kind_b) && first > second)
    {
        (a, b)
    } else {
        (b, a)
    };
    // A polygon mover would need every point moved; leave it alone.
    if devices[mover].get("x").and_then(Value::as_f64).is_none() {
        return Ok(None);
    }
    let (Some(own), Some(theirs)) = (centre(&devices[mover]), centre(&devices[other])) else {
        return Ok(None);
    };
    let delta = [own[0] - theirs[0], own[1] - theirs[1]];
    let length = (delta[0] * delta[0] + delta[1] * delta[1]).sqrt();
    let direction = if length < 1e-6 {
        [1.0, 0.0]
    } else {
        [delta[0] / length, delta[1] / length]
    };
    let nudge = round_to(
        ((BALL_DIAMETER - gap).max(0.0) + CLEARANCE_MARGIN).min(MAX_NUDGE),
        0.5,
    );
    let reason = format!(
        "{} between '{}' and '{}': move '{}' away from '{}' by {nudge} VPU",
        issue.code,
        first_of(value, a),
        first_of(value, b),
        first_of(value, mover),
        first_of(value, other)
    );
    let mut edits = Vec::new();
    for (field, axis) in [("x", 0), ("y", 1)] {
        let next = round_to(own[axis] + direction[axis] * nudge, 0.5);
        edits.push(change(value, mover, field, next, reason.clone())?);
    }
    edits.retain(|edit| (edit.to - edit.from).abs() > 1e-9);
    if edits.is_empty() {
        return Ok(None);
    }
    Ok(Some(edits))
}

/// Rotates a reversed gate half a turn.
fn repair_gate(value: &mut Value, issue: &layout_check::Issue) -> Result<Option<Vec<Edit>>> {
    let Some(index) = device_index(value, &issue.ids[0]) else {
        return Ok(None);
    };
    let from = devices(value)?[index]
        .get("rotation")
        .and_then(Value::as_f64)
        .context("gate has no rotation")?;
    let next = round_to(from + 180.0, 0.5);
    let reason = format!(
        "gate '{}' opens against its exit direction: rotate it half a turn",
        issue.ids[0]
    );
    Ok(Some(vec![change(value, index, "rotation", next, reason)?]))
}

/// Clamps a flipper pivot inside the playfield and lifts a short length.
fn repair_pivot(value: &mut Value, issue: &layout_check::Issue) -> Result<Option<Vec<Edit>>> {
    let Some(index) = device_index(value, &issue.ids[0]) else {
        return Ok(None);
    };
    let device = &devices(value)?[index];
    if device.get("kind").and_then(Value::as_str) != Some("flipper") {
        return Ok(None);
    }
    let (Some(x), Some(y)) = (
        device.get("x").and_then(Value::as_f64),
        device.get("y").and_then(Value::as_f64),
    ) else {
        return Ok(None);
    };
    let length = device.get("length").and_then(Value::as_f64).unwrap_or(0.0);
    let bounds = &value["bounds"];
    let (left, top, right, bottom) = (
        bounds["left"].as_f64().unwrap_or(0.0),
        bounds["top"].as_f64().unwrap_or(0.0),
        bounds["right"].as_f64().unwrap_or(0.0),
        bounds["bottom"].as_f64().unwrap_or(0.0),
    );
    let inset = 25.0;
    let clamped_x = x.clamp(left + inset, (right - inset).max(left + inset));
    let clamped_y = y.clamp(top + inset, (bottom - inset).max(top + inset));
    let next_length = round_to(length.max(MIN_FLIPPER_LENGTH), 0.5);
    let reason = format!(
        "flipper '{}' has a pivot outside the playfield or a length shorter than its base",
        issue.ids[0]
    );
    let mut edits = Vec::new();
    if (clamped_x - x).abs() > 1e-9 {
        edits.push(change(value, index, "x", clamped_x, reason.clone())?);
    }
    if (clamped_y - y).abs() > 1e-9 {
        edits.push(change(value, index, "y", clamped_y, reason.clone())?);
    }
    if (next_length - length).abs() > 1e-9 {
        edits.push(change(value, index, "length", next_length, reason)?);
    }
    if edits.is_empty() {
        return Ok(None);
    }
    Ok(Some(edits))
}

/// Repairs one layout issue by editing an allowlisted numeric field.
fn repair_issue(
    value: &mut Value,
    issue: &layout_check::Issue,
    clearances: &[layout_check::Clearance],
) -> Result<Option<Vec<Edit>>> {
    match issue.code {
        "narrow_lane" | "overlapping_colliders" if issue.ids.len() == 2 => {
            repair_collision(value, issue, clearances)
        }
        "reversed_gate" if issue.ids.len() == 1 => repair_gate(value, issue),
        "invalid_pivot" if issue.ids.len() == 1 => repair_pivot(value, issue),
        _ => Ok(None),
    }
}

/// True when every protected top-level field is byte identical.
fn protected_unchanged(before: &Value, after: &Value) -> bool {
    PROTECTED_KEYS.iter().all(|key| {
        before.get(*key).map(|value| value.to_string())
            == after.get(*key).map(|value| value.to_string())
    })
}

/// Runs at most `budget` repairs on `value`, one allowlisted field set each.
///
/// `original` is the design as read; protected fields are compared against it.
pub fn plan(value: &mut Value, original: &Value, budget: usize) -> Result<Report> {
    plan_inner(value, original, budget, None)
}

/// Runs one targeted repair against a single layout issue code.
///
/// The edit is still rejected if it does not shrink the full layout signature.
pub fn plan_for(value: &mut Value, original: &Value, issue_code: &str) -> Result<Report> {
    plan_inner(value, original, 1, Some(issue_code))
}

fn plan_inner(
    value: &mut Value,
    original: &Value,
    budget: usize,
    target: Option<&str>,
) -> Result<Report> {
    if budget == 0 || budget > DEFAULT_BUDGET {
        bail!("budget must be between 1 and {DEFAULT_BUDGET}");
    }
    let mut current = serde_json::to_vec(value)?;
    let mut attempts = Vec::new();
    let mut seen: BTreeSet<Vec<String>> = BTreeSet::new();
    let mut initial_signature = Vec::new();
    let mut status = "budget_exhausted";
    for attempt in 1..=budget {
        let machine = parse(&current).context("the current design no longer parses")?;
        let report = layout_check::analyse(&machine, None)?;
        let before = signature(&report.issues);
        if attempt == 1 {
            initial_signature = before.clone();
            if before.is_empty() {
                status = "clean";
                break;
            }
        }
        if !seen.insert(before.clone()) {
            status = "repeated_signature";
            break;
        }
        let snapshot = value.clone();
        let mut chosen: Option<(String, Vec<Edit>)> = None;
        for issue in &report.issues {
            if target.is_some_and(|code| issue.code != code) {
                continue;
            }
            if let Some(edits) = repair_issue(value, issue, &report.clearances)? {
                chosen = Some((format!("{}:{}", issue.code, issue.ids.join(",")), edits));
                break;
            }
        }
        let Some((issue_name, edits)) = chosen else {
            status = "unrepairable_issue";
            break;
        };
        let after_bytes = match serde_json::to_vec(value) {
            Ok(bytes) => bytes,
            Err(error) => {
                *value = snapshot;
                bail!("repaired design cannot be serialised: {error}");
            }
        };
        // The edit must still parse and must shrink the signature without
        // introducing a new failure code; otherwise it is rolled back.
        let candidate = parse(&after_bytes).ok();
        let analysis = candidate.as_ref().map(|machine| {
            layout_check::analyse(machine, None).map(|report| signature(&report.issues))
        });
        let (analysis_ok, after_signature) = match analysis {
            Some(Ok(signature)) => (true, signature),
            Some(Err(_)) | None => (false, Vec::new()),
        };
        let improved = analysis_ok
            && after_signature.len() < before.len()
            && issue_codes(&after_signature).is_subset(&issue_codes(&before));
        if improved {
            attempts.push(Attempt {
                attempt,
                issue: issue_name,
                edits,
                signature_before: before,
                signature_after: after_signature.clone(),
                improved: true,
                kept: true,
            });
            current = after_bytes;
            if after_signature.is_empty() {
                status = "repaired";
                break;
            }
        } else {
            *value = snapshot;
            attempts.push(Attempt {
                attempt,
                issue: issue_name,
                edits,
                signature_before: before,
                signature_after: after_signature,
                improved: false,
                kept: false,
            });
            status = "no_improvement";
            break;
        }
    }
    let machine = parse(&current).context("the repaired design no longer parses")?;
    let final_report = layout_check::analyse(&machine, None)?;
    let final_signature = signature(&final_report.issues);
    if !protected_unchanged(original, value) {
        bail!("a repair changed a protected field");
    }
    Ok(Report {
        schema_version: 1,
        status,
        budget,
        attempts,
        initial_signature,
        final_signature,
        protected_unchanged: true,
        note: "The coordinator repairs only allowlisted numeric device fields and rolls out a repair that does not shrink the failure signature. Expected outcomes, protected fields and donor sources are never edited; a donor digest change still requires fresh selection and validation.",
    })
}

fn parse_args(
    args: Vec<std::ffi::OsString>,
) -> Result<(std::path::PathBuf, std::path::PathBuf, usize)> {
    let mut design: Option<std::path::PathBuf> = None;
    let mut out: Option<std::path::PathBuf> = None;
    let mut budget = DEFAULT_BUDGET;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.to_string_lossy().as_ref() {
            "--repair-plan" => {}
            "--design" => {
                design = Some(std::path::PathBuf::from(
                    args.next().context("--design needs a path")?,
                ))
            }
            "--out" => {
                out = Some(std::path::PathBuf::from(
                    args.next().context("--out needs a path")?,
                ))
            }
            "--budget" => {
                budget = args
                    .next()
                    .context("--budget needs a number")?
                    .to_string_lossy()
                    .parse::<usize>()
                    .context("--budget must be a number")?;
            }
            other => bail!("unexpected argument: {other}"),
        }
    }
    if budget == 0 || budget > DEFAULT_BUDGET {
        bail!("budget must be between 1 and {DEFAULT_BUDGET}");
    }
    Ok((
        design.context("--design <machine.json> is required")?,
        out.context("--out <fresh.json> is required")?,
        budget,
    ))
}

pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    let (design_path, out_path, budget) = match parse_args(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_REPAIR_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let bytes = match std::fs::metadata(&design_path) {
        Ok(metadata) if metadata.len() <= 1024 * 1024 => match std::fs::read(&design_path) {
            Ok(bytes) => bytes,
            Err(error) => {
                eprintln!("VPX_REPAIR_INVALID_INPUT: {error}");
                return 2;
            }
        },
        Ok(_) => {
            eprintln!("VPX_REPAIR_INVALID_INPUT: the design is larger than 1 MiB");
            return 2;
        }
        Err(error) => {
            eprintln!("VPX_REPAIR_INVALID_INPUT: {error}");
            return 2;
        }
    };
    if let Err(error) = parse(&bytes) {
        eprintln!("VPX_REPAIR_INVALID_INPUT: {error:#}");
        return 2;
    }
    let original: Value = match serde_json::from_slice(&bytes) {
        Ok(value) => value,
        Err(error) => {
            eprintln!("VPX_REPAIR_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let mut value = original.clone();
    let report = match plan(&mut value, &original, budget) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("VPX_REPAIR_EXECUTION_ERROR: {error:#}");
            return 4;
        }
    };
    let settled = matches!(report.status, "clean" | "repaired");
    if settled {
        if out_path.exists() {
            eprintln!(
                "VPX_REPAIR_INVALID_INPUT: {} already exists",
                out_path.display()
            );
            return 2;
        }
        let text = match serde_json::to_vec_pretty(&value) {
            Ok(text) => text,
            Err(error) => {
                eprintln!("VPX_REPAIR_OUTPUT_ERROR: {error}");
                return 4;
            }
        };
        if let Err(error) = std::fs::write(&out_path, text) {
            eprintln!("VPX_REPAIR_OUTPUT_ERROR: {error}");
            return 4;
        }
    }
    match serde_json::to_string_pretty(&report) {
        Ok(text) => {
            println!("{text}");
            if settled { 0 } else { 3 }
        }
        Err(error) => {
            eprintln!("VPX_REPAIR_OUTPUT_ERROR: {error}");
            4
        }
    }
}
