//! Phase B: deterministic design planner from one typed plan input.
//!
//! The planner stages and validates a fresh design directory (`machine.json`
//! plus optional hardware, layout, mechanism and scenario sidecars), refuses
//! to overwrite anything and publishes nothing while unresolved facts,
//! conflicts or validation errors remain.
use crate::{
    design,
    design_spec::{self, Hardware, Layout, MechanismSpec, Scenario},
};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

const MAX_PLAN_BYTES: u64 = 1024 * 1024;
const MAX_ITEMS: usize = 4096;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanInput {
    pub schema_version: u32,
    pub machine: serde_json::Value,
    #[serde(default)]
    pub hardware: Option<Hardware>,
    #[serde(default)]
    pub layout: Option<Layout>,
    #[serde(default)]
    pub mechanisms: Vec<MechanismSpec>,
    #[serde(default)]
    pub scenarios: Vec<Scenario>,
    #[serde(default)]
    pub anchors: Vec<Anchor>,
    #[serde(default)]
    pub unresolved: Vec<Unresolved>,
    #[serde(default)]
    pub conflicts: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Anchor {
    pub device: String,
    pub landmark: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Unresolved {
    pub id: String,
    pub kind: String,
    pub requested_measurement: String,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub schema_version: u32,
    /// `planned` or `needs_evidence`.
    pub status: &'static str,
    pub output_dir: Option<String>,
    pub files: Vec<String>,
    pub counts: Counts,
    pub unresolved: Vec<Unresolved>,
    pub conflicts: Vec<String>,
    pub anchors_resolved: usize,
    pub issues: Vec<Issue>,
    pub note: &'static str,
}

#[derive(Debug, Serialize, Default)]
pub struct Counts {
    pub devices: usize,
    pub switches: usize,
    pub coils: usize,
    pub lamps: usize,
    pub landmarks: usize,
    pub shots: usize,
    pub mechanisms: usize,
    pub scenarios: usize,
}

#[derive(Debug, Serialize)]
pub struct Issue {
    pub code: &'static str,
    pub message: String,
}

fn safe_file_stem(id: &str) -> String {
    let stem: String = id
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' {
                ch.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    if stem.chars().count() > 100 {
        stem.chars().take(100).collect()
    } else if stem.is_empty() {
        "item".into()
    } else {
        stem
    }
}

fn reserved_windows_stem(stem: &str) -> bool {
    let lower = stem.to_ascii_lowercase();
    let base = lower.split('.').next().unwrap_or(&lower);
    matches!(
        base,
        "con"
            | "prn"
            | "aux"
            | "nul"
            | "com1"
            | "com2"
            | "com3"
            | "com4"
            | "com5"
            | "com6"
            | "com7"
            | "com8"
            | "com9"
            | "lpt1"
            | "lpt2"
            | "lpt3"
            | "lpt4"
            | "lpt5"
            | "lpt6"
            | "lpt7"
            | "lpt8"
            | "lpt9"
    )
}

fn validate_ids<'a>(ids: impl Iterator<Item = &'a str>, label: &str) -> Result<()> {
    let mut seen = BTreeSet::new();
    for id in ids {
        if id.trim().is_empty() || id.chars().count() > 128 {
            bail!("{label} ids must contain 1 to 128 characters");
        }
        let stem = safe_file_stem(id);
        if reserved_windows_stem(&stem) {
            bail!("{label} id '{id}' maps to a reserved filename");
        }
        if !seen.insert(stem) {
            bail!("{label} id '{id}' collides with another filename");
        }
    }
    Ok(())
}

fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(value)?;
    let mut file =
        fs::File::create_new(path).with_context(|| format!("cannot create {}", path.display()))?;
    file.write_all(&bytes)?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    Ok(())
}

fn sorted_hardware(hardware: &Hardware) -> Hardware {
    let mut sorted = hardware.clone();
    sorted.switches.sort_by(|a, b| a.id.cmp(&b.id));
    sorted.coils.sort_by(|a, b| a.id.cmp(&b.id));
    sorted.lamps.sort_by(|a, b| a.id.cmp(&b.id));
    sorted
}

