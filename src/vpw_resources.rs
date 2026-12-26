//! Read-only inventory of locally supplied VPW resources.
//!
//! The doctor never executes a table script, never writes to a configured
//! root and never copies donor content. It reads file metadata, the stored
//! table script and the format version, then classifies variants by content
//! markers as well as by filename so that a renamed file is still found.
use crate::baseline::sha256;
use anyhow::Result;
use serde::Serialize;
use std::{collections::BTreeSet, env, fs, path::Path};

/// Unpacked VPW example and resource package.
pub const RESOURCES_ROOT_ENV: &str = "VPX_VPW_RESOURCES_ROOT";
/// Reusable local VPW tables, grouped by the intended manufacturer.
pub const TABLES_ROOT_ENV: &str = "VPX_VPW_TABLES_ROOT";
/// Visual Pinball 10.9 executable. Its `scripts` folder holds `controller.vbs`.
pub const PLAYER_EXE_ENV: &str = "VPX_PLAYER_EXE";
/// Lowest table format this project constructs and supports as a starter.
pub const MINIMUM_FORMAT_VERSION: u32 = 1072;
const MAX_DEPTH: usize = 8;
const MAX_FILES: usize = 4096;
const MAX_VPX_BYTES: u64 = 512 * 1024 * 1024;
const BUILTIN_SCRIPTS: [&str; 3] = ["core.vbs", "vpmkeys.vbs", "wpc.vbs"];
/// Script that ships with the player (and VPinMAME), never with a table.
const PLAYER_SCRIPT: &str = "controller.vbs";

