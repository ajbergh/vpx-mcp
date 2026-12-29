//! Phase B: versioned hardware, layout, mechanism and scenario specifications
//! with cross-reference validation against the device list of one design.
use crate::design;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

const MAX_SPEC_BYTES: u64 = 512 * 1024;
const MAX_ITEMS: usize = 4096;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Hardware {
    pub schema_version: u32,
    #[serde(default)]
    pub controller: Option<String>,
    #[serde(default)]
    pub rom: Option<String>,
    #[serde(default)]
    pub switches: Vec<Binding>,
    #[serde(default)]
    pub coils: Vec<Binding>,
    #[serde(default)]
    pub lamps: Vec<Binding>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub id: String,
    pub number: u32,
    #[serde(default)]
    pub device: Option<String>,
    #[serde(default)]
    pub event: Option<String>,
    #[serde(default)]
    pub inverted: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    pub schema_version: u32,
    #[serde(default)]
    pub landmarks: Vec<Landmark>,
    #[serde(default)]
    pub shots: Vec<Shot>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Landmark {
    pub id: String,
    pub x: f32,
    pub y: f32,
    #[serde(default)]
    pub uncertainty_vpu: Option<f32>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Shot {
    pub id: String,
    #[serde(default)]
    pub devices: Vec<String>,
    #[serde(default)]
    pub required: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MechanismSpec {
    pub schema_version: u32,
    pub id: String,
    pub kind: String,
    #[serde(default)]
    pub devices: Vec<String>,
    #[serde(default)]
    pub states: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    pub schema_version: u32,
    pub id: String,
    #[serde(default)]
    pub steps: Vec<ScenarioStep>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ScenarioStep {
    /// `input` or `observe` or `wait`.
    pub action: String,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub value: Option<String>,
    #[serde(default)]
    pub within_ms: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub schema_version: u32,
    /// `ready` or `needs_evidence`.
    pub status: &'static str,
    pub design: String,
    pub files: Vec<String>,
    pub counts: Counts,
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
    pub file: String,
    pub reference: Option<String>,
    pub message: String,
}

fn read_spec<T: serde::de::DeserializeOwned>(path: &Path, label: &str) -> Result<T> {
    let metadata = fs::metadata(path)?;
    if metadata.len() > MAX_SPEC_BYTES {
        bail!("{label} exceeds the {MAX_SPEC_BYTES}-byte limit");
    }
    let bytes = fs::read(path)?;
    serde_json::from_slice(&bytes)
        .with_context(|| format!("{} is not a valid {label}", path.display()))
}

fn check_version(version: u32, file: &str) -> Result<()> {
    if version != 1 {
        bail!("{file} has unsupported schema_version {version}");
    }
    Ok(())
}

fn unique<'a>(seen: &mut BTreeSet<String>, id: &str, file: &str, issues: &mut Vec<Issue>) {
    if id.trim().is_empty() || id.len() > 128 {
        issues.push(Issue {
            code: "invalid_id",
            file: file.to_owned(),
            reference: Some(id.to_owned()),
            message: format!("id '{id}' must contain 1 to 128 characters"),
        });
        return;
    }
    if !seen.insert(id.to_ascii_lowercase()) {
        issues.push(Issue {
            code: "duplicate_id",
            file: file.to_owned(),
            reference: Some(id.to_owned()),
            message: format!("id '{id}' is declared more than once in {file}"),
        });
    }
}

fn check_device(device: &str, devices: &BTreeSet<String>, file: &str, issues: &mut Vec<Issue>) {
    if !devices.contains(&device.to_ascii_lowercase()) {
        issues.push(Issue {
            code: "unknown_device",
            file: file.to_owned(),
            reference: Some(device.to_owned()),
            message: format!("{file} references device '{device}' that is not in the design"),
        });
    }
}

/// Evaluates one design directory. Read-only.
pub fn evaluate(design_path: &Path, dir: &Path) -> Result<Report> {
    let bytes =
        fs::read(design_path).with_context(|| format!("cannot read {}", design_path.display()))?;
    let machine = design::parse(&bytes)?;
    let devices: BTreeSet<String> = machine
        .devices
        .iter()
        .map(|device| device.id().to_ascii_lowercase())
        .collect();
    let mut counts = Counts {
        devices: machine.devices.len(),
        ..Counts::default()
    };
    let mut files = Vec::new();
    let mut issues = Vec::new();
    let mut binding_ids_by_name: BTreeSet<String> = BTreeSet::new();

    if !dir.is_dir() {
        bail!(
            "spec directory '{}' does not exist or is not a directory",
            dir.display()
        );
    }

    let hardware_path = dir.join("hardware.json");
    if hardware_path.exists() {
        files.push("hardware.json".into());
        let hardware: Hardware = read_spec(&hardware_path, "hardware spec")?;
        check_version(hardware.schema_version, "hardware.json")?;
        for count in [
            hardware.switches.len(),
            hardware.coils.len(),
            hardware.lamps.len(),
        ] {
            if count > MAX_ITEMS {
                bail!("hardware bindings exceed the {MAX_ITEMS}-entry limit");
            }
        }
        let mut binding_ids = BTreeSet::new();
        for (kind, bindings) in [
            ("switch", &hardware.switches),
            ("coil", &hardware.coils),
            ("lamp", &hardware.lamps),
        ] {
            let mut numbers = BTreeSet::new();
            for binding in bindings {
                unique(&mut binding_ids, &binding.id, "hardware.json", &mut issues);
                if !binding.id.is_empty()
                    && binding.id.len() <= 128
                    && !binding
                        .id
                        .chars()
                        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
                {
                    issues.push(Issue {
                        code: "invalid_id",
                        file: "hardware.json".into(),
                        reference: Some(binding.id.clone()),
                        message: format!(
                            "{kind} binding id '{}' must use ASCII letters, digits, '.', '_' or '-'",
                            binding.id
                        ),
                    });
                }
                binding_ids_by_name.insert(binding.id.to_ascii_lowercase());
                if !numbers.insert(binding.number) {
                    issues.push(Issue {
                        code: "duplicate_number",
                        file: "hardware.json".into(),
                        reference: Some(binding.id.clone()),
                        message: format!(
                            "{kind} number {} is bound more than once",
                            binding.number
                        ),
                    });
                }
                if let Some(device) = &binding.device {
                    check_device(device, &devices, "hardware.json", &mut issues);
                }
            }
            match kind {
                "switch" => counts.switches = bindings.len(),
                "coil" => counts.coils = bindings.len(),
                _ => counts.lamps = bindings.len(),
            }
        }
    }

    let layout_path = dir.join("layout.json");
    if layout_path.exists() {
        files.push("layout.json".into());
        let layout: Layout = read_spec(&layout_path, "layout spec")?;
        check_version(layout.schema_version, "layout.json")?;
        if layout.landmarks.len() > MAX_ITEMS || layout.shots.len() > MAX_ITEMS {
            bail!("layout entries exceed the {MAX_ITEMS}-entry limit");
        }
        let mut ids = BTreeSet::new();
        for landmark in &layout.landmarks {
            unique(&mut ids, &landmark.id, "layout.json", &mut issues);
            if !landmark.x.is_finite() || !landmark.y.is_finite() {
                issues.push(Issue {
                    code: "invalid_measurement",
                    file: "layout.json".into(),
                    reference: Some(landmark.id.clone()),
                    message: format!("landmark '{}' has a non-finite position", landmark.id),
                });
            }
            if let Some(uncertainty) = landmark.uncertainty_vpu
                && (!uncertainty.is_finite() || uncertainty < 0.0)
            {
                issues.push(Issue {
                    code: "invalid_measurement",
                    file: "layout.json".into(),
                    reference: Some(landmark.id.clone()),
                    message: format!(
                        "landmark '{}' uncertainty must be finite and non-negative",
                        landmark.id
                    ),
                });
            }
        }
        for shot in &layout.shots {
            unique(&mut ids, &shot.id, "layout.json", &mut issues);
            if shot.devices.is_empty() && shot.required {
                issues.push(Issue {
                    code: "needs_evidence",
                    file: "layout.json".into(),
                    reference: Some(shot.id.clone()),
                    message: format!("required shot '{}' has no device path", shot.id),
                });
            }
            for device in &shot.devices {
                check_device(device, &devices, "layout.json", &mut issues);
            }
        }
        counts.landmarks = layout.landmarks.len();
        counts.shots = layout.shots.len();
    }

    let mechanisms_dir = dir.join("mechanisms");
    if mechanisms_dir.is_dir() {
        let mut entries: Vec<PathBuf> = Vec::new();
        for entry in fs::read_dir(&mechanisms_dir)? {
            let path = entry?.path();
            if path.is_file()
                && path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
            {
                entries.push(path);
            }
        }
        entries.sort();
        if entries.len() > MAX_ITEMS {
            bail!("mechanism specs exceed the {MAX_ITEMS}-file limit");
        }
        let mut mechanism_ids = BTreeSet::new();
        for path in entries {
            let name = format!(
                "mechanisms/{}",
                path.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default()
            );
            files.push(name.clone());
            let mechanism: MechanismSpec = read_spec(&path, "mechanism spec")?;
            check_version(mechanism.schema_version, &name)?;
            if mechanism.devices.len() > MAX_ITEMS || mechanism.states.len() > MAX_ITEMS {
                bail!("mechanism arrays exceed the {MAX_ITEMS}-entry limit");
            }
            unique(&mut mechanism_ids, &mechanism.id, &name, &mut issues);
            if mechanism.kind.trim().is_empty() {
                issues.push(Issue {
                    code: "invalid_id",
                    file: name.clone(),
                    reference: Some(mechanism.id.clone()),
                    message: format!("mechanism '{}' needs a kind", mechanism.id),
                });
            }
            for device in &mechanism.devices {
                check_device(device, &devices, &name, &mut issues);
            }
            counts.mechanisms += 1;
        }
    }

    let scenarios_dir = dir.join("scenarios");
    if scenarios_dir.is_dir() {
        let mut entries: Vec<PathBuf> = Vec::new();
        for entry in fs::read_dir(&scenarios_dir)? {
            let path = entry?.path();
            if path.is_file()
                && path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
            {
                entries.push(path);
            }
        }
        entries.sort();
        if entries.len() > MAX_ITEMS {
            bail!("scenario specs exceed the {MAX_ITEMS}-file limit");
        }
        let mut scenario_ids = BTreeSet::new();
        for path in entries {
            let name = format!(
                "scenarios/{}",
                path.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default()
            );
            files.push(name.clone());
            let scenario: Scenario = read_spec(&path, "scenario spec")?;
            check_version(scenario.schema_version, &name)?;
            if scenario.steps.len() > MAX_ITEMS {
                bail!("scenario steps exceed the {MAX_ITEMS}-entry limit");
            }
            unique(&mut scenario_ids, &scenario.id, &name, &mut issues);
            if scenario.steps.is_empty() {
                issues.push(Issue {
                    code: "needs_evidence",
                    file: name.clone(),
                    reference: Some(scenario.id.clone()),
                    message: format!("scenario '{}' has no steps", scenario.id),
                });
            }
            for (index, step) in scenario.steps.iter().enumerate() {
                if !matches!(step.action.as_str(), "input" | "observe" | "wait") {
                    issues.push(Issue {
                        code: "invalid_step",
                        file: name.clone(),
                        reference: Some(scenario.id.clone()),
                        message: format!(
                            "scenario step {index} action '{}' is not supported",
                            step.action
                        ),
                    });
                    continue;
                }
                if step.action == "wait" && step.within_ms.is_none() {
                    issues.push(Issue {
                        code: "invalid_step",
                        file: name.clone(),
                        reference: Some(scenario.id.clone()),
                        message: format!("scenario step {index} wait needs within_ms"),
                    });
                }
                if matches!(step.action.as_str(), "input" | "observe") {
                    match step.target.as_deref() {
                        Some(target) if !target.trim().is_empty() => {
                            if !binding_ids_by_name.is_empty()
                                && !binding_ids_by_name.contains(&target.to_ascii_lowercase())
                            {
                                issues.push(Issue {
                                    code: "unknown_binding",
                                    file: name.clone(),
                                    reference: Some(target.to_owned()),
                                    message: format!(
                                        "scenario step {index} references unknown binding '{target}'"
                                    ),
                                });
                            }
                        }
                        _ => issues.push(Issue {
                            code: "invalid_step",
                            file: name.clone(),
                            reference: Some(scenario.id.clone()),
                            message: format!("scenario step {index} needs a target"),
                        }),
                    }
                }
            }
            counts.scenarios += 1;
        }
    }

    Ok(Report {
        schema_version: 1,
        status: if issues.is_empty() {
            "ready"
        } else {
            "needs_evidence"
        },
        design: design_path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        files,
        counts,
        issues,
        note: "Static specification validation only. Missing sidecar files are not required here; a full build plan must declare its required inputs.",
    })
}

struct Options {
    design: std::path::PathBuf,
    dir: std::path::PathBuf,
}

fn parse_args(args: Vec<std::ffi::OsString>) -> Result<Options> {
    let mut args = args.into_iter();
    let mut design = None;
    let mut dir = None;
    while let Some(value) = args.next() {
        let text = value
            .into_string()
            .map_err(|_| anyhow::anyhow!("arguments must be Unicode"))?;
        let flag = match text.as_str() {
            "--design" => "--design",
            "--dir" => "--dir",
            other => bail!("unknown option {other}"),
        };
        let value = args
            .next()
            .and_then(|value| value.into_string().ok())
            .with_context(|| format!("{flag} requires a value"))?;
        match flag {
            "--design" => {
                if design.replace(std::path::PathBuf::from(value)).is_some() {
                    bail!("--design may be supplied once");
                }
            }
            _ => {
                if dir.replace(std::path::PathBuf::from(value)).is_some() {
                    bail!("--dir may be supplied once");
                }
            }
        }
    }
    let design = design.context("--design is required")?;
    let dir = dir.unwrap_or_else(|| {
        design
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| std::path::PathBuf::from("."))
    });
    Ok(Options { design, dir })
}

/// Entry point for `--design-check`. Exit codes: 0 ready, 2 invalid input,
/// 3 needs evidence, 4 output error.
pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    let options = match parse_args(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_DESIGN_CHECK_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let report = match evaluate(&options.design, &options.dir) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("VPX_DESIGN_CHECK_INVALID_INPUT: {error:#}");
            return 2;
        }
    };
    let text = match serde_json::to_vec_pretty(&report) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("VPX_DESIGN_CHECK_OUTPUT_ERROR: {error}");
            return 4;
        }
    };
    let mut stdout = std::io::stdout().lock();
    if let Err(error) = stdout
        .write_all(&text)
        .and_then(|()| stdout.write_all(b"\n"))
        .and_then(|()| stdout.flush())
    {
        eprintln!("VPX_DESIGN_CHECK_OUTPUT_ERROR: {error}");
        return 4;
    }
    if report.status == "ready" { 0 } else { 3 }
}
