//! Semantic diff of two extracted VPX project trees.
//!
//! Compares extracted `extract`/`assemble` directories by relative file path and
//! content hash, then adds bounded semantic summaries: script line/handler
//! deltas and game-item added/removed/changed objects. Read-only and bounded
//! (10,000 files per tree, 200 entries per list, 16 MiB per JSON/script file).
use anyhow::{Context, Result, bail};
use regex::Regex;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const MAX_FILES: usize = 10_000;
const MAX_LIST: usize = 200;
const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, Serialize)]
struct ChangedFile {
    path: String,
    kind: &'static str,
    bytes_a: u64,
    bytes_b: u64,
}

#[derive(Debug, Serialize)]
struct ScriptDelta {
    lines_a: usize,
    lines_b: usize,
    line_delta: i64,
    handlers_added: Vec<String>,
    handlers_removed: Vec<String>,
}

#[derive(Debug, Serialize)]
struct ObjectChange {
    kind: String,
    name: String,
    changed_fields: Vec<String>,
}

#[derive(Debug, Serialize)]
struct ObjectDelta {
    count_a: usize,
    count_b: usize,
    added: Vec<String>,
    removed: Vec<String>,
    changed: Vec<ObjectChange>,
}

#[derive(Debug, Serialize)]
struct Summary {
    files_a: usize,
    files_b: usize,
    added: usize,
    removed: usize,
    changed: usize,
    unchanged: usize,
    identical: bool,
}

#[derive(Debug, Serialize)]
struct Report {
    schema_version: u32,
    tree_a: String,
    tree_b: String,
    summary: Summary,
    added: Vec<String>,
    removed: Vec<String>,
    changed: Vec<ChangedFile>,
    #[serde(skip_serializing_if = "Option::is_none")]
    script: Option<ScriptDelta>,
    #[serde(skip_serializing_if = "Option::is_none")]
    objects: Option<ObjectDelta>,
}

fn file_kind(path: &str) -> &'static str {
    let lower = path.to_ascii_lowercase();
    if lower == "script.vbs" || lower.ends_with(".vbs") {
        "script"
    } else if lower.starts_with("gameitems/") {
        "gameitem"
    } else if lower.starts_with("images/") {
        "image"
    } else if lower.starts_with("sounds/") {
        "sound"
    } else if lower.ends_with(".json") {
        "json"
    } else {
        "other"
    }
}

fn collect(root: &Path) -> Result<BTreeMap<String, PathBuf>> {
    let mut files = BTreeMap::new();
    for entry in walkdir::WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_map(Result::ok)
    {
        if !entry.file_type().is_file() {
            continue;
        }
        if files.len() >= MAX_FILES {
            bail!("tree exceeds the {MAX_FILES}-file limit");
        }
        let relative = entry
            .path()
            .strip_prefix(root)
            .context("path escaped tree root")?
            .to_string_lossy()
            .replace('\\', "/");
        files.insert(relative, entry.path().to_path_buf());
    }
    Ok(files)
}

fn sha256(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    let mut digest = Sha256::new();
    digest.update(&bytes);
    Ok(format!("{:x}", digest.finalize()))
}

fn handlers(script: &str) -> BTreeSet<String> {
    let pattern = Regex::new(
        r"(?im)^\s*(?:Public\s+|Private\s+)?(?:Sub|Function|Property\s+(?:Get|Let|Set))\s+([A-Za-z_][A-Za-z0-9_]*)",
    )
    .expect("handler regex");
    pattern
        .captures_iter(script)
        .filter_map(|capture| capture.get(1))
        .map(|matched| matched.as_str().to_ascii_lowercase())
        .collect()
}

fn read_text(path: &Path) -> String {
    std::fs::read(path)
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default()
}

fn flatten(value: &serde_json::Value) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    if let Some(object) = value.as_object() {
        for (key, value) in object {
            if key == "name" {
                continue;
            }
            out.insert(key.clone(), value.to_string());
        }
    }
    out
}