#[derive(Debug, Serialize)]
pub struct Doctor {
    pub schema_version: u32,
    pub read_only: bool,
    pub roots: Vec<RootReport>,
    /// Player-side script resolution: `controller.vbs` lives in the `scripts`
    /// folder next to the Visual Pinball executable.
    pub player: PlayerReport,
    pub variants: Vec<Variant>,
    pub summary: Summary,
    pub pending: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct PlayerReport {
    pub configured: bool,
    pub exe: Option<String>,
    pub scripts_dir: Option<String>,
    pub controller_vbs_present: bool,
    pub controller_vbs_sha256: Option<String>,
}

impl PlayerReport {
    fn absent() -> Self {
        Self {
            configured: false,
            exe: None,
            scripts_dir: None,
            controller_vbs_present: false,
            controller_vbs_sha256: None,
        }
    }
}

/// Resolves `controller.vbs` from the `scripts` folder next to the player exe.
fn player_report() -> PlayerReport {
    let Some(exe) = env::var_os(PLAYER_EXE_ENV).map(std::path::PathBuf::from) else {
        return PlayerReport::absent();
    };
    let Some(directory) = exe.parent().map(std::path::Path::to_path_buf) else {
        return PlayerReport::absent();
    };
    let scripts = directory.join("scripts");
    let controller = scripts.join(PLAYER_SCRIPT);
    let digest = fs::read(&controller).ok().map(|bytes| sha256(&bytes));
    PlayerReport {
        configured: true,
        exe: Some(exe.to_string_lossy().into_owned()),
        scripts_dir: scripts
            .is_dir()
            .then(|| scripts.to_string_lossy().into_owned()),
        controller_vbs_present: digest.is_some(),
        controller_vbs_sha256: digest,
    }
}

#[derive(Debug, Serialize)]
pub struct RootReport {
    pub env: &'static str,
    pub configured: bool,
    pub status: &'static str,
    pub code: &'static str,
    pub scanned: usize,
}

#[derive(Debug, Serialize)]
pub struct Summary {
    pub tables_scanned: usize,
    pub basic: usize,
    pub reference: usize,
    pub incompatible: usize,
    pub unknown: usize,
    pub unresolved_dependencies: usize,
}

#[derive(Debug, Serialize)]
pub struct Variant {
    pub env: &'static str,
    pub relative_path: String,
    pub sha256: Option<String>,
    pub bytes: u64,
    pub readable: bool,
    pub format_version: Option<u32>,
    pub table_name: Option<String>,
    pub script_sha256: Option<String>,
    pub script_bytes: usize,
    pub sidecars: Vec<String>,
    pub markers: Markers,
    /// `basic`, `reference`, `incompatible` or `unknown`.
    pub classification: &'static str,
    /// `filename_and_contents`, `contents`, `filename` or `none`.
    pub classified_by: &'static str,
    pub reasons: Vec<String>,
    pub dependencies: Vec<Dependency>,
}

#[derive(Debug, Serialize)]
pub struct Markers {
    pub physics: bool,
    pub mechanical_sound: bool,
}

#[derive(Debug, Serialize)]
pub struct Dependency {
    pub name: String,
    pub resolved: bool,
    pub source: &'static str,
}

struct Classification {
    classification: &'static str,
    classified_by: &'static str,
    reasons: Vec<String>,
}

/// Classifies one candidate from its filename hint and content markers.
///
/// Content decides: a renamed package is still found by its physics and
/// mechanical sound modules, and a Basic-named file without them is
/// reported as incompatible instead of silently accepted.
fn classify(
    file_stem: &str,
    table_name: Option<&str>,
    markers: &Markers,
    format_version: Option<u32>,
) -> Classification {
    let mut reasons = Vec::new();
    let names = format!(
        "{} {}",
        file_stem.to_ascii_lowercase(),
        table_name.unwrap_or_default().to_ascii_lowercase()
    );
    let name_basic = names.contains("basic");
    let name_reference = names.contains("example") || names.contains("resource");
    let contents = markers.physics && markers.mechanical_sound;
    if !markers.physics {
        reasons.push("no nFozzy physics marker in the stored script".to_owned());
    }
    if !markers.mechanical_sound {
        reasons.push("no Fleep mechanical sound marker in the stored script".to_owned());
    }
    match format_version {
        Some(version) if version < MINIMUM_FORMAT_VERSION => reasons.push(format!(
            "format version {version} is below the supported minimum {MINIMUM_FORMAT_VERSION}"
        )),
        None => reasons.push("format version could not be read".to_owned()),
        Some(_) => {}
    }
    let format_ok = format_version.is_some_and(|version| version >= MINIMUM_FORMAT_VERSION);
    if contents && format_ok {
        // An explicit Basic hint wins: the published package ships
        // "Basic Example Table VPW 1.7.1.vpx", whose name also contains
        // "Example" yet is the Basic variant.
        let (classification, by) = if name_basic {
            ("basic", "filename_and_contents")
        } else if name_reference {
            ("reference", "filename_and_contents")
        } else {
            ("basic", "contents")
        };
        return Classification {
            classification,
            classified_by: by,
            reasons,
        };
    }
    if name_basic || name_reference {
        return Classification {
            classification: "incompatible",
            classified_by: "filename",
            reasons,
        };
    }
    Classification {
        classification: "unknown",
        classified_by: "none",
        reasons,
    }
}

fn markers(script: &str) -> Markers {
    let lower = script.to_ascii_lowercase();
    Markers {
        physics: lower.contains("nfozzy"),
        mechanical_sound: lower.contains("fleep"),
    }
}

/// Literal `GetTextFile "<name>"` dependencies declared by a script.
/// Uses `script_analysis::scan_statements` so comments, string literals, and
/// partial identifier matches are ignored.
fn dependencies(script: &str, siblings: &BTreeSet<String>) -> Vec<Dependency> {
    use crate::script_analysis::Token;
    let mut found = BTreeSet::new();
    let _ = crate::script_analysis::scan_statements(script, |_line, tokens| {
        for (i, token) in tokens.iter().enumerate() {
            if !matches!(token, Token::Word(w) if w.eq_ignore_ascii_case("gettextfile")) {
                continue;
            }
            let mut arg = i + 1;
            if matches!(tokens.get(arg), Some(Token::Symbol(b'('))) {
                arg += 1;
            }
            if let Some(Token::Quoted(raw)) = tokens.get(arg) {
                let name = raw.trim();
                if !name.is_empty() && name.len() <= 128 {
                    found.insert(name.to_ascii_lowercase());
                }
            }
        }
    });
    found
        .into_iter()
        .map(|name| {
            let builtin = BUILTIN_SCRIPTS.contains(&name.as_str());
            let sibling = siblings.contains(&name);
            Dependency {
                resolved: builtin || sibling,
                source: if builtin {
                    "vpinball_builtin"
                } else if sibling {
                    "sibling_file"
                } else {
                    "unresolved"
                },
                name,
            }
        })
        .collect()
}

/// Inventories the roots named by the two environment variables.
pub fn doctor_from_env() -> Doctor {
    let configured = [
        (
            RESOURCES_ROOT_ENV,
            env::var_os(RESOURCES_ROOT_ENV).map(std::path::PathBuf::from),
        ),
        (
            TABLES_ROOT_ENV,
            env::var_os(TABLES_ROOT_ENV).map(std::path::PathBuf::from),
        ),
    ];
    doctor(&configured)
}

/// Inventories the supplied roots without modifying them.
pub fn doctor(roots: &[(&'static str, Option<std::path::PathBuf>)]) -> Doctor {
    let mut reports = Vec::new();
    let mut variants = Vec::new();
    for (name, root) in roots {
        let report = match root {
            None => RootReport {
                env: name,
                configured: false,
                status: "absent",
                code: "VPW_ROOT_UNSET",
                scanned: 0,
            },
            Some(path) if !path.is_dir() => RootReport {
                env: name,
                configured: true,
                status: "absent",
                code: "VPW_ROOT_UNAVAILABLE",
                scanned: 0,
            },
            Some(path) => {
                let mut scanned = 0;
                match scan_root(name, path, &mut variants, &mut scanned) {
                    Ok(()) => RootReport {
                        env: name,
                        configured: true,
                        status: "ok",
                        code: "OK",
                        scanned,
                    },
                    Err(_) => RootReport {
                        env: name,
                        configured: true,
                        status: "failed",
                        code: "VPW_ROOT_UNREADABLE",
                        scanned,
                    },
                }
            }
        };
        reports.push(report);
    }
    variants.sort_by(|a, b| (a.env, &a.relative_path).cmp(&(b.env, &b.relative_path)));
    let player = player_report();
    // `controller.vbs` ships with the player, so a configured player resolves it
    // for every table that includes it.
    if player.controller_vbs_present {
        for variant in &mut variants {
            for dependency in &mut variant.dependencies {
                if dependency.name == PLAYER_SCRIPT && !dependency.resolved {
                    dependency.resolved = true;
                    dependency.source = "player_scripts";
                }
            }
        }
    }
    let count = |classification: &str| {
        variants
            .iter()
            .filter(|variant| variant.classification == classification)
            .count()
    };
    let summary = Summary {
        tables_scanned: variants.len(),
        basic: count("basic"),
        reference: count("reference"),
        incompatible: count("incompatible"),
        unknown: count("unknown"),
        unresolved_dependencies: variants
            .iter()
            .map(|variant| {
                variant
                    .dependencies
                    .iter()
                    .filter(|dependency| !dependency.resolved)
                    .count()
            })
            .sum(),
    };
    let mut pending = Vec::new();
    for report in &reports {
        if report.status != "ok" {
            pending.push(format!(
                "{}: {} (configure a readable directory outside the repository)",
                report.env, report.code
            ));
        }
    }
    if summary.basic == 0 {
        pending.push(
            "No VPW Basic variant was found. Download the VPW Example & Resource Table package from VPUniverse, unpack it outside the repository and point VPX_VPW_RESOURCES_ROOT at it.".to_owned(),
        );
    }
    if summary.unresolved_dependencies > 0 {
        let unresolved: BTreeSet<&str> = variants
            .iter()
            .flat_map(|variant| variant.dependencies.iter())
            .filter(|dependency| !dependency.resolved)
            .map(|dependency| dependency.name.as_str())
            .collect();
        if unresolved.contains(PLAYER_SCRIPT) {
            if !player.configured {
                pending.push(format!(
                    "{} is unresolved: set {PLAYER_EXE_ENV} to the Visual Pinball 10.9 executable; the player keeps {PLAYER_SCRIPT} in its scripts folder.",
                    PLAYER_SCRIPT
                ));
            } else if !player.controller_vbs_present {
                pending.push(format!(
                    "{} was not found under the scripts folder next to {PLAYER_EXE_ENV}; install the player with its bundled scripts.",
                    PLAYER_SCRIPT
                ));
            }
        }
    }
    Doctor {
        schema_version: 1,
        read_only: true,
        roots: reports,
        player,
        variants,
        summary,
        pending,
    }
}

fn scan_root(
    env_name: &'static str,
    root: &Path,
    variants: &mut Vec<Variant>,
    scanned: &mut usize,
) -> Result<()> {
    fs::read_dir(root)?;
    let walker = walkdir::WalkDir::new(root)
        .max_depth(MAX_DEPTH)
        .sort_by_file_name();
    for entry in walker.into_iter().filter_map(std::result::Result::ok) {
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        if !path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("vpx"))
        {
            continue;
        }
        if *scanned >= MAX_FILES {
            break;
        }
        *scanned += 1;
        let relative_path = path
            .strip_prefix(root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        variants.push(inspect(env_name, path, relative_path));
    }
    Ok(())
}

fn empty_variant(
    env_name: &'static str,
    relative_path: String,
    bytes: u64,
    sidecars: Vec<String>,
    reason: &str,
) -> Variant {
    Variant {
        env: env_name,
        relative_path,
        sha256: None,
        bytes,
        readable: false,
        format_version: None,
        table_name: None,
        script_sha256: None,
        script_bytes: 0,
        sidecars,
        markers: Markers {
            physics: false,
            mechanical_sound: false,
        },
        classification: "incompatible",
        classified_by: "none",
        reasons: vec![reason.to_owned()],
        dependencies: Vec::new(),
    }
}

fn inspect(env_name: &'static str, path: &Path, relative_path: String) -> Variant {
    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let own_name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let siblings: BTreeSet<String> = path
        .parent()
        .and_then(|parent| fs::read_dir(parent).ok())
        .map(|entries| {
            entries
                .filter_map(std::result::Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().to_ascii_lowercase())
                .collect()
        })
        .unwrap_or_default();
    let sidecars = siblings
        .iter()
        .filter(|name| {
            *name != &own_name
                && name.starts_with(&stem.to_ascii_lowercase())
                && !name.ends_with(".vpx")
        })
        .cloned()
        .collect::<Vec<_>>();
    let metadata = match fs::metadata(path) {
        Ok(metadata) if metadata.len() <= MAX_VPX_BYTES => metadata,
        Ok(metadata) => {
            return empty_variant(
                env_name,
                relative_path,
                metadata.len(),
                sidecars,
                "file is larger than the bounded read limit",
            );
        }
        Err(_) => {
            return empty_variant(
                env_name,
                relative_path,
                0,
                sidecars,
                "file metadata cannot be read",
            );
        }
    };
    let Ok(fp) = crate::change_plan::fingerprint(path) else {
        return empty_variant(
            env_name,
            relative_path,
            metadata.len(),
            sidecars,
            "file cannot be read",
        );
    };
    let digest = fp.sha256;
    let parsed = vpin::vpx::open(path).and_then(|mut file| {
        let version = file.read_version()?;
        let info = file.read_tableinfo()?;
        let gamedata = file.read_gamedata()?;
        Ok((version.u32(), info.table_name, gamedata.code.string))
    });
    let (format_version, table_name, script) = match parsed {
        Ok((version, name, script)) => (Some(version), name, script),
        Err(_) => (None, None, String::new()),
    };
    let markers = markers(&script);
    let classification = classify(&stem, table_name.as_deref(), &markers, format_version);
    Variant {
        env: env_name,
        relative_path,
        sha256: Some(digest),
        bytes: metadata.len(),
        readable: true,
        format_version,
        table_name,
        script_sha256: Some(sha256(script.as_bytes())),
        script_bytes: script.len(),
        sidecars,
        markers,
        classification: classification.classification,
        classified_by: classification.classified_by,
        reasons: classification.reasons,
        dependencies: dependencies(&script, &siblings),
    }
}

/// Reads one classified variant again by its reported relative path. The
/// configured root is resolved through the environment, never stored, and the
/// bytes must still match the digest the doctor reported.
pub fn read_variant(variant: &Variant) -> Result<Vec<u8>> {
    let root = env::var_os(variant.env)
        .map(std::path::PathBuf::from)
        .ok_or_else(|| anyhow::anyhow!("{} is not configured", variant.env))?;
    if variant.relative_path.contains('\\') {
        anyhow::bail!("variant path must use forward slashes");
    }
    let path = crate::asset_plan::resolve_file(&root, &variant.relative_path)
        .map_err(|error| anyhow::anyhow!("cannot resolve the local variant: {error}"))?;
    let bytes = fs::read(&path)
        .map_err(|error| anyhow::anyhow!("cannot read the local variant: {error}"))?;
    let digest = sha256(&bytes);
    if variant.sha256.as_deref() != Some(digest.as_str()) {
        anyhow::bail!("the local variant changed since it was classified");
    }
    Ok(bytes)
}

/// Entry point for `--vpw-resources-doctor`.
pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    if !args.is_empty() {
        eprintln!("VPW_DOCTOR_INVALID_INPUT: --vpw-resources-doctor takes no arguments");
        return 2;
    }
    match serde_json::to_string_pretty(&doctor_from_env()) {
        Ok(text) => {
            println!("{text}");
            0
        }
        Err(error) => {
            eprintln!("VPW_DOCTOR_OUTPUT_ERROR: {error}");
            4
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn markers_of(physics: bool, mechanical_sound: bool) -> Markers {
        Markers {
            physics,
            mechanical_sound,
        }
    }

    #[test]
    fn content_markers_find_a_renamed_basic_variant() {
        let classification = classify(
            "vendor_renamed_starter",
            None,
            &markers_of(true, true),
            Some(1080),
        );
        assert_eq!(classification.classification, "basic");
        assert_eq!(classification.classified_by, "contents");
        assert!(classification.reasons.is_empty());
    }

    #[test]
    fn basic_named_file_without_modules_is_incompatible() {
        let classification = classify(
            "VPW Basic",
            Some("VPW Basic"),
            &markers_of(true, false),
            Some(1080),
        );
        assert_eq!(classification.classification, "incompatible");
        assert_eq!(classification.reasons.len(), 1);
        assert!(classification.reasons[0].contains("Fleep"));
    }

    #[test]
    fn old_format_is_rejected_even_with_markers() {
        let classification = classify("VPW Basic", None, &markers_of(true, true), Some(1000));
        assert_eq!(classification.classification, "incompatible");
        assert!(classification.reasons[0].contains("below the supported minimum"));
    }

    #[test]
    fn a_basic_hint_wins_over_a_reference_hint() {
        // The published package ships "Basic Example Table VPW 1.7.1.vpx".
        let classification = classify(
            "Basic Example Table VPW 1.7.1",
            Some("Basic VPW Example Table"),
            &markers_of(true, true),
            Some(1080),
        );
        assert_eq!(classification.classification, "basic");
        assert_eq!(classification.classified_by, "filename_and_contents");
        // The full example and the ROM demo stay references.
        for name in [
            "Example Table VPW 1.7",
            "ROM Example Table VPW 1.7",
            "VPW Example & Resource Table",
        ] {
            assert_eq!(
                classify(name, None, &markers_of(true, true), Some(1080)).classification,
                "reference",
                "{name}"
            );
        }
    }

    #[test]
    fn reference_variant_needs_the_reference_hint() {
        let classification = classify(
            "VPW Example & Resource Table",
            None,
            &markers_of(true, true),
            Some(1080),
        );
        assert_eq!(classification.classification, "reference");
        let unrelated = classify("Unknown donor", None, &markers_of(false, false), Some(1080));
        assert_eq!(unrelated.classification, "unknown");
        assert_eq!(unrelated.classified_by, "none");
    }

    #[test]
    fn literal_dependencies_are_resolved_or_reported() {
        let siblings = BTreeSet::from(["local_physics.vbs".to_string()]);
        let found = dependencies(
            "ExecuteGlobal GetTextFile(\"core.vbs\")\r\nExecuteGlobal GetTextFile(\"local_physics.vbs\")\r\nExecuteGlobal GetTextFile(\"absent.vbs\")\r\n",
            &siblings,
        );
        let by_name: BTreeMap<_, _> = found
            .iter()
            .map(|dependency| (dependency.name.as_str(), dependency))
            .collect();
        assert!(by_name["core.vbs"].resolved);
        assert_eq!(by_name["core.vbs"].source, "vpinball_builtin");
        assert!(by_name["local_physics.vbs"].resolved);
        assert!(!by_name["absent.vbs"].resolved);
        assert_eq!(by_name["absent.vbs"].source, "unresolved");
    }

    #[test]
    fn unconfigured_roots_are_reported_not_guessed() {
        let report = doctor(&[(RESOURCES_ROOT_ENV, None), (TABLES_ROOT_ENV, None)]);
        assert!(report.read_only);
        assert_eq!(report.roots.len(), 2);
        assert!(report.roots.iter().all(|root| root.status == "absent"));
        assert_eq!(report.summary.tables_scanned, 0);
        assert!(report.pending.iter().any(|line| line.contains("VPW Basic")));
    }
}
