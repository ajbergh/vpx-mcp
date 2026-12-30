//! Capability baseline: compare the two locked VPin readers on one table.
//!
//! `vpx-mcp` links VPin 0.42.0 for native reads while the vendored VPXTool
//! 0.40.6 links VPin 0.43.1. Both readers can expand a table into the same
//! JSON directory layout, so this module compares those expansions field by
//! field and reports the first difference with the fixture and reader
//! versions. Nothing here executes a table script or writes to the fixture.
use crate::backend::{Backend, Operation};
use anyhow::{Context, Result, bail};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use vpin::vpx::{self, expanded::ExpandOptions};

/// Crate version of the native reader compiled into this binary.
pub const NATIVE_READER: &str = "vpin 0.42.0";
/// The vendored VPXTool reports its own version; its lockfile pins VPin 0.43.1.
pub const EMBEDDED_VPIN: &str = "vpin 0.43.1";
/// Script file written by the embedded expansion but not by the native one.
const SCRIPT_FILE: &str = "script.vbs";

#[derive(Debug, Serialize)]
pub struct Report {
    pub schema_version: u32,
    pub fixture: Fixture,
    pub readers: Readers,
    pub compared: Compared,
    pub mismatches: Vec<Mismatch>,
    pub first_mismatch: Option<Mismatch>,
    pub script: ScriptFiles,
    pub integrity: Integrity,
    pub outcome: String,
}

#[derive(Debug, Serialize)]
pub struct Fixture {
    pub file_name: String,
    pub sha256: String,
    pub bytes: u64,
    pub format_version: u32,
    pub unchanged: bool,
}

#[derive(Debug, Serialize)]
pub struct Readers {
    pub native: String,
    pub embedded: String,
}