fn sorted_layout(layout: &Layout) -> Layout {
    let mut sorted = layout.clone();
    sorted.landmarks.sort_by(|a, b| a.id.cmp(&b.id));
    sorted.shots.sort_by(|a, b| a.id.cmp(&b.id));
    sorted
}

fn write_staging(
    input: &PlanInput,
    machine: &serde_json::Value,
    staging: &Path,
) -> Result<Vec<String>> {
    let mut files = Vec::new();
    write_json(&staging.join("machine.json"), machine)?;
    files.push("machine.json".to_owned());
    if let Some(hardware) = &input.hardware {
        write_json(&staging.join("hardware.json"), &sorted_hardware(hardware))?;
        files.push("hardware.json".to_owned());
    }
    if let Some(layout) = &input.layout {
        write_json(&staging.join("layout.json"), &sorted_layout(layout))?;
        files.push("layout.json".to_owned());
    }
    let mut mechanisms: Vec<&MechanismSpec> = input.mechanisms.iter().collect();
    mechanisms.sort_by(|a, b| a.id.cmp(&b.id));
    for mechanism in mechanisms {
        let relative = format!("mechanisms/{}.json", safe_file_stem(&mechanism.id));
        let path = staging.join(&relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        write_json(&path, mechanism)?;
        files.push(relative);
    }
    let mut scenarios: Vec<&Scenario> = input.scenarios.iter().collect();
    scenarios.sort_by(|a, b| a.id.cmp(&b.id));
    for scenario in scenarios {
        let relative = format!("scenarios/{}.json", safe_file_stem(&scenario.id));
        let path = staging.join(&relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        write_json(&path, scenario)?;
        files.push(relative);
    }
    files.sort();
    Ok(files)
}

fn publish(staging: &Path, out_dir: &Path, files: &[String]) -> Result<()> {
    let existed = out_dir.exists();
    if existed {
        if !out_dir.is_dir() {
            bail!(
                "output destination '{}' exists and is not a directory",
                out_dir.display()
            );
        }
        if fs::read_dir(out_dir)?.next().is_some() {
            bail!(
                "output directory '{}' already exists and is not empty; choose a fresh directory",
                out_dir.display()
            );
        }
    } else {
        fs::create_dir_all(out_dir)?;
    }
    let mut created: Vec<PathBuf> = Vec::new();
    let result = (|| -> Result<()> {
        for relative in files {
            let target = out_dir.join(relative);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(staging.join(relative), &target)?;
            created.push(target);
        }
        Ok(())
    })();
    if let Err(error) = result {
        for path in created {
            let _ = fs::remove_file(path);
        }
        if !existed {
            let _ = fs::remove_dir_all(out_dir);
        }
        return Err(error);
    }
    Ok(())
}

pub fn plan(input: &PlanInput, out_dir: &Path) -> Result<Report> {
    if input.schema_version != 1 {
        bail!("unsupported design plan schema_version");
    }
    if input.unresolved.len() > MAX_ITEMS || input.conflicts.len() > MAX_ITEMS {
        bail!("unresolved/conflict entries exceed the {MAX_ITEMS}-entry limit");
    }
    if input.mechanisms.len() > MAX_ITEMS || input.scenarios.len() > MAX_ITEMS {
        bail!("sidecar entries exceed the {MAX_ITEMS}-entry limit");
    }
    validate_ids(
        input.mechanisms.iter().map(|item| item.id.as_str()),
        "mechanism",
    )?;
    validate_ids(
        input.scenarios.iter().map(|item| item.id.as_str()),
        "scenario",
    )?;

    if input.anchors.len() > MAX_ITEMS {
        bail!("anchors exceed the {MAX_ITEMS}-entry limit");
    }
    for anchor in &input.anchors {
        if anchor.device.trim().is_empty() || anchor.device.chars().count() > 64 {
            bail!("anchor device ids must contain 1 to 64 characters");
        }
        if anchor.landmark.trim().is_empty() || anchor.landmark.chars().count() > 128 {
            bail!("anchor landmark ids must contain 1 to 128 characters");
        }
    }

    let machine_bytes = serde_json::to_vec(&input.machine)?;
    let machine = design::parse(&machine_bytes)?;
    let mut counts = Counts {
        devices: machine.devices.len(),
        ..Counts::default()
    };
    if let Some(hardware) = &input.hardware {
        counts.switches = hardware.switches.len();
        counts.coils = hardware.coils.len();
        counts.lamps = hardware.lamps.len();
    }
    if let Some(layout) = &input.layout {
        counts.landmarks = layout.landmarks.len();
        counts.shots = layout.shots.len();
    }
    counts.mechanisms = input.mechanisms.len();
    counts.scenarios = input.scenarios.len();

    let mut machine_value = input.machine.clone();
    let mut issues = Vec::new();
    for unresolved in &input.unresolved {
        issues.push(Issue {
            code: "needs_evidence",
            message: format!(
                "{} '{}' requests: {}",
                unresolved.kind, unresolved.id, unresolved.requested_measurement
            ),
        });
    }
    for conflict in &input.conflicts {
        issues.push(Issue {
            code: "conflicting_evidence",
            message: conflict.clone(),
        });
    }
    let mut seen_anchor_devices = BTreeSet::new();
    let mut anchors_resolved = 0usize;
    for anchor in &input.anchors {
        if !seen_anchor_devices.insert(anchor.device.to_ascii_lowercase()) {
            issues.push(Issue {
                code: "anchor_conflict",
                message: format!("device '{}' is anchored more than once", anchor.device),
            });
            continue;
        }
        let landmark = input.layout.as_ref().and_then(|layout| {
            layout
                .landmarks
                .iter()
                .find(|landmark| landmark.id == anchor.landmark)
        });
        let device = machine_value
            .get_mut("devices")
            .and_then(|value| value.as_array_mut())
            .and_then(|devices| {
                devices.iter_mut().find(|device| {
                    device
                        .get("id")
                        .and_then(|id| id.as_str())
                        .is_some_and(|id| id.eq_ignore_ascii_case(&anchor.device))
                })
            });
        let mut valid = true;
        if landmark.is_none() {
            issues.push(Issue {
                code: "anchor_unresolved",
                message: format!(
                    "device '{}' anchor references missing landmark '{}'",
                    anchor.device, anchor.landmark
                ),
            });
            valid = false;
        }
        if device.is_none() {
            issues.push(Issue {
                code: "anchor_target_invalid",
                message: format!("anchor references missing device '{}'", anchor.device),
            });
            valid = false;
        }
        if !valid {
            continue;
        }
        let landmark = landmark.expect("checked landmark");
        let device = device.expect("checked device");
        if device.get("x").is_none() || device.get("y").is_none() {
            issues.push(Issue {
                code: "anchor_target_invalid",
                message: format!("device '{}' does not accept an x/y anchor", anchor.device),
            });
            continue;
        }
        let Some(x) =
            serde_json::Number::from_f64(f64::from(landmark.x)).map(serde_json::Value::Number)
        else {
            issues.push(Issue {
                code: "invalid_measurement",
                message: format!("landmark '{}' has a non-finite x", anchor.landmark),
            });
            continue;
        };
        let Some(y) =
            serde_json::Number::from_f64(f64::from(landmark.y)).map(serde_json::Value::Number)
        else {
            issues.push(Issue {
                code: "invalid_measurement",
                message: format!("landmark '{}' has a non-finite y", anchor.landmark),
            });
            continue;
        };
        device["x"] = x;
        device["y"] = y;
        anchors_resolved += 1;
    }
    if !issues.is_empty() {
        return Ok(Report {
            schema_version: 1,
            status: "needs_evidence",
            output_dir: None,
            files: Vec::new(),
            counts,
            unresolved: input.unresolved.clone(),
            conflicts: input.conflicts.clone(),
            anchors_resolved,
            issues,
            note: "No design files were written while evidence is unresolved, conflicting or anchor resolution failed.",
        });
    }

    if out_dir.exists() {
        if !out_dir.is_dir() {
            bail!(
                "output destination '{}' exists and is not a directory",
                out_dir.display()
            );
        }
        if fs::read_dir(out_dir)?.next().is_some() {
            bail!(
                "output directory '{}' already exists and is not empty; choose a fresh directory",
                out_dir.display()
            );
        }
    }

    let staging = tempfile::Builder::new()
        .prefix(".vpx-mcp-plan-")
        .tempdir()
        .context("cannot create staging directory")?;
    let files = write_staging(input, &machine_value, staging.path())?;
    let check = match design_spec::evaluate(&staging.path().join("machine.json"), staging.path()) {
        Ok(check) => check,
        Err(error) => {
            return Ok(Report {
                schema_version: 1,
                status: "needs_evidence",
                output_dir: None,
                files: Vec::new(),
                counts,
                unresolved: input.unresolved.clone(),
                conflicts: input.conflicts.clone(),
                anchors_resolved,
                issues: vec![Issue {
                    code: "spec_needs_evidence",
                    message: format!("{error:#}"),
                }],
                note: "The assembled design failed specification validation. Nothing was published.",
            });
        }
    };
    if check.status != "ready" {
        return Ok(Report {
            schema_version: 1,
            status: "needs_evidence",
            output_dir: None,
            files: Vec::new(),
            counts,
            unresolved: input.unresolved.clone(),
            conflicts: input.conflicts.clone(),
            anchors_resolved,
            issues: check
                .issues
                .iter()
                .map(|issue| Issue {
                    code: "spec_needs_evidence",
                    message: format!("{}: {}", issue.file, issue.message),
                })
                .collect(),
            note: "The assembled design failed specification validation. Nothing was published.",
        });
    }

    publish(staging.path(), out_dir, &files)?;
    Ok(Report {
        schema_version: 1,
        status: "planned",
        output_dir: Some(out_dir.display().to_string()),
        files,
        counts,
        unresolved: Vec::new(),
        conflicts: Vec::new(),
        anchors_resolved,
        issues: Vec::new(),
        note: "Static design files only. No table was compiled and no player was launched.",
    })
}

struct Options {
    input: PathBuf,
    out_dir: PathBuf,
}

fn parse_args(args: Vec<std::ffi::OsString>) -> Result<Options> {
    let mut args = args.into_iter();
    let mut input = None;
    let mut out_dir = None;
    while let Some(value) = args.next() {
        let text = value
            .into_string()
            .map_err(|_| anyhow::anyhow!("arguments must be Unicode"))?;
        let flag = match text.as_str() {
            "--input" => "--input",
            "--out-dir" => "--out-dir",
            other => bail!("unknown option {other}"),
        };
        let value = args
            .next()
            .and_then(|value| value.into_string().ok())
            .with_context(|| format!("{flag} requires a value"))?;
        match flag {
            "--input" => {
                if input.replace(PathBuf::from(value)).is_some() {
                    bail!("--input may be supplied once");
                }
            }
            _ => {
                if out_dir.replace(PathBuf::from(value)).is_some() {
                    bail!("--out-dir may be supplied once");
                }
            }
        }
    }
    Ok(Options {
        input: input.context("--input is required")?,
        out_dir: out_dir.context("--out-dir is required")?,
    })
}

pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    let options = match parse_args(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_DESIGN_PLAN_INVALID_INPUT: {error}");
            return 2;
        }
    };
    if let Ok(metadata) = fs::metadata(&options.input)
        && metadata.len() > MAX_PLAN_BYTES
    {
        eprintln!("VPX_DESIGN_PLAN_INVALID_INPUT: plan input exceeds the 1 MiB limit");
        return 2;
    }
    let bytes = match fs::read(&options.input) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("VPX_DESIGN_PLAN_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let input: PlanInput = match serde_json::from_slice(&bytes) {
        Ok(input) => input,
        Err(error) => {
            eprintln!("VPX_DESIGN_PLAN_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let report = match plan(&input, &options.out_dir) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("VPX_DESIGN_PLAN_INVALID_INPUT: {error:#}");
            return 2;
        }
    };
    let text = match serde_json::to_vec_pretty(&report) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("VPX_DESIGN_PLAN_OUTPUT_ERROR: {error}");
            return 4;
        }
    };
    let mut stdout = std::io::stdout().lock();
    if let Err(error) = stdout
        .write_all(&text)
        .and_then(|()| stdout.write_all(b"\n"))
        .and_then(|()| stdout.flush())
    {
        eprintln!("VPX_DESIGN_PLAN_OUTPUT_ERROR: {error}");
        return 4;
    }
    if report.status == "planned" { 0 } else { 3 }
}