fn load_objects(root: &Path) -> BTreeMap<String, (String, BTreeMap<String, String>)> {
    let mut objects = BTreeMap::new();
    let Ok(entries) = std::fs::read_dir(root.join("gameitems")) else {
        return objects;
    };
    for entry in entries.flatten().take(MAX_FILES) {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        if std::fs::metadata(&path)
            .map(|meta| meta.len())
            .unwrap_or(u64::MAX)
            > MAX_FILE_BYTES
        {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            continue;
        };
        let Some(kind) = value
            .get("_type")
            .and_then(|kind| kind.as_str())
            .map(str::to_string)
            .or_else(|| {
                path.file_stem()
                    .and_then(|stem| stem.to_str())
                    .and_then(|stem| stem.split_once('.'))
                    .map(|(kind, _)| kind.to_string())
            })
        else {
            continue;
        };
        let Some(name) = value
            .get("name")
            .and_then(|name| name.as_str())
            .map(str::to_string)
        else {
            continue;
        };
        objects.insert(name.clone(), (kind, flatten(&value)));
    }
    objects
}

fn tree_diff(a: &Path, b: &Path) -> Result<Report> {
    let files_a = collect(a)?;
    let files_b = collect(b)?;
    let mut added = Vec::new();
    let mut removed = Vec::new();
    let mut changed = Vec::new();
    let mut unchanged = 0usize;
    for path in files_b.keys() {
        if !files_a.contains_key(path) {
            added.push(path.clone());
        }
    }
    for path in files_a.keys() {
        if !files_b.contains_key(path) {
            removed.push(path.clone());
        }
    }
    for (path, path_a) in &files_a {
        let Some(path_b) = files_b.get(path) else {
            continue;
        };
        let meta_a = std::fs::metadata(path_a)
            .map(|meta| meta.len())
            .unwrap_or(0);
        let meta_b = std::fs::metadata(path_b)
            .map(|meta| meta.len())
            .unwrap_or(0);
        if meta_a == meta_b && sha256(path_a)? == sha256(path_b)? {
            unchanged += 1;
        } else {
            changed.push(ChangedFile {
                path: path.clone(),
                kind: file_kind(path),
                bytes_a: meta_a,
                bytes_b: meta_b,
            });
        }
    }
    added.truncate(MAX_LIST);
    removed.truncate(MAX_LIST);
    changed.truncate(MAX_LIST);

    let script = match (files_a.get("script.vbs"), files_b.get("script.vbs")) {
        (Some(a_script), Some(b_script)) => {
            let text_a = read_text(a_script);
            let text_b = read_text(b_script);
            let lines_a = text_a.lines().count();
            let lines_b = text_b.lines().count();
            let handlers_a = handlers(&text_a);
            let handlers_b = handlers(&text_b);
            Some(ScriptDelta {
                lines_a,
                lines_b,
                line_delta: lines_b as i64 - lines_a as i64,
                handlers_added: handlers_b
                    .difference(&handlers_a)
                    .take(MAX_LIST)
                    .cloned()
                    .collect(),
                handlers_removed: handlers_a
                    .difference(&handlers_b)
                    .take(MAX_LIST)
                    .cloned()
                    .collect(),
            })
        }
        _ => None,
    };

    let objects_a = load_objects(a);
    let objects_b = load_objects(b);
    let mut obj_added: Vec<String> = objects_b
        .keys()
        .filter(|name| !objects_a.contains_key(*name))
        .take(MAX_LIST)
        .cloned()
        .collect();
    let mut obj_removed: Vec<String> = objects_a
        .keys()
        .filter(|name| !objects_b.contains_key(*name))
        .take(MAX_LIST)
        .cloned()
        .collect();
    obj_added.sort();
    obj_removed.sort();
    let mut obj_changed = Vec::new();
    for (name, (kind_b, fields_b)) in &objects_b {
        let Some((kind_a, fields_a)) = objects_a.get(name) else {
            continue;
        };
        let mut changed_fields: BTreeSet<String> = BTreeSet::new();
        for (field, value) in fields_b {
            if fields_a.get(field) != Some(value) {
                changed_fields.insert(field.clone());
            }
        }
        for field in fields_a.keys() {
            if !fields_b.contains_key(field) {
                changed_fields.insert(field.clone());
            }
        }
        if kind_a != kind_b {
            changed_fields.insert("_type".into());
        }
        if !changed_fields.is_empty() && obj_changed.len() < MAX_LIST {
            obj_changed.push(ObjectChange {
                kind: kind_b.clone(),
                name: name.clone(),
                changed_fields: changed_fields.into_iter().collect(),
            });
        }
    }
    let objects = Some(ObjectDelta {
        count_a: objects_a.len(),
        count_b: objects_b.len(),
        added: obj_added,
        removed: obj_removed,
        changed: obj_changed,
    });

    let identical = added.is_empty()
        && removed.is_empty()
        && changed.is_empty()
        && files_a.len() == files_b.len();
    Ok(Report {
        schema_version: 1,
        tree_a: a.display().to_string(),
        tree_b: b.display().to_string(),
        summary: Summary {
            files_a: files_a.len(),
            files_b: files_b.len(),
            added: added.len(),
            removed: removed.len(),
            changed: changed.len(),
            unchanged,
            identical,
        },
        added,
        removed,
        changed,
        script,
        objects,
    })
}