#[derive(Debug, Serialize)]
pub struct Compared {
    pub files: usize,
    pub json_files: usize,
    pub json_fields: usize,
    pub numeric_tolerance_matches: usize,
    pub binary_files: usize,
    pub binary_hashes_equal: bool,
    pub only_in_native: Vec<String>,
    pub only_in_embedded: Vec<String>,
    pub skipped: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Mismatch {
    pub file: String,
    pub field_path: String,
    pub native: Value,
    pub embedded: Value,
}

#[derive(Debug, Serialize)]
pub struct ScriptFiles {
    pub native_sha256: String,
    pub embedded_sha256: Option<String>,
    pub identical: bool,
    pub bytes: usize,
}

#[derive(Debug, Serialize)]
pub struct Integrity {
    /// Stored and computed MAC as reported by the embedded reader's `verify`.
    pub mac_stored: Option<String>,
    pub mac_computed: Option<String>,
    pub mac_valid: Option<bool>,
    pub verify_exit_code: Option<i32>,
}

/// Expands `path` through both readers and compares the semantic content.
pub async fn differential(path: &Path) -> Result<Report> {
    let bytes = fs::read(path).with_context(|| format!("Cannot read {}", path.display()))?;
    let original_sha256 = sha256(&bytes);
    let table = vpx::read(path).map_err(|error| anyhow::anyhow!("Native read failed: {error}"))?;
    let format_version = table.version.u32();
    let native_script = table.gamedata.code.string.clone();

    let staging = tempfile::tempdir().context("Cannot create comparison directory")?;
    let native_dir = staging.path().join("native");
    let embedded_dir = staging.path().join("embedded");
    fs::create_dir_all(&native_dir)?;
    vpx::expanded::write(&table, &native_dir, &ExpandOptions::new())
        .map_err(|error| anyhow::anyhow!("Native expansion failed: {error}"))?;
    drop(table);

    let backend = Backend::new()?;
    // The embedded extractor prompts before reusing an existing directory,
    // so it always receives a path that does not exist yet.
    let extract = backend
        .run(
            Operation::Extract,
            &[embedded_dir.clone(), path.to_path_buf()],
        )
        .await?;
    if !extract.exit_success {
        bail!(
            "Embedded expansion failed (exit code {:?}): {} {}",
            extract.exit_code,
            extract.stdout.trim(),
            extract.stderr.trim()
        );
    }

    let mut compared = Compared {
        files: 0,
        json_files: 0,
        json_fields: 0,
        numeric_tolerance_matches: 0,
        binary_files: 0,
        binary_hashes_equal: true,
        only_in_native: Vec::new(),
        only_in_embedded: Vec::new(),
        skipped: vec![format!("{SCRIPT_FILE} (compared separately)")],
    };
    let mut mismatches = Vec::new();
    let native_files = bounded_files(&native_dir)?;
    let embedded_files = bounded_files(&embedded_dir)?;
    for name in &native_files {
        if name == SCRIPT_FILE {
            continue;
        }
        if !embedded_files.contains(name) {
            compared.only_in_native.push(name.clone());
            mismatches.push(Mismatch {
                file: name.clone(),
                field_path: "<file>".into(),
                native: Value::String("present".into()),
                embedded: Value::Null,
            });
        }
    }
    for name in &embedded_files {
        if name == SCRIPT_FILE {
            continue;
        }
        if !native_files.contains(name) {
            compared.only_in_embedded.push(name.clone());
            mismatches.push(Mismatch {
                file: name.clone(),
                field_path: "<file>".into(),
                native: Value::Null,
                embedded: Value::String("present".into()),
            });
        }
    }
    for name in native_files.intersection(&embedded_files) {
        let native_bytes = fs::read(native_dir.join(name))?;
        let embedded_bytes = fs::read(embedded_dir.join(name))?;
        compared.files += 1;
        if name.ends_with(".json") {
            compared.json_files += 1;
            let native_json: Value = serde_json::from_slice(&native_bytes)
                .with_context(|| format!("Native {name} is not valid JSON"))?;
            let embedded_json: Value = serde_json::from_slice(&embedded_bytes)
                .with_context(|| format!("Embedded {name} is not valid JSON"))?;
            diff_json(
                name,
                "",
                &native_json,
                &embedded_json,
                &mut compared,
                &mut mismatches,
            );
        } else {
            compared.binary_files += 1;
            if sha256(&native_bytes) != sha256(&embedded_bytes) {
                compared.binary_hashes_equal = false;
                mismatches.push(Mismatch {
                    file: name.clone(),
                    field_path: "<bytes>".into(),
                    native: Value::String(sha256(&native_bytes)),
                    embedded: Value::String(sha256(&embedded_bytes)),
                });
            }
        }
    }

    let embedded_script = fs::read(embedded_dir.join(SCRIPT_FILE)).ok();
    let script = ScriptFiles {
        native_sha256: sha256(native_script.as_bytes()),
        embedded_sha256: embedded_script.as_deref().map(sha256),
        identical: embedded_script
            .as_deref()
            .is_some_and(|bytes| sha256(bytes) == sha256(native_script.as_bytes())),
        bytes: native_script.len(),
    };

    let verify = backend
        .run(Operation::Verify, &[path.to_path_buf()])
        .await?;
    let integrity = Integrity {
        mac_stored: verify
            .json
            .as_ref()
            .and_then(|json| verify_field(json, "mac"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        mac_computed: verify
            .json
            .as_ref()
            .and_then(|json| verify_field(json, "computed_mac"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        mac_valid: verify
            .json
            .as_ref()
            .and_then(|json| verify_field(json, "valid"))
            .and_then(Value::as_bool),
        verify_exit_code: verify.exit_code,
    };

    let unchanged = fs::read(path).is_ok_and(|current| sha256(&current) == original_sha256);
    let first_mismatch = mismatches.first().cloned();
    let outcome = if mismatches.is_empty() && script.identical {
        "identical"
    } else {
        "divergent"
    };
    Ok(Report {
        schema_version: 1,
        fixture: Fixture {
            file_name: path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            sha256: original_sha256,
            bytes: bytes.len() as u64,
            format_version,
            unchanged,
        },
        readers: Readers {
            native: NATIVE_READER.to_owned(),
            embedded: format!("VPXTool {} / {EMBEDDED_VPIN}", vpxtool::cli::VERSION),
        },
        compared,
        mismatches,
        first_mismatch,
        script,
        integrity,
        outcome: outcome.to_owned(),
    })
}

fn verify_field<'a>(json: &'a Value, name: &str) -> Option<&'a Value> {
    json.as_array()?.first()?.get(name)
}

fn bounded_files(root: &Path) -> Result<BTreeSet<String>> {
    let mut files = BTreeSet::new();
    for entry in walkdir::WalkDir::new(root).sort_by_file_name() {
        let entry = entry?;
        if entry.file_type().is_file() {
            files.insert(
                entry
                    .path()
                    .strip_prefix(root)?
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
        }
    }
    Ok(files)
}

fn diff_json(
    file: &str,
    prefix: &str,
    native: &Value,
    embedded: &Value,
    compared: &mut Compared,
    mismatches: &mut Vec<Mismatch>,
) {
    match (native, embedded) {
        (Value::Object(left), Value::Object(right)) => {
            let keys: BTreeSet<&String> = left.keys().chain(right.keys()).collect();
            for key in keys {
                let path = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                match (left.get(key), right.get(key)) {
                    (Some(a), Some(b)) => diff_json(file, &path, a, b, compared, mismatches),
                    (a, b) => {
                        compared.json_fields += 1;
                        mismatches.push(Mismatch {
                            file: file.to_owned(),
                            field_path: path,
                            native: a.cloned().unwrap_or(Value::Null),
                            embedded: b.cloned().unwrap_or(Value::Null),
                        });
                    }
                }
            }
        }
        (Value::Array(left), Value::Array(right)) => {
            if left.len() != right.len() {
                compared.json_fields += 1;
                mismatches.push(Mismatch {
                    file: file.to_owned(),
                    field_path: format!("{prefix}.length"),
                    native: Value::from(left.len()),
                    embedded: Value::from(right.len()),
                });
            }
            for (index, (a, b)) in left.iter().zip(right.iter()).enumerate() {
                diff_json(
                    file,
                    &format!("{prefix}[{index}]"),
                    a,
                    b,
                    compared,
                    mismatches,
                );
            }
        }
        (Value::Number(left), Value::Number(right)) => {
            compared.json_fields += 1;
            let equal = match (left.as_f64(), right.as_f64()) {
                (Some(a), Some(b)) if a == b => true,
                (Some(a), Some(b)) => {
                    let scale = 1f64.max(a.abs()).max(b.abs());
                    let close = (a - b).abs() <= 1e-6 * scale;
                    if close {
                        compared.numeric_tolerance_matches += 1;
                    }
                    close
                }
                _ => left == right,
            };
            if !equal {
                mismatches.push(Mismatch {
                    file: file.to_owned(),
                    field_path: prefix.to_owned(),
                    native: native.clone(),
                    embedded: embedded.clone(),
                });
            }
        }
        _ => {
            compared.json_fields += 1;
            if native != embedded {
                mismatches.push(Mismatch {
                    file: file.to_owned(),
                    field_path: prefix.to_owned(),
                    native: native.clone(),
                    embedded: embedded.clone(),
                });
            }
        }
    }
}

pub(crate) fn sha256(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

struct Options {
    table: PathBuf,
    json: Option<PathBuf>,
}

fn parse(args: Vec<std::ffi::OsString>) -> Result<Options> {
    let mut args = args.into_iter();
    let mut table = None;
    let mut json = None;
    while let Some(value) = args.next() {
        let text = value
            .into_string()
            .map_err(|_| anyhow::anyhow!("arguments must be Unicode"))?;
        match text.as_str() {
            "--json" => {
                let path = args
                    .next()
                    .and_then(|value| value.into_string().ok())
                    .context("--json requires a path")?;
                if json.replace(PathBuf::from(path)).is_some() {
                    bail!("--json may be supplied once");
                }
            }
            other if other.starts_with("--") => bail!("unknown option {other}"),
            other => {
                if table.replace(PathBuf::from(other)).is_some() {
                    bail!("exactly one table path is accepted");
                }
            }
        }
    }
    Ok(Options {
        table: table.context("a table path is required")?,
        json,
    })
}

/// Entry point for `--vpin-differential`.
pub async fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    let options = match parse(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_DIFFERENTIAL_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let table = match crate::cli_path::resolve_table_file(&options.table) {
        Ok(table) => table,
        Err(error) => {
            eprintln!("VPX_DIFFERENTIAL_INVALID_INPUT: {error:#}");
            return 2;
        }
    };
    let report = match differential(&table).await {
        Ok(report) => report,
        Err(error) => {
            eprintln!("VPX_DIFFERENTIAL_EXECUTION_ERROR: {error:#}");
            return 4;
        }
    };
    let text = match serde_json::to_string_pretty(&report) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("VPX_DIFFERENTIAL_OUTPUT_ERROR: {error}");
            return 4;
        }
    };
    if let Some(path) = options.json {
        if path.exists() {
            eprintln!(
                "VPX_DIFFERENTIAL_OUTPUT_ERROR: {} already exists",
                path.display()
            );
            return 4;
        }
        let written = fs::File::create(&path).and_then(|mut file| writeln!(file, "{text}"));
        if let Err(error) = written {
            eprintln!("VPX_DIFFERENTIAL_OUTPUT_ERROR: {error}");
            return 4;
        }
    }
    println!("{text}");
    if report.outcome == "identical" { 0 } else { 1 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn compared() -> Compared {
        Compared {
            files: 0,
            json_files: 1,
            json_fields: 0,
            numeric_tolerance_matches: 0,
            binary_files: 0,
            binary_hashes_equal: true,
            only_in_native: Vec::new(),
            only_in_embedded: Vec::new(),
            skipped: Vec::new(),
        }
    }

    #[test]
    fn embedded_reader_versions_are_pinned() {
        assert_eq!(vpxtool::cli::VERSION, "0.40.6");
        assert_eq!(NATIVE_READER, "vpin 0.42.0");
    }

    #[test]
    fn json_diff_reports_missing_and_changed_fields() {
        let mut compared = compared();
        let mut mismatches = Vec::new();
        diff_json(
            "gamedata.json",
            "",
            &json!({"left": 0.0, "right": 952.0, "name": "Table"}),
            &json!({"left": 0.0, "right": 953.0, "extra": true}),
            &mut compared,
            &mut mismatches,
        );
        assert_eq!(compared.json_fields, 4);
        let paths: Vec<_> = mismatches.iter().map(|m| m.field_path.as_str()).collect();
        assert_eq!(paths, ["extra", "name", "right"]);
        assert_eq!(mismatches[1].native, json!("Table"));
        assert_eq!(mismatches[1].embedded, Value::Null);
    }

    #[test]
    fn float_drift_within_reader_precision_is_counted_not_reported() {
        let mut compared = compared();
        let mut mismatches = Vec::new();
        diff_json(
            "gameitems/Gate.Gate1.json",
            "",
            &json!({"angle_max": 1.5707964, "drag": [{"x": 0.1}]}),
            &json!({"angle_max": 1.5707963705062866, "drag": [{"x": 0.1}]}),
            &mut compared,
            &mut mismatches,
        );
        assert!(mismatches.is_empty(), "{mismatches:?}");
        assert_eq!(compared.numeric_tolerance_matches, 1);
        assert_eq!(compared.json_fields, 2);
    }

    #[test]
    fn array_length_differences_are_reported_before_elements() {
        let mut compared = compared();
        let mut mismatches = Vec::new();
        diff_json(
            "collections.json",
            "",
            &json!([{"name": "A"}]),
            &json!([{"name": "A"}, {"name": "B"}]),
            &mut compared,
            &mut mismatches,
        );
        assert_eq!(mismatches.len(), 1);
        assert_eq!(mismatches[0].field_path, ".length");
    }

    #[test]
    fn arguments_are_strict() {
        assert!(parse(vec!["a.vpx".into()]).is_ok());
        assert!(parse(vec![]).is_err());
        assert!(parse(vec!["a.vpx".into(), "b.vpx".into()]).is_err());
        assert!(parse(vec!["--unknown".into(), "x".into()]).is_err());
    }
}
