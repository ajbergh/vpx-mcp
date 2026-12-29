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

#[derive(Debug, Serialize)]
pub struct Output {
    #[serde(flatten)]
    pub receipt: BuildReceipt,
    pub receipt_sha256: String,
}

fn is_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn safe_file_name(value: &str) -> bool {
    !value.is_empty()
        && value.chars().count() <= 128
        && !value.contains('/')
        && !value.contains('\\')
        && !value.contains("..")
        && !value.starts_with('.')
}

fn validate(receipt: &BuildReceipt) -> Result<()> {
    if receipt.schema_version != 1 {
        bail!("unsupported build receipt schema_version");
    }
    if receipt.inputs.len() > MAX_ITEMS || receipt.stages.len() > MAX_ITEMS {
        bail!("receipt entries exceed the {MAX_ITEMS}-entry limit");
    }
    if !safe_file_name(&receipt.design.file) {
        bail!("design.file must be a plain file name without paths");
    }
    if !is_sha256(&receipt.design.sha256) {
        bail!("design.sha256 must be a lowercase 64-character digest");
    }
    let mut ids = BTreeSet::new();
    for input in &receipt.inputs {
        if input.id.trim().is_empty() || input.id.chars().count() > 128 {
            bail!("input ids must contain 1 to 128 characters");
        }
        if !ids.insert(input.id.to_ascii_lowercase()) {
            bail!("duplicate input id '{}'", input.id);
        }
        if input.kind.trim().is_empty() {
            bail!("input '{}' needs a kind", input.id);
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
            bail!("candidate.file must be a plain file name without paths");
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
        if stage.name.trim().is_empty() || stage.name.chars().count() > 128 {
            bail!("stage names must contain 1 to 128 characters");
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
    }
    if receipt.remaining_unknowns.len() > MAX_ITEMS {
        bail!("remaining_unknowns exceed the {MAX_ITEMS}-entry limit");
    }
    for unknown in &receipt.remaining_unknowns {
        if unknown.trim().is_empty() {
            bail!("remaining_unknowns entries must not be empty");
        }
    }
    Ok(())
}

fn canonical_bytes(receipt: &BuildReceipt) -> Result<Vec<u8>> {
    Ok(serde_json::to_vec(receipt)?)
}

pub fn normalize(receipt: &BuildReceipt) -> Result<Output> {
    validate(receipt)?;
    let mut normalized = receipt.clone();
    normalized.inputs.sort_by(|a, b| a.id.cmp(&b.id));
    normalized.stages.sort_by(|a, b| a.name.cmp(&b.name));
    let digest = crate::change_plan::sha(&canonical_bytes(&normalized)?);
    Ok(Output {
        receipt: normalized,
        receipt_sha256: digest,
    })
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
        eprintln!("VPX_BUILD_RECEIPT_INVALID_INPUT: output path is a directory");
        return 2;
    }
    if let Some(parent) = options.out.parent()
        && !parent.as_os_str().is_empty()
        && !parent.is_dir()
    {
        eprintln!("VPX_BUILD_RECEIPT_INVALID_INPUT: output directory does not exist");
        return 2;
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
        eprintln!("VPX_BUILD_RECEIPT_OUTPUT_ERROR: {error}");
        return 4;
    }
    0
}
