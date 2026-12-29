//! Phase E: sanitized build receipt validation and deterministic output.
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, fs, io::Write, path::PathBuf};

const MAX_RECEIPT_BYTES: u64 = 512 * 1024;
const MAX_ITEMS: usize = 4096;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BuildReceipt {
    pub schema_version: u32,
    #[serde(default)]
    pub inputs: Vec<InputDigest>,
    pub design: FileDigest,
    #[serde(default)]
    pub candidate: Option<CandidateDigest>,
    #[serde(default)]
    pub stages: Vec<Stage>,
    #[serde(default)]
    pub runtime: Option<RuntimeEvidence>,
    #[serde(default)]
    pub remaining_unknowns: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt_sha256: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct InputDigest {
    pub id: String,
    pub kind: String,
    pub sha256: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FileDigest {
    pub file: String,
    pub sha256: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CandidateDigest {
    pub file: String,
    pub sha256: String,
    pub bytes: u64,
    pub mac_verified: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Stage {
    pub name: String,
    pub status: StageStatus,
    #[serde(default)]
    pub report_sha256: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StageStatus {
    Passed,
    Failed,
    Skipped,
    NeedsEvidence,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeEvidence {
    #[serde(default)]
    pub receipt_sha256: Option<String>,
    #[serde(default)]
    pub observations: Vec<String>,
}

fn is_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn reserved_windows_stem(value: &str) -> bool {
    let base = value
        .split('.')
        .next()
        .unwrap_or(value)
        .to_ascii_lowercase();
    matches!(
        base.as_str(),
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

fn safe_file_name(value: &str) -> bool {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    value.chars().count() <= 128
        && first.is_ascii_alphanumeric()
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
        && !value.ends_with('.')
        && !value.contains("..")
        && !reserved_windows_stem(value)
}

fn safe_text(value: &str, max: usize, allow_colon: bool) -> bool {
    let trimmed = value.trim();
    !trimmed.is_empty()
        && value.chars().count() <= max
        && value == value.trim()
        && value
            .chars()
            .all(|ch| !ch.is_control() && ch != '/' && ch != '\\' && (allow_colon || ch != ':'))
}

fn validate(receipt: &BuildReceipt) -> Result<()> {
    if receipt.schema_version != 1 {
        bail!("unsupported build receipt schema_version");
    }
    if receipt.inputs.len() > MAX_ITEMS || receipt.stages.len() > MAX_ITEMS {
        bail!("receipt entries exceed the {MAX_ITEMS}-entry limit");
    }
    if !safe_file_name(&receipt.design.file) {
        bail!("design.file must be a plain ASCII file name without paths");
    }
    if !is_sha256(&receipt.design.sha256) {
        bail!("design.sha256 must be a lowercase 64-character digest");
    }
    let mut ids = BTreeSet::new();
    for input in &receipt.inputs {
        if !safe_text(&input.id, 128, false) {
            bail!("input ids must be plain text without paths, 1 to 128 characters");
        }
        if !ids.insert(input.id.to_ascii_lowercase()) {
            bail!("duplicate input id '{}'", input.id);
        }
        if !safe_text(&input.kind, 128, false) {
            bail!("input '{}' needs a plain kind without paths", input.id);
        }
        if !is_sha256(&input.sha256) {
            bail!(
                "input '{}' sha256 must be a lowercase 64-character digest",
                input.id
            );
        }
    }
    if let Some(candidate) = &receipt.candidate {
        if !safe_file_name(&candidate.file) {
            bail!("candidate.file must be a plain ASCII file name without paths");
        }
        if !is_sha256(&candidate.sha256) {
            bail!("candidate.sha256 must be a lowercase 64-character digest");
        }
        if candidate.bytes == 0 {
            bail!("candidate.bytes must be greater than 0");
        }
    }
    let mut stage_names = BTreeSet::new();
    for stage in &receipt.stages {
        if !safe_text(&stage.name, 128, false) {
            bail!("stage names must be plain text without paths, 1 to 128 characters");
        }
        if !stage_names.insert(stage.name.to_ascii_lowercase()) {
            bail!("duplicate stage name '{}'", stage.name);
        }
        if let Some(digest) = &stage.report_sha256
            && !is_sha256(digest)
        {
            bail!(
                "stage '{}' report_sha256 must be a lowercase digest",
                stage.name
            );
        }
    }
    if let Some(runtime) = &receipt.runtime {
        if let Some(digest) = &runtime.receipt_sha256
            && !is_sha256(digest)
        {
            bail!("runtime.receipt_sha256 must be a lowercase 64-character digest");
        }
        if runtime.observations.len() > MAX_ITEMS {
            bail!("runtime observations exceed the {MAX_ITEMS}-entry limit");
        }
        for observation in &runtime.observations {
            if !safe_text(observation, 512, true) {
                bail!(
                    "runtime observations must be plain strings without paths, at most 512 characters"
                );
            }
        }
    }
    if receipt.remaining_unknowns.len() > MAX_ITEMS {
        bail!("remaining_unknowns exceed the {MAX_ITEMS}-entry limit");
    }
    for unknown in &receipt.remaining_unknowns {
        if !safe_text(unknown, 512, true) {
            bail!("remaining_unknowns must be plain strings without paths, at most 512 characters");
        }
    }
    Ok(())
}

fn canonical_bytes(receipt: &BuildReceipt) -> Result<Vec<u8>> {
    let mut canonical = receipt.clone();
    canonical.receipt_sha256 = None;
    Ok(serde_json::to_vec(&canonical)?)
}

pub fn normalize(receipt: &BuildReceipt) -> Result<BuildReceipt> {
    validate(receipt)?;
    let mut normalized = receipt.clone();
    normalized.inputs.sort_by(|a, b| a.id.cmp(&b.id));
    normalized.stages.sort_by(|a, b| a.name.cmp(&b.name));
    let expected_hash = normalized.receipt_sha256.clone();
    normalized.receipt_sha256 = None;
    let digest = crate::change_plan::sha(&canonical_bytes(&normalized)?);
    if let Some(existing) = expected_hash
        && existing != digest
    {
        bail!("receipt_sha256 does not match the receipt content");
    }
    normalized.receipt_sha256 = Some(digest);
    Ok(normalized)
}

struct Options {
    input: PathBuf,
    out: PathBuf,
}

fn parse_args(args: Vec<std::ffi::OsString>) -> Result<Options> {
    let mut args = args.into_iter();
    let mut input = None;
    let mut out = None;
    while let Some(value) = args.next() {
        let text = value
            .into_string()
            .map_err(|_| anyhow::anyhow!("arguments must be Unicode"))?;
        let flag = match text.as_str() {
            "--input" => "--input",
            "--out" => "--out",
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
                if out.replace(PathBuf::from(value)).is_some() {
                    bail!("--out may be supplied once");
                }
            }
        }
    }
    Ok(Options {
        input: input.context("--input is required")?,
        out: out.context("--out is required")?,
    })
}

pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    let options = match parse_args(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_BUILD_RECEIPT_INVALID_INPUT: {error}");
            return 2;
        }
    };
    if let Ok(metadata) = fs::metadata(&options.input)
        && metadata.len() > MAX_RECEIPT_BYTES
    {
        eprintln!("VPX_BUILD_RECEIPT_INVALID_INPUT: receipt input exceeds the 512 KiB limit");
        return 2;
    }
    let bytes = match fs::read(&options.input) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("VPX_BUILD_RECEIPT_INVALID_INPUT: {error}");
            return 2;
        }
    };
    if bytes.len() as u64 > MAX_RECEIPT_BYTES {
        eprintln!("VPX_BUILD_RECEIPT_INVALID_INPUT: receipt input exceeds the 512 KiB limit");
        return 2;
    }
    let receipt: BuildReceipt = match serde_json::from_slice(&bytes) {
        Ok(receipt) => receipt,
        Err(error) => {
            eprintln!("VPX_BUILD_RECEIPT_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let output = match normalize(&receipt) {
        Ok(output) => output,
        Err(error) => {
            eprintln!("VPX_BUILD_RECEIPT_INVALID_INPUT: {error}");
            return 2;
        }
    };
    if options.out.is_dir() {
        eprintln!("VPX_BUILD_RECEIPT_OUTPUT_ERROR: output path is a directory");
        return 4;
    }
    if let Some(parent) = options.out.parent()
        && !parent.as_os_str().is_empty()
        && !parent.is_dir()
    {
        eprintln!("VPX_BUILD_RECEIPT_OUTPUT_ERROR: output parent is missing or not a directory");
        return 4;
    }
    if options.out.exists() {
        eprintln!(
            "VPX_BUILD_RECEIPT_OUTPUT_ERROR: {} already exists",
            options.out.display()
        );
        return 4;
    }
    let text = match serde_json::to_vec_pretty(&output) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("VPX_BUILD_RECEIPT_OUTPUT_ERROR: {error}");
            return 4;
        }
    };
    let mut file = match fs::File::create_new(&options.out) {
        Ok(file) => file,
        Err(error) => {
            eprintln!("VPX_BUILD_RECEIPT_OUTPUT_ERROR: {error}");
            return 4;
        }
    };
    if let Err(error) = file
        .write_all(&text)
        .and_then(|()| file.write_all(b"\n"))
        .and_then(|()| file.sync_all())
    {
        let _ = fs::remove_file(&options.out);
        eprintln!("VPX_BUILD_RECEIPT_OUTPUT_ERROR: {error}");
        return 4;
    }
    let mut stdout = std::io::stdout().lock();
    if let Err(error) = stdout
        .write_all(&text)
        .and_then(|()| stdout.write_all(b"\n"))
        .and_then(|()| stdout.flush())
    {
        let _ = fs::remove_file(&options.out);
        eprintln!("VPX_BUILD_RECEIPT_OUTPUT_ERROR: {error}");
        return 4;
    }
    0
}
