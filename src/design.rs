//! Design compiler: one versioned machine model compiled into a fresh run
//! directory with a generated-file ownership manifest.
//!
//! Phase 03 compiles the bootstrap only: stored table metadata, measured
//! playfield bounds and an empty script into a new 1072 or 1080 candidate.
//! Device recipes arrive in later phases. The compiler never overwrites a
//! source, never reuses a run directory that holds another attempt and never
//! silently replaces a requested VPW profile with the blank control.
use crate::{
    baseline::sha256,
    change_plan::sha,
    vpw_resources::{self},
};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use vpin::vpx;

pub const SUPPORTED_FORMATS: [u32; 2] = [1072, 1080];
const MAX_DESIGN_BYTES: u64 = 256 * 1024;
const SETUP_LINK: &str =
    "https://vpuniverse.com/files/file/7787-vpin-workshop-example-resource-table/";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Profile {
    /// Default: stage a private copy of the pinned VPW Basic variant.
    VpwBasic,
    /// Clean layout plus explicitly selected systems from the resource examples.
    VpwModules,
    /// No VPW dependency; the deterministic regression control.
    Blank,
}

impl Profile {
    pub fn name(self) -> &'static str {
        match self {
            Self::VpwBasic => "vpw-basic",
            Self::VpwModules => "vpw-modules",
            Self::Blank => "blank",
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Machine {
    pub schema_version: u32,
    #[serde(default = "default_profile")]
    pub profile: Profile,
    #[serde(default = "default_format")]
    pub format_version: u32,
    pub table: TableInfo,
    pub bounds: Bounds,
    #[serde(default = "default_balls")]
    pub balls: u32,
    #[serde(default)]
    pub assumptions: Vec<String>,
    /// Explicit system selection for `vpw-modules`. Empty for other profiles.
    #[serde(default)]
    pub modules: Vec<String>,
    /// Playfield slope in degrees, stored as both the minimum and maximum.
    #[serde(default)]
    pub slope_degrees: Option<f32>,
    /// Glass height above the playfield at the top of the table, in VPU.
    #[serde(default)]
    pub glass_top_height: Option<f32>,
    /// Glass height above the playfield at the bottom of the table, in VPU.
    #[serde(default)]
    pub glass_bottom_height: Option<f32>,
    /// Typed device recipes for the playable strip. Empty builds a bootstrap.
    #[serde(default)]
    pub devices: Vec<crate::strip::Device>,
}

fn default_profile() -> Profile {
    Profile::VpwBasic
}
fn default_format() -> u32 {
    1080
}
fn default_balls() -> u32 {
    3
}

#[derive(Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TableInfo {
    pub name: String,
    pub author: String,
    #[serde(default)]
    pub version: Option<String>,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Bounds {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Bounds {
    fn validate(&self) -> Result<()> {
        for (label, value) in [
            ("left", self.left),
            ("top", self.top),
            ("right", self.right),
            ("bottom", self.bottom),
        ] {
            if !value.is_finite() {
                bail!("bounds.{label} must be finite");
            }
        }
        if self.right <= self.left || self.bottom <= self.top {
            bail!("bounds must have a positive width and height");
        }
        Ok(())
    }
}

#[derive(Debug, Serialize)]
pub struct CompileReport {
    pub schema_version: u32,
    pub status: &'static str,
    pub issues: Vec<Issue>,
    pub design: DesignIdentity,
    pub profile: &'static str,
    pub format_version: u32,
    pub candidate: Option<CandidateReport>,
    pub ownership: Option<OwnershipReport>,
    pub resources: Option<ResourceReport>,
    pub semantic_snapshot_sha256: Option<String>,
    /// Present when the design carried device recipes for the playable strip.
    pub strip: Option<crate::strip::StripReport>,
    pub note: &'static str,
}

#[derive(Debug, Serialize)]
pub struct Issue {
    pub code: &'static str,
    pub message: String,
}

#[derive(Debug, Serialize)]
pub struct DesignIdentity {
    pub file_name: String,
    pub sha256: String,
}

#[derive(Debug, Serialize)]
pub struct CandidateReport {
    pub file_name: String,
    pub sha256: String,
    pub bytes: u64,
    pub format_version: u32,
    pub mac_verified: bool,
    pub reopened_game_items: u32,
    pub script_bytes: usize,
    pub bounds: Bounds,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct OwnershipReport {
    pub schema_version: u32,
    pub producer: String,
    pub design_sha256: String,
    pub profile: String,
    pub format_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture_sha256: Option<String>,
    pub generated: Vec<GeneratedFile>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct GeneratedFile {
    pub path: String,
    pub sha256: String,
    pub role: String,
}

#[derive(Debug, Serialize)]
pub struct ResourceReport {
    pub profile: &'static str,
    pub detail: String,
    pub pending: Vec<String>,
}

fn issue(code: &'static str, message: impl Into<String>) -> Issue {
    Issue {
        code,
        message: message.into(),
    }
}

/// Parses one `design/machine.json` document.
pub fn parse(bytes: &[u8]) -> Result<Machine> {
    if bytes.len() as u64 > MAX_DESIGN_BYTES {
        bail!("design exceeds the {MAX_DESIGN_BYTES}-byte limit");
    }
    let machine: Machine =
        serde_json::from_slice(bytes).context("design is not a valid machine document")?;
    if machine.schema_version != 1 {
        bail!(
            "unsupported design schema_version {}",
            machine.schema_version
        );
    }
    if machine.table.name.trim().is_empty() || machine.table.author.trim().is_empty() {
        bail!("table.name and table.author are required");
    }
    if machine.table.name.len() > 256 || machine.table.author.len() > 256 {
        bail!("table metadata is limited to 256 bytes per field");
    }
    if machine.balls == 0 || machine.balls > 10 {
        bail!("balls must be between 1 and 10");
    }
    if machine.assumptions.len() > 64 {
        bail!("assumptions are limited to 64 entries");
    }
    if machine.profile != Profile::VpwModules && !machine.modules.is_empty() {
        bail!("modules are only accepted for the vpw-modules profile");
    }
    if machine.profile == Profile::VpwModules && machine.modules.is_empty() {
        bail!("vpw-modules requires an explicit non-empty modules selection");
    }
    machine.bounds.validate()?;
    if machine
        .slope_degrees
        .is_some_and(|slope| !(0.0..=15.0).contains(&slope))
    {
        bail!("slope_degrees must be between 0 and 15");
    }
    for (label, value) in [
        ("glass_top_height", machine.glass_top_height),
        ("glass_bottom_height", machine.glass_bottom_height),
    ] {
        if value.is_some_and(|height| !(0.0..=1000.0).contains(&height)) {
            bail!("{label} must be between 0 and 1000 VPU");
        }
    }
    if machine.devices.len() > 1024 {
        bail!("devices are limited to 1024 entries");
    }
    Ok(machine)
}

/// Hash of the deterministic semantic expansion of one table.
pub fn semantic_snapshot(path: &Path) -> Result<String> {
    let table =
        vpx::read(path).map_err(|error| anyhow::anyhow!("Cannot read candidate: {error}"))?;
    let staging = tempfile::tempdir()?;
    vpx::expanded::write(
        &table,
        &staging.path(),
        &vpx::expanded::ExpandOptions::new(),
    )
    .map_err(|error| anyhow::anyhow!("Expansion failed: {error}"))?;
    let mut entries = Vec::new();
    for entry in walkdir::WalkDir::new(staging.path()).sort_by_file_name() {
        let entry = entry?;
        if entry.file_type().is_file() {
            let relative = entry
                .path()
                .strip_prefix(staging.path())?
                .to_string_lossy()
                .replace('\\', "/");
            entries.push((relative, sha256(&fs::read(entry.path())?)));
        }
    }
    entries.sort();
    let mut hasher = sha2::Sha256::default();
    use sha2::Digest;
    for (relative, digest) in entries {
        hasher.update(relative.as_bytes());
        hasher.update([0]);
        hasher.update(digest.as_bytes());
        hasher.update([0]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .with_context(|| format!("Cannot create {}", path.display()))?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

fn candidate_report(path: &Path) -> Option<CandidateReport> {
    let digest = sha(&fs::read(path).ok()?);
    let mut file = vpx::open(path).ok()?;
    let version = file.read_version().ok()?.u32();
    let gamedata = file.read_gamedata().ok()?;
    Some(CandidateReport {
        file_name: "candidate.vpx".into(),
        sha256: digest,
        bytes: fs::metadata(path).ok()?.len(),
        format_version: version,
        mac_verified: crate::apply_plan::require_mac(path).is_ok(),
        reopened_game_items: gamedata.gameitems_size,
        script_bytes: gamedata.code.string.len(),
        bounds: Bounds {
            left: gamedata.left,
            top: gamedata.top,
            right: gamedata.right,
            bottom: gamedata.bottom,
        },
    })
}

fn report_for(
    machine: &Machine,
    design: &DesignIdentity,
    status: &'static str,
    issues: Vec<Issue>,
    candidate: Option<CandidateReport>,
    ownership: Option<OwnershipReport>,
    resources: Option<ResourceReport>,
    snapshot: Option<String>,
) -> CompileReport {
    CompileReport {
        schema_version: 1,
        status,
        issues,
        design: DesignIdentity {
            file_name: design.file_name.clone(),
            sha256: design.sha256.clone(),
        },
        profile: machine.profile.name(),
        format_version: machine.format_version,
        candidate,
        ownership,
        resources,
        semantic_snapshot_sha256: snapshot,
        strip: None,
        note: "A compiled candidate is a deterministic bootstrap. It has not been launched in Visual Pinball and no gameplay is claimed.",
    }
}

/// Compiles one design into `run_root`, a directory owned by one attempt.
pub fn compile(design_path: &Path, run_root: &Path) -> Result<CompileReport> {
    compile_with_rules(design_path, run_root, None)
}

/// Compiles one design, optionally appending a generated rules module.
pub fn compile_with_rules(
    design_path: &Path,
    run_root: &Path,
    rules_path: Option<&Path>,
) -> Result<CompileReport> {
    compile_inputs(design_path, run_root, rules_path, None)
}

pub(crate) fn compile_with_texture(
    design_path: &Path,
    run_root: &Path,
    texture: vpx::image::ImageData,
) -> Result<CompileReport> {
    compile_inputs(design_path, run_root, None, Some(texture))
}

fn compile_inputs(
    design_path: &Path,
    run_root: &Path,
    rules_path: Option<&Path>,
    texture: Option<vpx::image::ImageData>,
) -> Result<CompileReport> {
    let design_bytes =
        fs::read(design_path).with_context(|| format!("Cannot read {}", design_path.display()))?;
    let design_sha256 = sha(&design_bytes);
    let machine = parse(&design_bytes)?;
    let (rules_script, rules_sha256, rules_events) = if let Some(path) = rules_path {
        if let Ok(metadata) = fs::metadata(path)
            && metadata.len() > crate::rules::MAX_RULES_BYTES
        {
            bail!("rules file exceeds the 512 KiB limit");
        }
        let bytes =
            fs::read(path).with_context(|| format!("Cannot read rules {}", path.display()))?;
        if bytes.len() as u64 > crate::rules::MAX_RULES_BYTES {
            bail!("rules file exceeds the 512 KiB limit");
        }
        let digest = sha(&bytes);
        let doc: crate::rules::RulesDoc =
            serde_json::from_slice(&bytes).context("rules file is not a valid rules document")?;
        if doc.balls != machine.balls {
            bail!(
                "rules balls ({}) must match machine balls ({})",
                doc.balls,
                machine.balls
            );
        }
        let events: Vec<String> = doc.events.iter().map(|entry| entry.event.clone()).collect();
        (Some(crate::rules::generate(&doc)?), Some(digest), events)
    } else {
        (None, None, Vec::new())
    };
    let design = DesignIdentity {
        file_name: design_path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        sha256: design_sha256.clone(),
    };
    let mut issues = Vec::new();
    let blocked = |issues: Vec<Issue>,
                   resources: Option<ResourceReport>,
                   machine: &Machine,
                   design: &DesignIdentity| {
        report_for(
            machine, design, "blocked", issues, None, None, resources, None,
        )
    };

    if !SUPPORTED_FORMATS.contains(&machine.format_version) {
        issues.push(issue(
            "unsupported_format",
            format!(
                "format_version {} is not one of the supported construct targets {:?}",
                machine.format_version, SUPPORTED_FORMATS
            ),
        ));
        return Ok(blocked(issues, None, &machine, &design));
    }

    // Resource profiles must find their pinned local package before anything
    // is written. A requested VPW build is never downgraded to blank.
    let mut staged_donor: Option<Vec<u8>> = None;
    let mut resources: Option<ResourceReport> = None;
    if machine.profile != Profile::Blank {
        let doctor = vpw_resources::doctor_from_env();
        let wanted = match machine.profile {
            Profile::VpwBasic => "basic",
            Profile::VpwModules => "reference",
            Profile::Blank => unreachable!(),
        };
        let found = doctor
            .variants
            .iter()
            .find(|variant| variant.classification == wanted && variant.readable);
        let Some(variant) = found else {
            issues.push(issue(
                if wanted == "basic" {
                    "missing_vpw_basic_resource"
                } else {
                    "missing_vpw_reference_resource"
                },
                format!(
                    "no usable VPW {wanted} variant was found; unpack the local package and set VPX_VPW_RESOURCES_ROOT; see {SETUP_LINK}"
                ),
            ));
            resources = Some(ResourceReport {
                profile: machine.profile.name(),
                detail: format!("required classification '{wanted}' not found"),
                pending: doctor.pending.clone(),
            });
            return Ok(blocked(issues, resources, &machine, &design));
        };
        let bytes = vpw_resources::read_variant(variant)?;
        resources = Some(ResourceReport {
            profile: machine.profile.name(),
            detail: format!(
                "staged the local '{wanted}' variant '{}' ({}) by digest",
                variant.relative_path,
                variant.sha256.clone().unwrap_or_default()
            ),
            pending: doctor.pending.clone(),
        });
        staged_donor = Some(bytes);
    }
    Ok(compile_attempt(
        &machine,
        &design,
        run_root,
        issues,
        resources,
        staged_donor,
        rules_script.as_deref(),
        rules_sha256.as_deref(),
        &rules_events,
        texture,
    )?)
}

fn compile_attempt(
    machine: &Machine,
    design: &DesignIdentity,
    run_root: &Path,
    mut issues: Vec<Issue>,
    resources: Option<ResourceReport>,
    staged_donor: Option<Vec<u8>>,
    rules_script: Option<&str>,
    rules_sha256: Option<&str>,
    rules_events: &[String],
    texture: Option<vpx::image::ImageData>,
) -> Result<CompileReport> {
    let texture_sha256 = texture
        .as_ref()
        .and_then(|image| image.jpeg.as_ref())
        .map(|image| sha(&image.data));
    let manifest_path = run_root.join("ownership.json");
    let candidate_path = run_root.join("candidate.vpx");
    if run_root.exists() && !run_root.is_dir() {
        issues.push(issue(
            "existing_destination",
            "the run destination exists and is not a directory",
        ));
        return Ok(report_for(
            machine, design, "blocked", issues, None, None, resources, None,
        ));
    }
    if manifest_path.exists() {
        let manifest = match fs::read(&manifest_path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<OwnershipReport>(&bytes).ok())
        {
            Some(manifest) => manifest,
            None => {
                issues.push(issue(
                    "ownership_manifest_invalid",
                    "the existing ownership manifest cannot be read",
                ));
                return Ok(report_for(
                    machine, design, "blocked", issues, None, None, resources, None,
                ));
            }
        };
        let recorded = manifest
            .generated
            .iter()
            .find(|file| file.role == "candidate")
            .map(|file| file.sha256.clone());
        let current = fs::read(&candidate_path).ok().map(|bytes| sha(&bytes));
        match (recorded.as_deref(), current.as_deref()) {
            (Some(recorded), Some(current)) if recorded == current => {
                let same_attempt = manifest.producer == "vpx-mcp design-compile 2"
                    && manifest.design_sha256 == design.sha256
                    && manifest.profile == machine.profile.name()
                    && manifest.format_version == machine.format_version
                    && manifest.rules_sha256.as_deref() == rules_sha256
                    && manifest.texture_sha256 == texture_sha256;
                if !same_attempt {
                    issues.push(issue(
                        "design_changed_needs_fresh_run",
                        "the run directory holds another design, profile or format; compile into a fresh attempt directory",
                    ));
                    return Ok(report_for(
                        machine, design, "blocked", issues, None, None, resources, None,
                    ));
                }
                let candidate = candidate_report(&candidate_path);
                let snapshot = semantic_snapshot(&candidate_path).ok();
                let mut report = report_for(
                    machine,
                    design,
                    "already_compiled",
                    issues,
                    candidate,
                    Some(manifest),
                    resources,
                    snapshot,
                );
                if !machine.devices.is_empty() {
                    report.strip = vpx::read(&candidate_path).ok().and_then(|table| {
                        crate::strip::report_existing(&table, &machine.devices, machine.balls).ok()
                    });
                }
                return Ok(report);
            }
            (Some(_), None) => {
                issues.push(issue(
                    "generated_file_missing",
                    "the recorded candidate is missing from the run directory",
                ));
                return Ok(report_for(
                    machine, design, "blocked", issues, None, None, resources, None,
                ));
            }
            _ => {
                issues.push(issue(
                    "conflicting_manual_edit",
                    "the candidate in the run directory differs from its ownership manifest; regeneration stopped",
                ));
                return Ok(report_for(
                    machine, design, "blocked", issues, None, None, resources, None,
                ));
            }
        }
    }
    if run_root.exists()
        && fs::read_dir(run_root)
            .map(|mut entries| entries.next().is_some())
            .unwrap_or(true)
    {
        issues.push(issue(
            "existing_destination_contents",
            "the run destination is not empty and has no ownership manifest",
        ));
        return Ok(report_for(
            machine, design, "blocked", issues, None, None, resources, None,
        ));
    }
    fs::create_dir_all(run_root)
        .with_context(|| format!("Cannot prepare {}", run_root.display()))?;

    // Offline staging: a private copy of the pinned local variant, byte equal
    // to its source. The original is only read.
    let mut files = Vec::new();
    if let Some(bytes) = &staged_donor {
        let donor_dir = run_root.join("donor");
        fs::create_dir_all(&donor_dir)?;
        write_new(&donor_dir.join("vpw-variant.vpx"), bytes)?;
        files.push(GeneratedFile {
            path: "donor/vpw-variant.vpx".into(),
            sha256: sha(bytes),
            role: "staged_donor".into(),
        });
    }
    Ok(build_candidate(
        machine,
        design,
        run_root,
        &manifest_path,
        &candidate_path,
        issues,
        resources,
        files,
        rules_script,
        rules_sha256,
        rules_events,
        texture,
        texture_sha256,
    )?)
}

/// Inserts a statement at the start of the named handler body using line-based,
/// comment/class-aware matching, optional visibility modifiers and tabs.
/// Returns false when the handler is not found. Skips insertion when the body
/// already contains the same statement (case-insensitive).
fn find_handler_body(script: &str, handler: &str) -> Option<(usize, usize)> {
    let mut offset = 0usize;
    let mut class_depth = 0usize;
    for line in script.split_inclusive('\n') {
        let next_offset = offset + line.len();
        let code = line.split('\'').next().unwrap_or("").trim();
        let lower = code.to_ascii_lowercase();
        if lower.starts_with("class ") || lower == "class" {
            class_depth += 1;
            offset = next_offset;
            continue;
        }
        if lower.starts_with("end class") {
            class_depth = class_depth.saturating_sub(1);
            offset = next_offset;
            continue;
        }
        if class_depth > 0 {
            offset = next_offset;
            continue;
        }
        let mut tokens = code.split_whitespace();
        let mut first = tokens.next().unwrap_or("");
        while matches!(
            first.to_ascii_lowercase().as_str(),
            "public" | "private" | "static"
        ) {
            first = tokens.next().unwrap_or("");
        }
        if first.eq_ignore_ascii_case("sub") {
            let rest = code
                .split_whitespace()
                .skip_while(|token| {
                    matches!(
                        token.to_ascii_lowercase().as_str(),
                        "public" | "private" | "static" | "sub"
                    )
                })
                .next()
                .unwrap_or("");
            let name: String = rest
                .chars()
                .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
                .collect();
            if name.eq_ignore_ascii_case(handler) {
                let mut body_offset = next_offset;
                for body_line in script[next_offset..].split_inclusive('\n') {
                    let body_code = body_line.split('\'').next().unwrap_or("").trim();
                    if body_code.to_ascii_lowercase().starts_with("end sub") {
                        return Some((next_offset, body_offset));
                    }
                    body_offset += body_line.len();
                }
                return Some((next_offset, script.len()));
            }
        }
        offset = next_offset;
    }
    None
}

fn body_contains_statement(
    script: &str,
    body_start: usize,
    body_end: usize,
    statement: &str,
) -> bool {
    let wanted = statement.trim();
    script[body_start..body_end.min(script.len())]
        .lines()
        .any(|line| {
            line.split('\'')
                .next()
                .unwrap_or("")
                .trim()
                .eq_ignore_ascii_case(wanted)
        })
}

/// Inserts a statement at the first line of the named handler body.
fn insert_call_in_handler(script: &mut String, handler: &str, statement: &str) -> bool {
    let Some((body_start, body_end)) = find_handler_body(script, handler) else {
        return false;
    };
    if body_contains_statement(script, body_start, body_end, statement) {
        return true;
    }
    let insert_at = if body_start > 0 && !script[..body_start].ends_with('\n') {
        script.insert(body_start, '\n');
        body_start + 1
    } else {
        body_start
    };
    script.insert_str(insert_at, &format!("{statement}\r\n"));
    true
}

/// Inserts a statement after the first line in the handler body whose
/// comment-stripped text matches `anchor` case-insensitively.
fn insert_call_in_handler_after(
    script: &mut String,
    handler: &str,
    anchor: &str,
    statement: &str,
) -> bool {
    let Some((body_start, body_end)) = find_handler_body(script, handler) else {
        return false;
    };
    if body_contains_statement(script, body_start, body_end, statement) {
        return true;
    }
    let mut offset = body_start;
    for line in script[body_start..body_end.min(script.len())].split_inclusive('\n') {
        let next_offset = offset + line.len();
        let code = line.split('\'').next().unwrap_or("").trim();
        if code.eq_ignore_ascii_case(anchor) {
            let insert_at = if line.ends_with('\n') {
                next_offset
            } else {
                script.insert(next_offset, '\n');
                next_offset + 1
            };
            script.insert_str(insert_at, &format!("{statement}\r\n"));
            return true;
        }
        offset = next_offset;
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn build_candidate(
    machine: &Machine,
    design: &DesignIdentity,
    run_root: &Path,
    manifest_path: &Path,
    candidate_path: &Path,
    mut issues: Vec<Issue>,
    resources: Option<ResourceReport>,
    mut files: Vec<GeneratedFile>,
    rules_script: Option<&str>,
    rules_sha256: Option<&str>,
    rules_events: &[String],
    texture: Option<vpx::image::ImageData>,
    texture_sha256: Option<String>,
) -> Result<CompileReport> {
    let scratch = tempfile::Builder::new()
        .prefix(".vpx-mcp-compile-")
        .tempdir_in(run_root)?;
    let generated_path = scratch.path().join("candidate.vpx");
    vpx::new_minimal_vpx(&generated_path)?;
    let mut table =
        vpx::read(&generated_path).map_err(|error| anyhow::anyhow!("Reopen failed: {error}"))?;
    table.version = vpx::version::Version::new(machine.format_version);
    table.info.table_name = Some(machine.table.name.clone());
    table.info.author_name = Some(machine.table.author.clone());
    table.info.table_version = machine.table.version.clone();
    table.gamedata.left = machine.bounds.left;
    table.gamedata.top = machine.bounds.top;
    table.gamedata.right = machine.bounds.right;
    table.gamedata.bottom = machine.bounds.bottom;
    if let Some(slope) = machine.slope_degrees {
        table.gamedata.angle_tilt_max = slope;
        table.gamedata.angle_tilt_min = slope;
    }
    if let Some(height) = machine.glass_top_height {
        table.gamedata.glass_top_height = height;
    }
    if let Some(height) = machine.glass_bottom_height {
        table.gamedata.glass_bottom_height = Some(height);
    }
    let texture_name = texture.map(|image| {
        let name = image.name.clone();
        table.gamedata.image.clone_from(&name);
        table.add_or_replace_image(image);
        name
    });
    table.set_script(String::new());
    let mut strip = None;
    if !machine.devices.is_empty() {
        let donor_path = run_root.join("donor/vpw-variant.vpx");
        let donor_script = if donor_path.exists() {
            vpx::open(&donor_path)
                .ok()
                .and_then(|mut file| file.read_gamedata().ok())
                .map(|gamedata| gamedata.code.string)
        } else {
            None
        };
        let report = crate::strip::apply(
            &mut table,
            &machine.devices,
            machine.balls,
            donor_script.as_deref(),
        )
        .map_err(|error| anyhow::anyhow!("strip generation failed: {error}"))?;
        strip = Some(report);
    }
    if let Some(module) = rules_script {
        // `Option Explicit` is only legal once at the top of a VBScript module.
        let module_body =
            module
                .replacen("Option Explicit\r\n", "", 1)
                .replacen("Option Explicit\n", "", 1);
        let object_names: Vec<String> = table
            .gameitems
            .iter()
            .map(|item| item.name().to_owned())
            .collect();
        let existing = table.gamedata.code.string.clone();
        let audit = crate::strip::audit(&object_names, &[], &module_body, &existing);
        if !audit.clean() {
            bail!(
                "rules module conflicts with generated script: handlers {:?}, declarations {:?}, unknown {:?}, stale {:?}",
                audit.duplicate_handlers,
                audit.duplicate_declarations,
                audit.unknown_object_handlers,
                audit.stale_demo_references
            );
        }
        let has_option_explicit = existing
            .lines()
            .any(|line| line.trim().eq_ignore_ascii_case("Option Explicit"));
        let init_handler = strip
            .as_ref()
            .map(|report| report.lifecycle.init.clone())
            .unwrap_or_else(|| "Table1_Init".to_owned());
        let mut existing = existing;
        if existing.trim().is_empty() {
            existing = format!("Sub {init_handler}()\r\n    RulesInit\r\nEnd Sub\r\n");
        } else if !insert_call_in_handler(&mut existing, &init_handler, "    RulesInit") {
            bail!("cannot insert RulesInit: generated script has no '{init_handler}' handler");
        }
        for event in rules_events {
            let statement = format!("    RulesOnEvent \"{}\"", event);
            if !insert_call_in_handler(&mut existing, event, &statement) {
                issues.push(issue(
                    "unwired_rules_event",
                    format!("rules event '{event}' has no generated object handler"),
                ));
            }
        }
        if find_handler_body(&existing, "ReleaseBall").is_some() {
            let new_ball = insert_call_in_handler_after(
                &mut existing,
                "ReleaseBall",
                "StripBallActive = True",
                "    RulesNewBall",
            );
            let served = new_ball
                && insert_call_in_handler_after(
                    &mut existing,
                    "ReleaseBall",
                    "RulesNewBall",
                    "    RulesBallServed",
                );
            if !new_ball || !served {
                issues.push(issue(
                    "unwired_rules_lifecycle_call",
                    "rules module could not be wired into ReleaseBall after its guards",
                ));
            }
        } else if !machine.devices.is_empty() {
            issues.push(issue(
                "unwired_rules_lifecycle_call",
                "rules module could not be wired: generated script has no ReleaseBall handler",
            ));
        }
        let drain_handlers: Vec<String> = machine
            .devices
            .iter()
            .filter_map(|device| match device {
                crate::strip::Device::Kicker {
                    role: crate::strip::KickerRole::Drain,
                    id,
                    ..
                } => Some(format!("{}_Hit", crate::strip::native_name(id))),
                crate::strip::Device::Trough { id, .. } => {
                    Some(format!("{}_Hit", crate::strip::native_name(id)))
                }
                _ => None,
            })
            .collect();
        for handler in drain_handlers {
            if find_handler_body(&existing, &handler).is_none() {
                issues.push(issue(
                    "unwired_rules_lifecycle_call",
                    format!("generated script has no drain handler '{handler}'"),
                ));
            } else if !insert_call_in_handler_after(
                &mut existing,
                &handler,
                "StripBallActive = False",
                "    RulesBallDrained",
            ) {
                issues.push(issue(
                    "unwired_rules_lifecycle_call",
                    format!("rules module could not be wired into drain handler '{handler}'"),
                ));
            }
        }
        if table
            .gameitems
            .iter()
            .any(|item| item.name().eq_ignore_ascii_case("RulesTimer"))
        {
            bail!("rules module Timer name 'RulesTimer' collides with an existing object");
        }
        let timer_handler = "Sub RulesTimer_Timer()\r\n    RulesTick 100\r\nEnd Sub\r\n";
        let mut timer_objects = object_names.clone();
        timer_objects.push("RulesTimer".to_owned());
        let timer_audit = crate::strip::audit(
            &timer_objects,
            &["RulesTimer_Timer".to_owned()],
            timer_handler,
            &existing,
        );
        if !timer_audit.clean() {
            bail!(
                "rules timer handler conflicts with generated script: handlers {:?}, declarations {:?}, stale {:?}",
                timer_audit.duplicate_handlers,
                timer_audit.duplicate_declarations,
                timer_audit.stale_demo_references
            );
        }
        let mut script = String::new();
        if !has_option_explicit {
            script.push_str("Option Explicit\r\n");
        }
        script.push_str(&existing);
        if !script.is_empty() && !script.ends_with("\n") {
            script.push_str("\r\n");
        }
        script.push_str("\r\n");
        script.push_str(&module_body);
        script.push_str("\r\n");
        script.push_str(timer_handler);
        let mut timer = vpin::vpx::gameitem::timer::Timer::default();
        timer.name = "RulesTimer".to_owned();
        timer.timer = vpin::vpx::gameitem::select::TimerData {
            is_enabled: true,
            interval: 100,
        };
        table
            .gameitems
            .push(vpin::vpx::gameitem::GameItemEnum::Timer(timer));
        table.gamedata.gameitems_size = table.gameitems.len() as u32;
        table.set_script(script);
    }
    vpx::write(&generated_path, &table)
        .map_err(|error| anyhow::anyhow!("Write failed: {error}"))?;
    drop(table);
    crate::apply_plan::require_mac(&generated_path)?;
    if let Some(name) = texture_name {
        let reopened = vpx::read(&generated_path)?;
        let payload = reopened
            .images
            .iter()
            .find(|image| image.name == name)
            .and_then(|image| image.jpeg.as_ref())
            .map(|image| sha(&image.data));
        if reopened.gamedata.image != name || payload != texture_sha256 {
            bail!("reopened candidate playfield texture differs from the staged input");
        }
    }

    let mut stage = tempfile::Builder::new()
        .prefix(".vpx-mcp-compile-")
        .suffix(".tmp")
        .tempfile_in(run_root)?;
    crate::source_write::copy_sync(&generated_path, stage.as_file_mut())?;
    stage
        .persist_noclobber(candidate_path)
        .map_err(|error| error.error)
        .context("Cannot publish candidate without overwrite")?;

    let reopened = match candidate_report(candidate_path) {
        Some(report) => report,
        None => {
            issues.push(issue(
                "reopened_candidate_unreadable",
                "the published candidate cannot be reopened",
            ));
            return Ok(report_for(
                machine, design, "blocked", issues, None, None, resources, None,
            ));
        }
    };
    let expected_items: u32 = machine
        .devices
        .iter()
        .map(|device| match device {
            crate::strip::Device::Subway { .. } => 2,
            crate::strip::Device::TargetBank { count, .. } => *count,
            crate::strip::Device::GiGroup { count, .. } => *count,
            _ => 1,
        })
        .sum::<u32>()
        + u32::from(rules_script.is_some());
    if reopened.format_version != machine.format_version
        || reopened.reopened_game_items != expected_items
        || (machine.devices.is_empty() && rules_script.is_none() && reopened.script_bytes != 0)
        || ((!machine.devices.is_empty() || rules_script.is_some()) && reopened.script_bytes == 0)
        || reopened.bounds != machine.bounds
        || !reopened.mac_verified
    {
        issues.push(issue(
            "reopened_candidate_mismatch",
            "the reopened candidate does not match the requested bootstrap",
        ));
    }
    files.push(GeneratedFile {
        path: "candidate.vpx".into(),
        sha256: reopened.sha256.clone(),
        role: "candidate".into(),
    });
    let manifest = OwnershipReport {
        schema_version: 1,
        producer: "vpx-mcp design-compile 2".into(),
        design_sha256: design.sha256.clone(),
        profile: machine.profile.name().into(),
        format_version: machine.format_version,
        rules_sha256: rules_sha256.map(str::to_owned),
        texture_sha256,
        generated: files,
    };
    write_new(manifest_path, &serde_json::to_vec_pretty(&manifest)?)?;
    let snapshot = semantic_snapshot(candidate_path).ok();
    let status = if issues.is_empty() {
        "compiled"
    } else {
        "blocked"
    };
    let mut report = report_for(
        machine,
        design,
        status,
        issues,
        Some(reopened),
        Some(manifest),
        resources,
        snapshot,
    );
    report.strip = strip;
    Ok(report)
}

struct Options {
    design: PathBuf,
    run_root: PathBuf,
    json: Option<PathBuf>,
    rules: Option<PathBuf>,
}

fn parse_args(args: Vec<std::ffi::OsString>) -> Result<Options> {
    let mut args = args.into_iter();
    let mut design = None;
    let mut run_root = None;
    let mut json = None;
    let mut rules = None;
    while let Some(value) = args.next() {
        let text = value
            .into_string()
            .map_err(|_| anyhow::anyhow!("arguments must be Unicode"))?;
        let slot = match text.as_str() {
            "--design" => &mut design,
            "--run-root" => &mut run_root,
            "--json" => &mut json,
            "--rules" => &mut rules,
            other => bail!("unknown option {other}"),
        };
        let value = args
            .next()
            .and_then(|value| value.into_string().ok())
            .with_context(|| format!("{text} requires a value"))?;
        if slot.replace(PathBuf::from(value)).is_some() {
            bail!("{text} may be supplied once");
        }
    }
    Ok(Options {
        design: design.context("--design is required")?,
        run_root: run_root.context("--run-root is required")?,
        json,
        rules,
    })
}

/// Entry point for `--design-compile`. Exit codes: `0` compiled or already
/// compiled, `2` invalid design or arguments, `3` blocked, `4` output error.
pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    let options = match parse_args(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_DESIGN_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let report =
        match compile_with_rules(&options.design, &options.run_root, options.rules.as_deref()) {
            Ok(report) => report,
            Err(error) => {
                eprintln!("VPX_DESIGN_INVALID_INPUT: {error:#}");
                return 2;
            }
        };
    let text = match serde_json::to_string_pretty(&report) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("VPX_DESIGN_OUTPUT_ERROR: {error}");
            return 4;
        }
    };
    if let Some(path) = &options.json {
        if path.exists() {
            eprintln!("VPX_DESIGN_OUTPUT_ERROR: {} already exists", path.display());
            return 4;
        }
        if let Err(error) = write_new(path, text.as_bytes()) {
            eprintln!("VPX_DESIGN_OUTPUT_ERROR: {error}");
            return 4;
        }
    }
    println!("{text}");
    match report.status {
        "compiled" | "already_compiled" => 0,
        _ => 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_published_example_design_parses() -> Result<()> {
        let machine = parse(include_str!("../examples/design/machine.json").as_bytes())?;
        assert_eq!(machine.profile, Profile::Blank);
        assert_eq!(machine.format_version, 1080);
        assert_eq!(machine.balls, 3);
        assert_eq!(machine.bounds.right, 953.0);
        assert_eq!(machine.bounds.bottom, 1976.0);
        Ok(())
    }

    #[test]
    fn default_profile_is_vpw_basic_and_never_blank() -> Result<()> {
        let machine = parse(
            br#"{"schema_version":1,"table":{"name":"N","author":"A"},
                 "bounds":{"left":0.0,"top":0.0,"right":1.0,"bottom":1.0}}"#,
        )?;
        assert_eq!(machine.profile, Profile::VpwBasic);
        assert_eq!(machine.format_version, 1080);
        Ok(())
    }

    #[test]
    fn rules_init_insertion_is_line_based_and_idempotent() {
        let mut script = "' Sub Table1_Init()\r\nClass Box\r\n    Sub Table1_Init()\r\n    End Sub\r\nEnd Class\r\nSub Table1_Init()\r\n    ReleaseBall\r\nEnd Sub\r\n".to_string();
        assert!(insert_call_in_handler(
            &mut script,
            "Table1_Init",
            "    RulesInit"
        ));
        let sub_pos = script.rfind("Sub Table1_Init()").expect("real handler");
        let end_pos = script[sub_pos..].find("End Sub").expect("end") + sub_pos;
        assert!(script[sub_pos..end_pos].contains("RulesInit"));
        // Idempotent: a second insertion does not duplicate the call.
        assert!(insert_call_in_handler(
            &mut script,
            "Table1_Init",
            "    RulesInit"
        ));
        assert_eq!(
            script
                .lines()
                .filter(|line| line.trim().eq_ignore_ascii_case("RulesInit"))
                .count(),
            1
        );
        assert!(!insert_call_in_handler(
            &mut script,
            "Missing_Init",
            "    RulesInit"
        ));
    }

    #[test]
    fn malformed_models_are_refused() {
        let base = r#"{"schema_version":1,"table":{"name":"N","author":"A"},"bounds":{"left":0.0,"top":0.0,"right":953.0,"bottom":1976.0},"format_version":1080,"profile":"blank""#;
        for extra in [
            r#","modules":["x"]}"#,
            r#","balls":0}"#,
            r#","balls":11}"#,
            r#","unknown":1}"#,
        ] {
            let text = format!("{base}{extra}");
            assert!(parse(text.as_bytes()).is_err(), "{extra}");
        }
        assert!(parse(b"{}").is_err());
        let wrong_schema = base.replace("\"schema_version\":1", "\"schema_version\":2");
        assert!(parse(wrong_schema.as_bytes()).is_err());
    }

    #[test]
    fn handler_insertion_handles_modifiers_tabs_and_quoted_statements() {
        let mut modified = "Option Explicit\r\nPrivate Sub TargetScore_Hit()\r\n    StripScore = StripScore + 1\r\nEnd Sub\r\nPublic Sub\tTable1_Init()\r\nEnd Sub\r\n".to_string();
        assert!(insert_call_in_handler(
            &mut modified,
            "TargetScore_Hit",
            "    RulesOnEvent \"TargetScore_Hit\""
        ));
        assert!(insert_call_in_handler(
            &mut modified,
            "Table1_Init",
            "    RulesInit"
        ));
        let score_start = modified
            .find("Private Sub TargetScore_Hit()")
            .expect("score");
        let score_end = modified[score_start..].find("End Sub").expect("end") + score_start;
        assert!(modified[score_start..score_end].contains("RulesOnEvent \"TargetScore_Hit\""));
        let init_start = modified.find("Public Sub\tTable1_Init()").expect("init");
        let init_end = modified[init_start..].find("End Sub").expect("end") + init_start;
        assert!(modified[init_start..init_end].contains("RulesInit"));
    }
}
