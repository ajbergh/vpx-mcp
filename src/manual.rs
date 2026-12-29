//! Phase A: manual fact ingestion, evidence reconciliation and input packs.
//!
//! The server never parses PDFs or images in-process. External workers emit
//! typed JSON with page/crop provenance; these commands validate that output,
//! reconcile disagreeing sources and check the digest-bound input manifest.
use crate::evidence;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    path::{Component, Path, PathBuf},
};

const MAX_INPUT_BYTES: u64 = 2 * 1024 * 1024;
const MAX_FACTS: usize = 20_000;
const MAX_ENTRIES: usize = 50_000;
const LOW_CONFIDENCE: f64 = 0.6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewerStatus {
    Unreviewed,
    Confirmed,
    Rejected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FactKind {
    Switch,
    Coil,
    Lamp,
    Shot,
    Mechanism,
    Dimension,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ManualInfo {
    pub title: String,
    #[serde(default)]
    pub revision: Option<String>,
    pub sha256: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Fact {
    pub id: String,
    pub kind: FactKind,
    pub label: String,
    pub normalized_value: String,
    pub page: u32,
    #[serde(default)]
    pub bbox: Option<[f64; 4]>,
    pub confidence: f64,
    pub reviewer_status: ReviewerStatus,
    #[serde(default)]
    pub source: Option<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Extract {
    pub schema_version: u32,
    pub manual: ManualInfo,
    #[serde(default)]
    pub facts: Vec<Fact>,
}

#[derive(Debug, Serialize)]
pub struct ExtractReport {
    pub schema_version: u32,
    /// `valid` or `needs_evidence`.
    pub status: &'static str,
    pub manual: ManualInfo,
    pub facts_total: usize,
    pub facts_confirmed: usize,
    pub facts_unreviewed: usize,
    pub facts_rejected: usize,
    pub counts_by_kind: BTreeMap<String, usize>,
    pub issues: Vec<ExtractIssue>,
}

#[derive(Debug, Serialize)]
pub struct ExtractIssue {
    pub code: &'static str,
    pub fact: Option<String>,
    pub message: String,
}

fn is_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn char_len(value: &str) -> usize {
    value.chars().count()
}

fn validate_bbox(bbox: [f64; 4]) -> bool {
    bbox.iter().all(|value| value.is_finite()) && bbox[0] < bbox[2] && bbox[1] < bbox[3]
}

fn stream_digest(path: &Path) -> std::io::Result<(String, u64)> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 65_536];
    let mut total = 0u64;
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        total += read as u64;
    }
    Ok((format!("{:x}", hasher.finalize()), total))
}

pub fn parse_extract(bytes: &[u8]) -> Result<Extract> {
    let extract: Extract =
        serde_json::from_slice(bytes).context("manual extract is not valid JSON")?;
    if extract.schema_version != 1 {
        bail!("unsupported manual extract schema_version");
    }
    if extract.manual.title.trim().is_empty() || char_len(&extract.manual.title) > 256 {
        bail!("manual.title must contain 1 to 256 characters");
    }
    if !is_sha256(&extract.manual.sha256) {
        bail!("manual.sha256 must be a lowercase 64-character digest");
    }
    if extract.facts.len() > MAX_FACTS {
        bail!("facts exceed the {MAX_FACTS}-entry limit");
    }
    let mut ids = std::collections::BTreeSet::new();
    for fact in &extract.facts {
        if fact.id.trim().is_empty() || char_len(&fact.id) > 128 {
            bail!("fact ids must contain 1 to 128 characters");
        }
        if !ids.insert(fact.id.to_ascii_lowercase()) {
            bail!("duplicate fact id '{}'", fact.id);
        }
        if fact.label.trim().is_empty() || char_len(&fact.label) > 256 {
            bail!("fact '{}' label must contain 1 to 256 characters", fact.id);
        }
        if fact.page == 0 {
            bail!("fact '{}' page must be at least 1", fact.id);
        }
        if !(0.0..=1.0).contains(&fact.confidence) {
            bail!("fact '{}' confidence must be between 0 and 1", fact.id);
        }
        if let Some(bbox) = fact.bbox
            && !validate_bbox(bbox)
        {
            bail!("fact '{}' bbox must be finite and ordered", fact.id);
        }
    }
    Ok(extract)
}

pub fn evaluate_extract(extract: &Extract) -> ExtractReport {
    let mut issues = Vec::new();
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let (mut confirmed, mut unreviewed, mut rejected) = (0, 0, 0);
    for fact in &extract.facts {
        let kind = serde_json::to_value(fact.kind)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_default();
        *counts.entry(kind).or_default() += 1;
        match fact.reviewer_status {
            ReviewerStatus::Confirmed => confirmed += 1,
            ReviewerStatus::Unreviewed => {
                unreviewed += 1;
                issues.push(ExtractIssue {
                    code: "unreviewed_fact",
                    fact: Some(fact.id.clone()),
                    message: format!(
                        "fact '{}' on page {} has not been reviewed",
                        fact.id, fact.page
                    ),
                });
            }
            ReviewerStatus::Rejected => rejected += 1,
        }
        if fact.reviewer_status != ReviewerStatus::Rejected {
            if fact.confidence < LOW_CONFIDENCE {
                issues.push(ExtractIssue {
                    code: "low_confidence_fact",
                    fact: Some(fact.id.clone()),
                    message: format!(
                        "fact '{}' confidence {:.2} is below {:.2}",
                        fact.id, fact.confidence, LOW_CONFIDENCE
                    ),
                });
            }
            if fact.bbox.is_none() {
                issues.push(ExtractIssue {
                    code: "missing_provenance",
                    fact: Some(fact.id.clone()),
                    message: format!(
                        "fact '{}' has no page bounding box; page/crop provenance is required",
                        fact.id
                    ),
                });
            }
        }
    }
    ExtractReport {
        schema_version: 1,
        status: if issues.is_empty() {
            "valid"
        } else {
            "needs_evidence"
        },
        manual: ManualInfo {
            title: extract.manual.title.clone(),
            revision: extract.manual.revision.clone(),
            sha256: extract.manual.sha256.clone(),
        },
        facts_total: extract.facts.len(),
        facts_confirmed: confirmed,
        facts_unreviewed: unreviewed,
        facts_rejected: rejected,
        counts_by_kind: counts,
        issues,
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReconcileRequest {
    pub schema_version: u32,
    #[serde(default)]
    pub entries: Vec<ReconcileEntry>,
    #[serde(default)]
    pub expected_keys: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReconcileEntry {
    pub key: String,
    pub source: String,
    pub value: String,
    #[serde(default)]
    pub page: Option<u32>,
    #[serde(default)]
    pub confidence: f64,
    #[serde(default = "default_reviewer_status")]
    pub reviewer_status: ReviewerStatus,
    #[serde(default)]
    pub reviewer: Option<String>,
}

fn default_reviewer_status() -> ReviewerStatus {
    ReviewerStatus::Unreviewed
}

#[derive(Debug, Serialize)]
pub struct ReconcileReport {
    pub schema_version: u32,
    /// `reconciled` or `needs_evidence`.
    pub status: &'static str,
    pub keys: usize,
    pub reconciled_keys: usize,
    pub issues: Vec<ReconcileIssue>,
}

#[derive(Debug, Serialize)]
pub struct ReconcileIssue {
    pub code: &'static str,
    pub key: String,
    pub sources: Vec<String>,
    pub values: Vec<String>,
    pub message: String,
}

pub fn reconcile(request: &ReconcileRequest) -> Result<ReconcileReport> {
    if request.schema_version != 1 {
        bail!("unsupported reconcile schema_version");
    }
    if request.entries.len() > MAX_ENTRIES {
        bail!("entries exceed the {MAX_ENTRIES}-entry limit");
    }
    if request.expected_keys.len() > MAX_ENTRIES {
        bail!("expected_keys exceed the {MAX_ENTRIES}-entry limit");
    }
    for entry in &request.entries {
        if entry.key.trim().is_empty() || char_len(&entry.key) > 128 {
            bail!("entry keys must contain 1 to 128 characters");
        }
        if entry.source.trim().is_empty() {
            bail!("entry '{}' needs a source", entry.key);
        }
        if !(0.0..=1.0).contains(&entry.confidence) {
            bail!("entry '{}' confidence must be between 0 and 1", entry.key);
        }
        if entry.page == Some(0) {
            bail!("entry '{}' page must be at least 1", entry.key);
        }
    }
    for key in &request.expected_keys {
        if key.trim().is_empty() || char_len(key) > 128 {
            bail!("expected_keys entries must contain 1 to 128 characters");
        }
    }
    let mut grouped: BTreeMap<&str, Vec<&ReconcileEntry>> = BTreeMap::new();
    for entry in &request.entries {
        grouped.entry(entry.key.as_str()).or_default().push(entry);
    }
    let mut issues = Vec::new();
    let mut reconciled = 0;
    for (key, entries) in &grouped {
        let active: Vec<&&ReconcileEntry> = entries
            .iter()
            .filter(|entry| entry.reviewer_status != ReviewerStatus::Rejected)
            .collect();
        let mut values: Vec<String> = active.iter().map(|entry| entry.value.clone()).collect();
        values.sort();
        values.dedup();
        if active.is_empty() {
            issues.push(ReconcileIssue {
                code: "missing_evidence",
                key: (*key).to_owned(),
                sources: entries.iter().map(|entry| entry.source.clone()).collect(),
                values: Vec::new(),
                message: format!("no non-rejected evidence remains for '{key}'"),
            });
        } else if values.len() > 1 {
            issues.push(ReconcileIssue {
                code: "conflicting_evidence",
                key: (*key).to_owned(),
                sources: active.iter().map(|entry| entry.source.clone()).collect(),
                values,
                message: format!(
                    "sources disagree on '{key}'; request a measurement or manual reading"
                ),
            });
        } else if !active
            .iter()
            .any(|entry| entry.reviewer_status == ReviewerStatus::Confirmed)
        {
            issues.push(ReconcileIssue {
                code: "needs_review",
                key: (*key).to_owned(),
                sources: active.iter().map(|entry| entry.source.clone()).collect(),
                values,
                message: format!("'{key}' has no confirmed evidence"),
            });
        } else {
            reconciled += 1;
        }
    }
    let mut expected_seen = std::collections::BTreeSet::new();
    for key in &request.expected_keys {
        if !expected_seen.insert(key.as_str()) {
            continue;
        }
        if !grouped.contains_key(key.as_str()) {
            issues.push(ReconcileIssue {
                code: "missing_evidence",
                key: key.clone(),
                sources: Vec::new(),
                values: Vec::new(),
                message: format!("expected key '{key}' has no evidence"),
            });
        }
    }
    Ok(ReconcileReport {
        schema_version: 1,
        status: if issues.is_empty() {
            "reconciled"
        } else {
            "needs_evidence"
        },
        keys: grouped.len(),
        reconciled_keys: reconciled,
        issues,
    })
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputPack {
    pub schema_version: u32,
    #[serde(default)]
    pub profile: Option<String>,
    pub items: Vec<InputItem>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputItem {
    pub id: String,
    pub kind: String,
    pub path: String,
    pub sha256: String,
    #[serde(default = "default_required")]
    pub required: bool,
}

fn default_required() -> bool {
    true
}

#[derive(Debug, Serialize)]
pub struct InputPackReport {
    pub schema_version: u32,
    /// `ready` or `blocked`.
    pub status: &'static str,
    pub profile: Option<String>,
    pub items: Vec<InputItemReport>,
    pub issues: Vec<InputIssue>,
}

#[derive(Debug, Serialize)]
pub struct InputItemReport {
    pub id: String,
    pub kind: String,
    pub required: bool,
    pub observed_sha256: Option<String>,
    pub bytes: Option<u64>,
    pub digest_matches: bool,
}

#[derive(Debug, Serialize)]
pub struct InputIssue {
    pub code: &'static str,
    pub item: Option<String>,
    pub message: String,
}

fn resolve_relative(base: &Path, relative: &str) -> Result<PathBuf> {
    let path = Path::new(relative);
    if path.is_absolute() {
        bail!("input path '{relative}' must be relative to the manifest");
    }
    for component in path.components() {
        match component {
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                bail!("input path '{relative}' escapes the manifest directory");
            }
            _ => {}
        }
    }
    Ok(base.join(path))
}

pub fn check_input_pack(manifest_path: &Path) -> Result<InputPackReport> {
    let bytes = read_limited(manifest_path)
        .with_context(|| format!("cannot read {}", manifest_path.display()))?;
    let pack: InputPack = serde_json::from_slice(&bytes).context("input pack is not valid JSON")?;
    if pack.schema_version != 1 {
        bail!("unsupported input pack schema_version");
    }
    if pack.items.len() > MAX_FACTS {
        bail!("input items exceed the {MAX_FACTS}-entry limit");
    }
    let base = manifest_path.parent().unwrap_or_else(|| Path::new("."));
    let canonical_base = base
        .canonicalize()
        .with_context(|| format!("cannot resolve {}", base.display()))?;
    let mut ids = std::collections::BTreeSet::new();
    let mut issues = Vec::new();
    let mut reports = Vec::new();
    for item in &pack.items {
        if item.id.trim().is_empty() || char_len(&item.id) > 128 {
            bail!("input ids must contain 1 to 128 characters");
        }
        if !ids.insert(item.id.to_ascii_lowercase()) {
            bail!("duplicate input id '{}'", item.id);
        }
        if item.kind.trim().is_empty() {
            bail!("input '{}' needs a kind", item.id);
        }
        if !is_sha256(&item.sha256) {
            bail!(
                "input '{}' sha256 must be a lowercase 64-character digest",
                item.id
            );
        }
        let resolved = resolve_relative(base, &item.path)?;
        let mut observed: Option<(String, u64)> = None;
        let mut unreadable = None;
        match fs::symlink_metadata(&resolved) {
            Ok(metadata) if !metadata.file_type().is_file() => {
                unreadable = Some("input is not a regular file".to_string());
            }
            Ok(_) => match resolved.canonicalize() {
                Ok(canonical) if canonical.starts_with(&canonical_base) => {
                    match stream_digest(&canonical) {
                        Ok(summary) => observed = Some(summary),
                        Err(error) => unreadable = Some(error.to_string()),
                    }
                }
                Ok(_) => {
                    unreadable = Some("input resolves outside the manifest directory".to_string());
                }
                Err(error) => unreadable = Some(error.to_string()),
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => unreadable = Some(error.to_string()),
        }
        if let Some(reason) = unreadable.as_ref() {
            issues.push(InputIssue {
                code: "input_io_error",
                item: Some(item.id.clone()),
                message: format!("input '{}' cannot be read: {reason}", item.id),
            });
        }
        let observed_sha256 = observed.as_ref().map(|(digest, _)| digest.clone());
        let bytes = observed.as_ref().map(|(_, bytes)| *bytes);
        let digest_matches = observed_sha256.as_deref() == Some(item.sha256.as_str());
        if observed.is_none() && unreadable.is_none() {
            if item.required {
                issues.push(InputIssue {
                    code: "missing_input",
                    item: Some(item.id.clone()),
                    message: format!("required input '{}' is missing", item.id),
                });
            }
        } else if observed.is_some() && !digest_matches {
            issues.push(InputIssue {
                code: "digest_mismatch",
                item: Some(item.id.clone()),
                message: format!(
                    "input '{}' digest does not match its manifest entry",
                    item.id
                ),
            });
        }
        reports.push(InputItemReport {
            id: item.id.clone(),
            kind: item.kind.clone(),
            required: item.required,
            observed_sha256,
            bytes,
            digest_matches,
        });
    }
    Ok(InputPackReport {
        schema_version: 1,
        status: if issues.is_empty() {
            "ready"
        } else {
            "blocked"
        },
        profile: pack.profile.clone(),
        items: reports,
        issues,
    })
}

fn parse_input_arg(args: Vec<std::ffi::OsString>, flag: &str) -> Result<PathBuf> {
    let mut args = args.into_iter();
    let mut path = None;
    while let Some(value) = args.next() {
        let text = value
            .into_string()
            .map_err(|_| anyhow::anyhow!("arguments must be Unicode"))?;
        if text != flag {
            bail!("unknown option {text}");
        }
        let value = args
            .next()
            .and_then(|value| value.into_string().ok())
            .with_context(|| format!("{text} requires a value"))?;
        if path.replace(PathBuf::from(value)).is_some() {
            bail!("{text} may be supplied once");
        }
    }
    path.with_context(|| format!("{flag} is required"))
}

fn read_limited(path: &Path) -> Result<Vec<u8>> {
    let metadata = fs::metadata(path)?;
    if metadata.len() > MAX_INPUT_BYTES {
        bail!("input exceeds the {MAX_INPUT_BYTES}-byte limit");
    }
    fs::read(path).with_context(|| format!("cannot read {}", path.display()))
}

fn print_json<T: Serialize>(value: &T) -> u8 {
    let bytes = match serde_json::to_vec_pretty(value) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("VPX_MANUAL_OUTPUT_ERROR: {error}");
            return 4;
        }
    };
    let mut stdout = std::io::stdout().lock();
    match stdout
        .write_all(&bytes)
        .and_then(|()| stdout.write_all(b"\n"))
        .and_then(|()| stdout.flush())
    {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("VPX_MANUAL_OUTPUT_ERROR: {error}");
            4
        }
    }
}

/// `--manual-extract --input <extract.json>` validates one worker output.
pub fn cli_extract(args: Vec<std::ffi::OsString>) -> u8 {
    let path = match parse_input_arg(args, "--input") {
        Ok(path) => path,
        Err(error) => {
            eprintln!("VPX_MANUAL_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let bytes = match read_limited(&path) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("VPX_MANUAL_INPUT_IO: {error}");
            return 2;
        }
    };
    let extract = match parse_extract(&bytes) {
        Ok(extract) => extract,
        Err(error) => {
            eprintln!("VPX_MANUAL_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let report = evaluate_extract(&extract);
    let output = print_json(&report);
    if output != 0 {
        return output;
    }
    if report.status == "valid" { 0 } else { 3 }
}

/// `--evidence-reconcile --input <request.json>` cross-checks sources.
pub fn cli_reconcile(args: Vec<std::ffi::OsString>) -> u8 {
    let path = match parse_input_arg(args, "--input") {
        Ok(path) => path,
        Err(error) => {
            eprintln!("VPX_EVIDENCE_RECONCILE_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let bytes = match read_limited(&path) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("VPX_EVIDENCE_RECONCILE_INPUT_IO: {error}");
            return 2;
        }
    };
    let request: ReconcileRequest = match serde_json::from_slice(&bytes) {
        Ok(request) => request,
        Err(error) => {
            eprintln!("VPX_EVIDENCE_RECONCILE_INVALID_INPUT: {error}");
            return 2;
        }
    };
    match reconcile(&request) {
        Ok(report) => {
            let code = if report.status == "reconciled" { 0 } else { 3 };
            let output = print_json(&report);
            if output != 0 { output } else { code }
        }
        Err(error) => {
            eprintln!("VPX_EVIDENCE_RECONCILE_INVALID_INPUT: {error}");
            2
        }
    }
}

/// `--input-pack-check --manifest <design/inputs.json>` checks digests.
pub fn cli_input_pack(args: Vec<std::ffi::OsString>) -> u8 {
    let path = match parse_input_arg(args, "--manifest") {
        Ok(path) => path,
        Err(error) => {
            eprintln!("VPX_INPUT_PACK_INVALID_INPUT: {error}");
            return 2;
        }
    };
    match check_input_pack(&path) {
        Ok(report) => {
            let code = if report.status == "ready" { 0 } else { 3 };
            let output = print_json(&report);
            if output != 0 { output } else { code }
        }
        Err(error) => {
            eprintln!("VPX_INPUT_PACK_INVALID_INPUT: {error}");
            2
        }
    }
}

/// `--evidence-register --output <design/evidence.json>` writes the validated
/// planar registration produced by `--evidence-check` without overwriting.
pub fn cli_evidence_register(args: Vec<std::ffi::OsString>) -> u8 {
    let output = match parse_input_arg(args, "--output") {
        Ok(path) => path,
        Err(error) => {
            eprintln!("VPX_EVIDENCE_REGISTER_INVALID_INPUT: {error}");
            return 2;
        }
    };
    const EVIDENCE_LIMIT: usize = 1024 * 1024;
    let mut input = Vec::new();
    if let Err(error) = std::io::stdin()
        .lock()
        .take((EVIDENCE_LIMIT as u64) + 1)
        .read_to_end(&mut input)
    {
        eprintln!("VPX_EVIDENCE_REGISTER_INPUT_IO: {error}");
        return 2;
    }
    if input.len() > EVIDENCE_LIMIT {
        eprintln!("VPX_EVIDENCE_REGISTER_INVALID_INPUT: input exceeds the 1048576-byte limit");
        return 2;
    }
    let request: evidence::Request = match serde_json::from_slice(&input) {
        Ok(request) => request,
        Err(error) => {
            eprintln!("VPX_EVIDENCE_REGISTER_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let report = match evidence::evaluate(&request) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("VPX_EVIDENCE_REGISTER_INVALID_INPUT: {error}");
            return 2;
        }
    };
    if report.status != "registered" {
        let output = print_json(&report);
        return if output != 0 { output } else { 3 };
    }
    let document = serde_json::json!({
        "schema_version": 1,
        "status": "registered",
        "report": report,
    });
    if output.exists() {
        eprintln!(
            "VPX_EVIDENCE_REGISTER_OUTPUT_ERROR: {} already exists",
            output.display()
        );
        return 4;
    }
    let text = match serde_json::to_string_pretty(&document) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("VPX_EVIDENCE_REGISTER_OUTPUT_ERROR: {error}");
            return 4;
        }
    };
    match fs::File::create_new(&output).and_then(|mut file| {
        file.write_all(text.as_bytes())?;
        file.write_all(b"\n")?;
        file.sync_all()
    }) {
        Ok(()) => print_json(&document),
        Err(error) => {
            eprintln!("VPX_EVIDENCE_REGISTER_OUTPUT_ERROR: {error}");
            4
        }
    }
}
