//! Phase B: deterministic design planner from one typed plan input.
//!
//! The planner assembles a fresh design directory (`machine.json` plus
//! optional hardware, layout, mechanism and scenario sidecars), refuses to
//! overwrite anything and withholds output while unresolved facts or conflicts
//! remain.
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
    pub unresolved: Vec<Unresolved>,
    #[serde(default)]
    pub conflicts: Vec<String>,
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
    if stem.is_empty() { "item".into() } else { stem }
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

    if !input.unresolved.is_empty() || !input.conflicts.is_empty() {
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
        return Ok(Report {
            schema_version: 1,
            status: "needs_evidence",
            output_dir: None,
            files: Vec::new(),
            counts,
            unresolved: input.unresolved.clone(),
            conflicts: input.conflicts.clone(),
            issues,
            note: "No design files were written while evidence is unresolved or conflicting.",
        });
    }

    if out_dir.exists() {
        let mut entries = fs::read_dir(out_dir)?;
        if entries.next().is_some() {
            bail!(
                "output directory '{}' already exists and is not empty; choose a fresh directory",
                out_dir.display()
            );
        }
    } else {
        fs::create_dir_all(out_dir)?;
    }

    let mut files = Vec::new();
    write_json(&out_dir.join("machine.json"), &input.machine)?;
    files.push("machine.json".to_owned());
    if let Some(hardware) = &input.hardware {
        write_json(&out_dir.join("hardware.json"), hardware)?;
        files.push("hardware.json".to_owned());
    }
    if let Some(layout) = &input.layout {
        write_json(&out_dir.join("layout.json"), layout)?;
        files.push("layout.json".to_owned());
    }
    let mut seen_stems = BTreeSet::new();
    let mut mechanisms: Vec<&MechanismSpec> = input.mechanisms.iter().collect();
    mechanisms.sort_by(|a, b| a.id.cmp(&b.id));
    for mechanism in mechanisms {
        let stem = safe_file_stem(&mechanism.id);
        if !seen_stems.insert(stem.clone()) {
            bail!(
                "mechanism id '{}' collides with another filename",
                mechanism.id
            );
        }
        let relative = format!("mechanisms/{stem}.json");
        let path = out_dir.join(&relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        write_json(&path, mechanism)?;
        files.push(relative);
    }
    let mut scenario_stems = BTreeSet::new();
    let mut scenarios: Vec<&Scenario> = input.scenarios.iter().collect();
    scenarios.sort_by(|a, b| a.id.cmp(&b.id));
    for scenario in scenarios {
        let stem = safe_file_stem(&scenario.id);
        if !scenario_stems.insert(stem.clone()) {
            bail!(
                "scenario id '{}' collides with another filename",
                scenario.id
            );
        }
        let relative = format!("scenarios/{stem}.json");
        let path = out_dir.join(&relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        write_json(&path, scenario)?;
        files.push(relative);
    }
    files.sort();

    // Validate the assembled specification with the Phase B checker.
    let check = design_spec::evaluate(&out_dir.join("machine.json"), out_dir)?;
    if check.status != "ready" {
        let _ = fs::remove_dir_all(out_dir);
        return Ok(Report {
            schema_version: 1,
            status: "needs_evidence",
            output_dir: None,
            files: Vec::new(),
            counts,
            unresolved: input.unresolved.clone(),
            conflicts: input.conflicts.clone(),
            issues: check
                .issues
                .iter()
                .map(|issue| Issue {
                    code: "spec_needs_evidence",
                    message: format!("{}: {}", issue.file, issue.message),
                })
                .collect(),
            note: "The assembled design failed specification validation and was removed.",
        });
    }

    Ok(Report {
        schema_version: 1,
        status: "planned",
        output_dir: Some(out_dir.display().to_string()),
        files,
        counts,
        unresolved: Vec::new(),
        conflicts: Vec::new(),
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