fn parse(args: Vec<std::ffi::OsString>) -> Result<(PathBuf, PathBuf, bool, bool)> {
    let mut paths = Vec::new();
    let mut json = false;
    let mut brief = false;
    for value in args {
        let text = value
            .into_string()
            .map_err(|_| anyhow::anyhow!("arguments must be Unicode"))?;
        match text.as_str() {
            "--json" => json = true,
            "--brief" => brief = true,
            other if other.starts_with('-') => bail!("unknown option {other}"),
            other => paths.push(PathBuf::from(other)),
        }
    }
    if paths.len() != 2 {
        bail!("--tree-diff requires exactly two extracted tree directories");
    }
    Ok((paths.remove(0), paths.remove(0), json, brief))
}

/// Entry point for `--tree-diff <treeA> <treeB> [--json] [--brief]`.
/// Returns 0 identical, 1 differences, 2 invalid input, 4 execution/output error.
pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    let (tree_a, tree_b, json, brief) = match parse(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_TREE_DIFF_INVALID_INPUT: {error}");
            return 2;
        }
    };
    for tree in [&tree_a, &tree_b] {
        if !tree.is_dir() {
            eprintln!(
                "VPX_TREE_DIFF_INVALID_INPUT: {} is not a directory",
                tree.display()
            );
            return 2;
        }
    }
    let report = match tree_diff(&tree_a, &tree_b) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("VPX_TREE_DIFF_EXECUTION_ERROR: {error:#}");
            return 4;
        }
    };
    if json {
        match serde_json::to_string_pretty(&report) {
            Ok(text) => println!("{text}"),
            Err(error) => {
                eprintln!("VPX_TREE_DIFF_OUTPUT_ERROR: {error}");
                return 4;
            }
        }
    } else {
        let summary = &report.summary;
        println!(
            "tree diff: {} files -> {} files; added={} removed={} changed={} unchanged={} identical={}",
            summary.files_a,
            summary.files_b,
            summary.added,
            summary.removed,
            summary.changed,
            summary.unchanged,
            summary.identical
        );
        if !brief {
            for path in &report.added {
                println!("  + {path}");
            }
            for path in &report.removed {
                println!("  - {path}");
            }
            for file in &report.changed {
                println!(
                    "  ~ {} ({}, {} -> {} bytes)",
                    file.path, file.kind, file.bytes_a, file.bytes_b
                );
            }
            if let Some(script) = &report.script {
                println!(
                    "  script: lines {} -> {} (delta {:+}), handlers +{} -{}",
                    script.lines_a,
                    script.lines_b,
                    script.line_delta,
                    script.handlers_added.len(),
                    script.handlers_removed.len()
                );
            }
            if let Some(objects) = &report.objects {
                println!(
                    "  objects: {} -> {} (added {}, removed {}, changed {})",
                    objects.count_a,
                    objects.count_b,
                    objects.added.len(),
                    objects.removed.len(),
                    objects.changed.len()
                );
            }
        }
    }
    if report.summary.identical { 0 } else { 1 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn detects_script_and_object_changes() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        write(&a.join("script.vbs"), "Sub Main()\r\nEnd Sub\r\n");
        write(
            &b.join("script.vbs"),
            "Sub Main()\r\nEnd Sub\r\nSub Extra()\r\nEnd Sub\r\n",
        );
        write(
            &a.join("gameitems/Light.L1.json"),
            r#"{"name":"L1","_type":"Light","x":1}"#,
        );
        write(
            &b.join("gameitems/Light.L1.json"),
            r#"{"name":"L1","_type":"Light","x":2}"#,
        );
        write(
            &b.join("gameitems/Light.L2.json"),
            r#"{"name":"L2","_type":"Light","x":0}"#,
        );

        let report = tree_diff(&a, &b).unwrap();
        assert!(!report.summary.identical);
        let script = report.script.unwrap();
        assert_eq!(script.handlers_added, vec!["extra".to_string()]);
        let objects = report.objects.unwrap();
        assert_eq!(objects.added, vec!["L2".to_string()]);
        assert_eq!(objects.changed.len(), 1);
        assert!(objects.changed[0].changed_fields.contains(&"x".to_string()));
    }
}
