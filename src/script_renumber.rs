//! Script renumbering plan from a device map (C11 of the conversion workflow).
//!
//! Rewrites only the integer arguments of the controller device calls in the
//! embedded script through an old→new table derived from a device map (C4) and
//! the script symbol table (C2). It writes a fresh script file plus a report
//! containing the structure diff (C6) and symbol delta, and never applies the
//! script to the table.
//!
//! The old→new derivation fails closed. A map row may carry an explicit
//! `old_number`; otherwise the old number is anchored by (a) a compatible site
//! whose registered `handler` equals the row's object name, or (b) the trailing
//! decimal digits of the row's object name when a compatible site uses that
//! number. Ambiguous anchors, unresolved expressions, unmapped sites,
//! non-unique targets and zero-change plans are refused without writing.
use crate::{
    change_plan::{self, Fingerprint},
    device_map::{DeviceMap, MapRow},
    script_structure_diff::{self, ScriptSource, StructureDiff, SymbolDelta},
    script_symbols::{self, LocatedSite},
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io::Write;
use std::path::Path;

/// Largest script read or written, matching the compatibility scanner.
const MAX_SCRIPT: usize = 8 * 1024 * 1024;
/// At most this many rewritten sites are listed in the report.
const MAX_CHANGES: usize = 2000;
/// Refusal diagnostics name at most this many sites before summarizing.
const MAX_ISSUES: usize = 20;

/// A planning failure, split so the CLI can keep the shared exit-code contract:
/// 2 invalid input, 3 refused/blocked, 4 execution or output error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenumberFailure {
    InvalidInput(String),
    Refused(String),
    Execution(String),
    Output(String),
}

impl fmt::Display for RenumberFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput(message)
            | Self::Refused(message)
            | Self::Execution(message)
            | Self::Output(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for RenumberFailure {}

fn execution(context: impl fmt::Display) -> RenumberFailure {
    RenumberFailure::Execution(context.to_string())
}

fn absolute_lexical(path: &Path) -> std::path::PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    if let (Some(parent), Some(name)) = (absolute.parent(), absolute.file_name())
        && let Ok(parent) = dunce::canonicalize(parent)
    {
        return parent.join(name);
    }
    absolute
}

fn same_path(left: &Path, right: &Path) -> bool {
    let left = absolute_lexical(left)
        .to_string_lossy()
        .to_ascii_lowercase();
    let right = absolute_lexical(right)
        .to_string_lossy()
        .to_ascii_lowercase();
    left == right
}

/// Refuses an output path that is the table's own `<table>.vbs` sidecar, which
/// Visual Pinball would load instead of the embedded script.
fn refuse_table_sidecar(output: &Path, table: &Path) -> std::result::Result<(), RenumberFailure> {
    if same_path(output, &table.with_extension("vbs")) {
        return Err(RenumberFailure::Refused(format!(
            "output {} would be the table's sidecar script and Visual Pinball would load it instead of the embedded script; choose another output path",
            output.display()
        )));
    }
    Ok(())
}

/// One old→new device mapping used by the plan.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Mapping {
    /// Device-map kind: `switch`, `driver` or `lamp`.
    pub kind: String,
    /// Device number used by the current script.
    pub old: u32,
    /// Device number in the device map / target system.
    pub new: u32,
    /// Table object the device is bound to.
    pub object: String,
    /// How the old number was anchored: `explicit`, `handler`,
    /// `object-suffix` or `handler+object-suffix`.
    pub basis: String,
    /// Current script sites rewritten or confirmed through this mapping.
    pub sites: usize,
}

/// One rewritten site in the script.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Change {
    pub line: usize,
    /// Symbol-table kind: switch, pulse, driver, lamp or setlamp.
    pub kind: String,
    /// Device-map kind the symbol kind is renumbered through.
    pub map_kind: String,
    pub old: u32,
    pub new: u32,
    pub pattern: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub: Option<String>,
}

/// The planning report written to stdout/`--json` and returned by the MCP tool.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RenumberReport {
    pub schema_version: u32,
    pub operation: String,
    /// SHA-256 of the table the plan was made against.
    pub table_sha256: String,
    /// The script digest recorded by the map, when the map carries one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub map_script_sha256: Option<String>,
    /// The embedded script that was read.
    pub source_script: ScriptSource,
    /// The fresh script file that was written.
    pub output_script: ScriptSource,
    /// The output file path as requested.
    pub output_file: String,
    /// Old→new device mappings that anchored at least one script site.
    pub mappings: Vec<Mapping>,
    /// Rewritten sites in script order, bounded to 2,000 rows.
    pub changes: Vec<Change>,
    pub changes_truncated: bool,
    pub changed_sites: usize,
    pub unchanged_sites: usize,
    /// Map rows that had no anchor in the current script and were not used.
    pub unused_rows: usize,
    /// C6 per-block structure diff; `symbols` is the C2 symbol delta.
    pub structure: StructureDiff,
    /// C2 device-symbol delta, mirrored from `structure.symbols`.
    pub symbol_delta: Vec<SymbolDelta>,
    /// What was not checked or was ignored, with reasons.
    pub notes: Vec<String>,
    /// Always false: the plan never applies the rewritten script to the table.
    pub applied: bool,
    /// Always false: no runtime execution is attempted.
    pub runtime_tested: bool,
}

/// Symbol kinds are renumbered through one device-map kind. `pulse` uses the
/// switch table, `setlamp` uses the lamp table; GI and event registrations are
/// outside the device map and are left untouched.
fn mapped_kind(symbol_kind: &str) -> Option<&'static str> {
    match symbol_kind {
        "switch" | "pulse" => Some("switch"),
        "driver" => Some("driver"),
        "lamp" | "setlamp" => Some("lamp"),
        _ => None,
    }
}

/// Symbol-table site kinds compatible with one device-map kind.
fn compatible_symbol_kinds(map_kind: &str) -> &'static [&'static str] {
    match map_kind {
        "switch" => &["switch", "pulse"],
        "driver" => &["driver"],
        "lamp" => &["lamp", "setlamp"],
        _ => &[],
    }
}

fn is_compatible_site(site_kind: &str, map_kind: &str) -> bool {
    compatible_symbol_kinds(map_kind).contains(&site_kind)
}

fn trailing_number(object: &str) -> Option<u32> {
    let digits: String = object
        .chars()
        .rev()
        .take_while(|ch| ch.is_ascii_digit())
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    if digits.is_empty() {
        return None;
    }
    digits.parse().ok()
}

fn script_lines(text: &str) -> usize {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .lines()
        .count()
}

fn source(path: &str, text: &str) -> ScriptSource {
    ScriptSource {
        path: path.to_string(),
        sha256: change_plan::sha(text.as_bytes()),
        bytes: text.len(),
        lines: script_lines(text),
    }
}

fn sha256_file(path: &Path) -> std::result::Result<Fingerprint, RenumberFailure> {
    change_plan::fingerprint(path).map_err(|error| execution(format!("{error:#}")))
}

enum AnchorOutcome {
    Unused,
    Mapped { old: u32, basis: String },
}

/// Derives the old number for one map row from its explicit field or from the
/// current script's symbol table anchors.
fn anchor_row(
    row: &MapRow,
    located: &[LocatedSite],
    object_types: &BTreeMap<String, String>,
) -> std::result::Result<AnchorOutcome, RenumberFailure> {
    let compatible: Vec<&LocatedSite> = located
        .iter()
        .filter(|entry| is_compatible_site(&entry.site.kind, &row.kind))
        .collect();
    let used = |number: u32| {
        compatible
            .iter()
            .any(|entry| entry.site.argument == Some(number))
    };
    if let Some(old) = row.old_number {
        if !used(old) {
            return Ok(AnchorOutcome::Unused);
        }
        return Ok(AnchorOutcome::Mapped {
            old,
            basis: "explicit".into(),
        });
    }
    let mut candidates: BTreeSet<u32> = BTreeSet::new();
    let mut by_handler = false;
    let mut by_suffix = false;
    for entry in &compatible {
        let Some(argument) = entry.site.argument else {
            continue;
        };
        if entry
            .site
            .handler
            .as_deref()
            .is_some_and(|handler| handler.eq_ignore_ascii_case(&row.object))
        {
            candidates.insert(argument);
            by_handler = true;
        }
    }
    if let Some(number) = trailing_number(&row.object)
        && used(number)
    {
        // A trailing number is only corroborated when the row's object exists
        // in the table with an acceptable type for this device kind.
        let lower = row.object.to_ascii_lowercase();
        match object_types.get(&lower) {
            Some(object_type)
                if crate::device_map::acceptable_types(&row.kind)
                    .contains(&object_type.as_str()) =>
            {
                candidates.insert(number);
                by_suffix = true;
            }
            Some(object_type) => {
                return Err(RenumberFailure::Refused(format!(
                    "device map row {} {} names object '{}' which is a {}, not an acceptable {} object; set old_number explicitly or fix the object",
                    row.kind, row.number, row.object, object_type, row.kind
                )));
            }
            None => {
                return Err(RenumberFailure::Refused(format!(
                    "device map row {} {} names object '{}' which is not in the table; its trailing number {number} cannot anchor the old number; set old_number explicitly or fix the object",
                    row.kind, row.number, row.object
                )));
            }
        }
    }
    match candidates.len() {
        0 => Ok(AnchorOutcome::Unused),
        1 => {
            let old = *candidates.iter().next().expect("one candidate");
            let basis = match (by_handler, by_suffix) {
                (true, true) => "handler+object-suffix",
                (true, false) => "handler",
                (false, true) => "object-suffix",
                (false, false) => unreachable!(),
            };
            Ok(AnchorOutcome::Mapped {
                old,
                basis: basis.into(),
            })
        }
        _ => Err(RenumberFailure::Refused(format!(
            "ambiguous old number for {} {} ({}) in the device map: the script anchors it to {}; add an explicit old_number to choose one",
            row.kind,
            row.number,
            row.object,
            candidates
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        ))),
    }
}

struct CandidateMapping {
    new: u32,
    object: String,
    basis: String,
}

/// Plans and writes the renumbered script from a bound device map.
///
/// The output file is created only after the mapping, rewrite and structure
/// diff succeed. On any refusal nothing is written and the table is untouched.
pub fn plan(
    table: &Path,
    source_path: &str,
    map: &DeviceMap,
    output: &Path,
    output_label: &str,
) -> std::result::Result<RenumberReport, RenumberFailure> {
    let before = sha256_file(table)?;
    refuse_table_sidecar(output, table)?;
    let (script, warnings) = crate::gamedata_resilience::read_script(table)
        .map_err(|error| execution(format!("Cannot read the embedded script: {error}")))?;
    if script.len() > MAX_SCRIPT {
        return Err(execution("Decoded script exceeds 8 MiB planning limit"));
    }
    let mut notes: Vec<String> = warnings
        .iter()
        .map(vpxtool::gamedata_resilience::warning_line)
        .collect();
    let script_sha = change_plan::sha(script.as_bytes());
    if map.table.sha256 != before.sha256 {
        return Err(RenumberFailure::Refused(format!(
            "map is bound to table {} but the table is {}",
            map.table.sha256, before.sha256
        )));
    }
    match &map.script_sha256 {
        Some(expected) if *expected == script_sha => {}
        Some(expected) => {
            return Err(RenumberFailure::Refused(format!(
                "map is bound to script {expected} but the table script is {script_sha}"
            )));
        }
        None => {
            notes.push("map carries no script_sha256; the script binding was not checked".into())
        }
    }
    let mut seen_rows: BTreeSet<(String, u32)> = BTreeSet::new();
    for row in &map.rows {
        if !matches!(row.kind.as_str(), "switch" | "driver" | "lamp") {
            return Err(RenumberFailure::Refused(format!(
                "device map row kind '{}' is not switch, driver or lamp",
                row.kind
            )));
        }
        if !seen_rows.insert((row.kind.clone(), row.number)) {
            return Err(RenumberFailure::Refused(format!(
                "non-unique target: device map repeats {} {}",
                row.kind, row.number
            )));
        }
    }
    let located = script_symbols::locate(&script, "vpm-compatible")
        .map_err(|error| execution(format!("{error:#}")))?;
    let mut object_types: BTreeMap<String, String> = BTreeMap::new();
    if let Ok(mut file) = vpin::vpx::open(table)
        && let Ok(items) = file.read_gameitems()
    {
        for item in &items {
            object_types.insert(
                item.name().to_ascii_lowercase(),
                item.type_name().to_string(),
            );
        }
    }
    let mut unresolved: Vec<String> = Vec::new();
    for entry in &located {
        if mapped_kind(&entry.site.kind).is_some()
            && (entry.site.unresolved || entry.site.argument.is_none())
        {
            let expression = entry
                .site
                .expression
                .as_deref()
                .unwrap_or("<missing argument>");
            unresolved.push(format!(
                "{} at line {} ({expression})",
                entry.site.kind, entry.site.line
            ));
        }
    }
    if !unresolved.is_empty() {
        let shown = unresolved.len().min(MAX_ISSUES);
        return Err(RenumberFailure::Refused(format!(
            "unresolved script sites cannot be renumbered safely: {}{}",
            unresolved[..shown].join("; "),
            if unresolved.len() > shown {
                format!(" (+{} more)", unresolved.len() - shown)
            } else {
                String::new()
            }
        )));
    }

    let mut mappings: BTreeMap<(String, u32), CandidateMapping> = BTreeMap::new();
    let mut targets: BTreeMap<String, BTreeMap<u32, u32>> = BTreeMap::new();
    let mut unused_rows = 0usize;
    for row in &map.rows {
        let (old, basis) = match anchor_row(row, &located, &object_types)? {
            AnchorOutcome::Unused => {
                unused_rows += 1;
                continue;
            }
            AnchorOutcome::Mapped { old, basis } => (old, basis),
        };
        let key = (row.kind.clone(), old);
        if let Some(existing) = mappings.get(&key) {
            return Err(RenumberFailure::Refused(format!(
                "ambiguous old→new mapping: {} {old} would become both {} and {}",
                row.kind, existing.new, row.number
            )));
        }
        let kind_targets = targets.entry(row.kind.clone()).or_default();
        if let Some(other_old) = kind_targets.insert(row.number, old)
            && other_old != old
        {
            return Err(RenumberFailure::Refused(format!(
                "non-unique target: {} {old} and {} {other_old} both map to {} {}",
                row.kind, row.kind, row.kind, row.number
            )));
        }
        mappings.insert(
            key,
            CandidateMapping {
                new: row.number,
                object: row.object.clone(),
                basis,
            },
        );
    }

    let mut missing: Vec<String> = Vec::new();
    let mut replacements: Vec<((usize, usize), u32, usize)> = Vec::new();
    let mut unchanged_sites = 0usize;
    for (site_index, entry) in located.iter().enumerate() {
        let Some(map_kind) = mapped_kind(&entry.site.kind) else {
            continue;
        };
        let argument = entry
            .site
            .argument
            .ok_or_else(|| execution("resolved site has no integer argument"))?;
        let Some(mapping) = mappings.get(&(map_kind.to_string(), argument)) else {
            missing.push(format!(
                "{} {argument} at line {}",
                entry.site.kind, entry.site.line
            ));
            continue;
        };
        if mapping.new == argument {
            unchanged_sites += 1;
            continue;
        }
        let span = entry.span.ok_or_else(|| {
            execution(format!(
                "site {} {argument} at line {} has no argument byte span",
                entry.site.kind, entry.site.line
            ))
        })?;
        replacements.push((span, mapping.new, site_index));
    }
    if !missing.is_empty() {
        let shown = missing.len().min(MAX_ISSUES);
        return Err(RenumberFailure::Refused(format!(
            "unmapped script sites have no device-map row anchored to their old number: {}{}",
            missing[..shown].join("; "),
            if missing.len() > shown {
                format!(" (+{} more)", missing.len() - shown)
            } else {
                String::new()
            }
        )));
    }
    if replacements.is_empty() {
        return Err(RenumberFailure::Refused(
            "zero changes: the old→new table leaves every script site unchanged".into(),
        ));
    }
    replacements.sort_by_key(|(span, _, _)| span.0);
    for pair in replacements.windows(2) {
        if pair[0].0.1 > pair[1].0.0 {
            return Err(execution("overlapping script argument spans"));
        }
    }
    let mut rewritten = String::with_capacity(script.len());
    let mut cursor = 0usize;
    for (span, new, _) in &replacements {
        if span.0 < cursor || span.1 > script.len() {
            return Err(execution("script argument span escaped the script"));
        }
        rewritten.push_str(&script[cursor..span.0]);
        rewritten.push_str(&new.to_string());
        cursor = span.1;
    }
    rewritten.push_str(&script[cursor..]);
    if rewritten.len() > MAX_SCRIPT {
        return Err(execution("Rewritten script exceeds the 8 MiB limit"));
    }

    // Re-scan the rewritten script: every mapped-kind site must still parse and
    // carry the expected number, so a bad span cannot silently corrupt text.
    let rescanned = script_symbols::locate(&rewritten, "vpm-compatible")
        .map_err(|error| execution(format!("{error:#}")))?;
    let expected: Vec<(String, u32)> = located
        .iter()
        .filter_map(|entry| {
            let map_kind = mapped_kind(&entry.site.kind)?;
            let argument = entry.site.argument?;
            let new = mappings
                .get(&(map_kind.to_string(), argument))
                .map(|mapping| mapping.new)
                .unwrap_or(argument);
            Some((entry.site.kind.clone(), new))
        })
        .collect();
    let actual: Vec<(String, u32)> = rescanned
        .iter()
        .filter(|entry| mapped_kind(&entry.site.kind).is_some())
        .filter_map(|entry| {
            entry
                .site
                .argument
                .map(|argument| (entry.site.kind.clone(), argument))
        })
        .collect();
    if expected != actual {
        return Err(execution(
            "rewritten script did not re-parse to the expected device numbers",
        ));
    }

    let original_source = source(source_path, &script);
    let modified_source = source(output_label, &rewritten);
    let structure = script_structure_diff::diff_texts(
        &original_source,
        &script,
        &modified_source,
        &rewritten,
        None,
    )
    .map_err(|error| execution(format!("{error:#}")))?;
    let symbol_delta = structure.symbols.clone();

    let mapping_rows: Vec<Mapping> = mappings
        .into_iter()
        .map(|((kind, old), candidate)| {
            let sites = located
                .iter()
                .filter(|entry| {
                    mapped_kind(&entry.site.kind) == Some(kind.as_str())
                        && entry.site.argument == Some(old)
                })
                .count();
            Mapping {
                kind,
                old,
                new: candidate.new,
                object: candidate.object,
                basis: candidate.basis,
                sites,
            }
        })
        .collect();
    let changes: Vec<Change> = replacements
        .iter()
        .take(MAX_CHANGES)
        .filter_map(|(_, new, index)| {
            let entry = located.get(*index)?;
            let map_kind = mapped_kind(&entry.site.kind)?;
            Some(Change {
                line: entry.site.line,
                kind: entry.site.kind.clone(),
                map_kind: map_kind.to_string(),
                old: entry.site.argument?,
                new: *new,
                pattern: entry.site.pattern.clone(),
                sub: entry.site.sub.clone(),
            })
        })
        .collect();
    let changed_sites = replacements.len();
    let changes_truncated = changed_sites > changes.len();
    if unused_rows > 0 {
        notes.push(format!(
            "{unused_rows} device-map rows had no anchor in the current script and were not used"
        ));
    }

    if sha256_file(table)? != before {
        return Err(execution("Table changed during renumber planning"));
    }
    if output.exists() {
        return Err(RenumberFailure::Output(format!(
            "{} already exists",
            output.display()
        )));
    }
    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|error| RenumberFailure::Output(format!("{}: {error}", parent.display())))?;
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output)
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                RenumberFailure::Output(format!("{} already exists", output.display()))
            } else {
                RenumberFailure::Output(format!("{}: {error}", output.display()))
            }
        })?;
    if let Err(error) = file
        .write_all(rewritten.as_bytes())
        .and_then(|_| file.sync_all())
    {
        let _ = std::fs::remove_file(output);
        return Err(RenumberFailure::Output(format!(
            "{}: {error}",
            output.display()
        )));
    }

    Ok(RenumberReport {
        schema_version: 1,
        operation: "script_device_renumber_plan".into(),
        table_sha256: before.sha256,
        map_script_sha256: map.script_sha256.clone(),
        source_script: original_source,
        output_script: modified_source,
        output_file: output_label.to_string(),
        mappings: mapping_rows,
        changes,
        changes_truncated,
        changed_sites,
        unchanged_sites,
        unused_rows,
        structure,
        symbol_delta,
        notes,
        applied: false,
        runtime_tested: false,
    })
}

/// Splits a CLI map path into `(root, relative)` like `--device-map` does:
/// `VPX_ASSETS_ROOT` is the root when the path is relative or below it;
/// otherwise the map file's own directory is the root.
fn rooted_assets(
    path: &Path,
) -> std::result::Result<(std::path::PathBuf, String), RenumberFailure> {
    if let Some(root) = std::env::var_os("VPX_ASSETS_ROOT").map(std::path::PathBuf::from) {
        if path.is_relative() {
            return Ok((root, path.to_string_lossy().replace('\\', "/")));
        }
        let canonical = dunce::canonicalize(&root).unwrap_or_else(|_| root.clone());
        for candidate in [canonical.as_path(), root.as_path()] {
            if let Ok(relative) = path.strip_prefix(candidate) {
                return Ok((root.clone(), relative.to_string_lossy().replace('\\', "/")));
            }
        }
    }
    let absolute = dunce::canonicalize(path).map_err(|error| {
        RenumberFailure::InvalidInput(format!("Cannot resolve {}: {error}", path.display()))
    })?;
    let parent = absolute.parent().map(Path::to_path_buf).ok_or_else(|| {
        RenumberFailure::InvalidInput(format!("{} has no directory", absolute.display()))
    })?;
    let name = absolute
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .ok_or_else(|| {
            RenumberFailure::InvalidInput(format!("{} has no file name", absolute.display()))
        })?;
    Ok((parent, name))
}

struct PlanCli {
    table: std::path::PathBuf,
    map: std::path::PathBuf,
    out: std::path::PathBuf,
    json: Option<std::path::PathBuf>,
}

/// Entry point for `--script-renumber plan <vpx>|--table <vpx> --map <file>
/// --out <fresh script> [--json <fresh report>]`.
pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    let mode = match args.first().and_then(|value| value.to_str()) {
        Some("plan") => "plan",
        _ => {
            eprintln!(
                "VPX_SCRIPT_RENUMBER_INVALID_INPUT: first argument must be `plan` (this command never applies)"
            );
            return 2;
        }
    };
    let rest: Vec<std::ffi::OsString> = args.into_iter().skip(1).collect();
    debug_assert_eq!(mode, "plan");
    let options = match parse_plan(rest) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_SCRIPT_RENUMBER_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let table = match dunce::canonicalize(&options.table) {
        Ok(path) => path,
        Err(error) => {
            eprintln!(
                "VPX_SCRIPT_RENUMBER_INVALID_INPUT: Cannot resolve {}: {error}",
                options.table.display()
            );
            return 2;
        }
    };
    if options.out.exists() {
        eprintln!(
            "VPX_SCRIPT_RENUMBER_OUTPUT_ERROR: {} already exists",
            options.out.display()
        );
        return 4;
    }
    if let Some(json) = &options.json {
        if same_path(&options.out, json) {
            eprintln!(
                "VPX_SCRIPT_RENUMBER_INVALID_INPUT: --out and --json must name different fresh files"
            );
            return 2;
        }
        if json.exists() {
            eprintln!(
                "VPX_SCRIPT_RENUMBER_OUTPUT_ERROR: {} already exists",
                json.display()
            );
            return 4;
        }
    }
    let outcome = (|| -> std::result::Result<RenumberReport, RenumberFailure> {
        let (root, relative) = rooted_assets(&options.map)?;
        let map = crate::device_map::read_map(&root, &relative)
            .map_err(|error| RenumberFailure::InvalidInput(format!("{error:#}")))?;
        let label = options.out.to_string_lossy().into_owned();
        plan(
            &table,
            &options.table.to_string_lossy(),
            &map,
            &options.out,
            &label,
        )
    })();
    let report = match outcome {
        Ok(report) => report,
        Err(RenumberFailure::InvalidInput(message)) => {
            eprintln!("VPX_SCRIPT_RENUMBER_INVALID_INPUT: {message}");
            return 2;
        }
        Err(RenumberFailure::Refused(message)) => {
            eprintln!("VPX_SCRIPT_RENUMBER_REFUSED: {message}");
            return 3;
        }
        Err(RenumberFailure::Execution(message)) => {
            eprintln!("VPX_SCRIPT_RENUMBER_EXECUTION_ERROR: {message}");
            return 4;
        }
        Err(RenumberFailure::Output(message)) => {
            eprintln!("VPX_SCRIPT_RENUMBER_OUTPUT_ERROR: {message}");
            return 4;
        }
    };
    let text = match serde_json::to_string_pretty(&report) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("VPX_SCRIPT_RENUMBER_OUTPUT_ERROR: {error}");
            return 4;
        }
    };
    if let Some(path) = &options.json {
        if let Err(error) = write_fresh(path, &format!("{text}\n")) {
            let _ = std::fs::remove_file(&options.out);
            eprintln!("VPX_SCRIPT_RENUMBER_OUTPUT_ERROR: {error}");
            return 4;
        }
    }
    println!("{text}");
    0
}

fn write_fresh(path: &Path, text: &str) -> std::result::Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    file.write_all(text.as_bytes())
        .map_err(|error| format!("{}: {error}", path.display()))
}

fn parse_plan(args: Vec<std::ffi::OsString>) -> std::result::Result<PlanCli, String> {
    let mut args = args.into_iter();
    let mut table: Option<std::path::PathBuf> = None;
    let mut map: Option<std::path::PathBuf> = None;
    let mut out: Option<std::path::PathBuf> = None;
    let mut json = None;
    while let Some(value) = args.next() {
        let text = value
            .into_string()
            .map_err(|_| "arguments must be Unicode".to_string())?;
        let mut next = |name: &str| -> std::result::Result<String, String> {
            args.next()
                .and_then(|value| value.into_string().ok())
                .ok_or_else(|| format!("{name} requires a value"))
        };
        match text.as_str() {
            "--table" => {
                table = Some(std::path::PathBuf::from(next("--table")?));
            }
            "--map" => {
                if map
                    .replace(std::path::PathBuf::from(next("--map")?))
                    .is_some()
                {
                    return Err("--map may be supplied once".into());
                }
            }
            "--out" | "--script-file" => {
                if out
                    .replace(std::path::PathBuf::from(next(&text)?))
                    .is_some()
                {
                    return Err("--out may be supplied once".into());
                }
            }
            "--json" => {
                if json
                    .replace(std::path::PathBuf::from(next("--json")?))
                    .is_some()
                {
                    return Err("--json may be supplied once".into());
                }
            }
            other if !other.starts_with("--") => {
                if table.replace(std::path::PathBuf::from(other)).is_some() {
                    return Err("exactly one table path is accepted".into());
                }
            }
            other => return Err(format!("unknown option {other}")),
        }
    }
    Ok(PlanCli {
        table: table.ok_or_else(|| "a table path or --table is required".to_string())?,
        map: map.ok_or_else(|| "--map is required".to_string())?,
        out: out.ok_or_else(|| "--out (fresh script file) is required".to_string())?,
        json,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device_map::{DeviceMap, TableRef};

    const ORIGINAL: &str = "Option Explicit\r\nConst cGameName = \"acd_170h\"\r\n\
Sub Init()\r\n  Set Controller = CreateObject(\"VPinMAME.Controller\")\r\n\
  Controller.Switch(21) = True\r\n  PulseSw 22\r\n\
  SolCallback(19) = \"SolLFlipper\"\r\n  Lampz.MassAssign(41) = \"l41\"\r\n\
  SetLamp 41, 1\r\n  Controller.GI(1) = True\r\nEnd Sub\r\n\
Sub SolLFlipper(Enabled)\r\n  If Enabled Then PulseSw 22 Else PulseSw 22\r\nEnd Sub\r\n";

    fn fixture_table(script: &str) -> anyhow::Result<std::path::PathBuf> {
        let dir = tempfile::tempdir()?;
        let path = dir.keep().join("Renumber.vpx");
        vpin::vpx::new_minimal_vpx(&path)?;
        let mut table = vpin::vpx::read(&path)?;
        table.set_script(script.to_string());
        for name in ["Sw21", "Sw22"] {
            let mut trigger = vpin::vpx::gameitem::trigger::Trigger::default();
            trigger.name = name.to_string();
            table.add_game_item(vpin::vpx::gameitem::GameItemEnum::Trigger(trigger));
        }
        for name in ["l41", "CoinLamp", "OtherLamp"] {
            let mut light = vpin::vpx::gameitem::light::Light::default();
            light.name = name.to_string();
            table.add_game_item(vpin::vpx::gameitem::GameItemEnum::Light(light));
        }
        vpin::vpx::write(&path, &table)?;
        Ok(path)
    }

    fn map_for(table: &Path, script: &str, rows: Vec<MapRow>) -> anyhow::Result<DeviceMap> {
        Ok(DeviceMap {
            schema_version: 1,
            table: TableRef {
                path: "Renumber.vpx".into(),
                sha256: sha256_file(table)?.sha256,
            },
            script_sha256: Some(change_plan::sha(script.as_bytes())),
            controller: None,
            inventory_sha256: None,
            system: Some("spike3".into()),
            rom: Some("acdr_087h".into()),
            transform: None,
            rows,
            accepted_by: String::new(),
            generated_by: "test".into(),
        })
    }

    fn row(kind: &str, number: u32, old_number: Option<u32>, object: &str) -> MapRow {
        MapRow {
            kind: kind.into(),
            number,
            old_number,
            manual: None,
            name: None,
            object: object.into(),
            object_type: None,
            match_basis: "explicit".into(),
            confidence: Some("high".into()),
            distance_units: None,
            note: String::new(),
        }
    }

    fn rows() -> Vec<MapRow> {
        vec![
            row("switch", 9, None, "Sw21"),
            row("switch", 8, None, "Sw22"),
            row("driver", 3, Some(19), "LeftFlipper"),
            row("lamp", 7, None, "l41"),
        ]
    }

    #[test]
    fn renumbers_through_map_and_symbol_anchors_and_writes_a_fresh_script() -> anyhow::Result<()> {
        let table = fixture_table(ORIGINAL)?;
        let table_before = std::fs::read(&table)?;
        let map = map_for(&table, ORIGINAL, rows())?;
        let out_dir = tempfile::tempdir()?;
        let out = out_dir.path().join("renumbered.vbs");
        let report = plan(&table, "Renumber.vpx", &map, &out, "renumbered.vbs")
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        assert!(!report.applied && !report.runtime_tested);
        assert_eq!(report.changed_sites, 7, "{report:?}");
        // switch 21 -> 9, switch 22 -> 8 (PulseSw x3), driver 19 -> 3, lamp 41 -> 7 (x2)
        assert_eq!(report.changes.len(), 7, "{:?}", report.changes);
        let written = std::fs::read_to_string(&out)?;
        assert!(written.contains("Controller.Switch(9) = True"), "{written}");
        assert!(written.contains("PulseSw 8"), "{written}");
        assert!(
            written.contains("SolCallback(3) = \"SolLFlipper\""),
            "{written}"
        );
        assert!(
            written.contains("Lampz.MassAssign(7) = \"l41\""),
            "{written}"
        );
        assert!(written.contains("SetLamp 7, 1"), "{written}");
        // GI is outside the map and stays untouched.
        assert!(written.contains("Controller.GI(1) = True"), "{written}");
        // Every line break and non-argument byte is preserved.
        assert_eq!(
            written.matches("\r\n").count(),
            ORIGINAL.matches("\r\n").count()
        );
        assert_eq!(
            std::fs::read(&table)?,
            table_before,
            "the table is untouched"
        );
        let switch_delta = report
            .symbol_delta
            .iter()
            .find(|delta| delta.kind == "switch")
            .expect("switch delta");
        assert_eq!(switch_delta.added, vec![9]);
        assert_eq!(switch_delta.removed, vec![21]);
        let switch_mapping = report
            .mappings
            .iter()
            .find(|mapping| mapping.kind == "switch" && mapping.old == 21)
            .expect("switch mapping");
        assert_eq!(switch_mapping.new, 9);
        assert_eq!(switch_mapping.basis, "object-suffix");
        // The output file is no-clobber.
        let again = plan(&table, "Renumber.vpx", &map, &out, "renumbered.vbs")
            .expect_err("existing output must be refused");
        assert!(matches!(again, RenumberFailure::Output(_)), "{again:?}");
        Ok(())
    }

    #[test]
    fn handler_anchor_matches_the_registered_lamp_name() -> anyhow::Result<()> {
        // The object name has no digits; only the registered handler literal
        // "CoinLamp" anchors the old lamp number.
        let script = ORIGINAL.replace("\"l41\"", "\"CoinLamp\"");
        let table = fixture_table(&script)?;
        let map = map_for(
            &table,
            &script,
            vec![
                row("switch", 9, None, "Sw21"),
                row("switch", 8, None, "Sw22"),
                row("driver", 3, Some(19), "LeftFlipper"),
                row("lamp", 7, None, "CoinLamp"),
            ],
        )?;
        let out_dir = tempfile::tempdir()?;
        let out = out_dir.path().join("handler.vbs");
        let report = plan(&table, "Renumber.vpx", &map, &out, "handler.vbs")
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        let lamp = report
            .mappings
            .iter()
            .find(|mapping| mapping.kind == "lamp")
            .expect("lamp mapping");
        assert_eq!(lamp.basis, "handler");
        assert_eq!(lamp.old, 41);
        assert_eq!(lamp.new, 7);
        Ok(())
    }

    #[test]
    fn refusal_cases_write_nothing() -> anyhow::Result<()> {
        let table = fixture_table(ORIGINAL)?;
        let out_dir = tempfile::tempdir()?;
        let out = out_dir.path().join("refused.vbs");

        // Unresolved expression site.
        let script = ORIGINAL.replace("PulseSw 22", "PulseSw sw");
        let unresolved_table = fixture_table(&script)?;
        let mut map = map_for(&unresolved_table, &script, rows())?;
        map.table.sha256 = sha256_file(&unresolved_table)?.sha256;
        let error = plan(&unresolved_table, "Renumber.vpx", &map, &out, "refused.vbs")
            .expect_err("unresolved site must be refused");
        assert!(matches!(error, RenumberFailure::Refused(_)), "{error:?}");
        assert!(error.to_string().contains("unresolved script site"));
        assert!(!out.exists());

        // Missing mapping for a site (switch 21 has no anchor).
        let map = map_for(&table, ORIGINAL, vec![row("switch", 9, None, "Missing")])?;
        let error = plan(&table, "Renumber.vpx", &map, &out, "refused.vbs")
            .expect_err("unmapped site must be refused");
        assert!(matches!(error, RenumberFailure::Refused(_)), "{error:?}");
        assert!(
            error.to_string().contains("unmapped script site"),
            "{error}"
        );
        assert!(!out.exists());

        // Ambiguous old number: two rows anchor the same old switch.
        let map = map_for(
            &table,
            ORIGINAL,
            vec![
                row("switch", 9, Some(21), "Sw21"),
                row("switch", 10, Some(21), "Sw21"),
            ],
        )?;
        let error = plan(&table, "Renumber.vpx", &map, &out, "refused.vbs")
            .expect_err("ambiguous old target must be refused");
        assert!(matches!(error, RenumberFailure::Refused(_)), "{error:?}");
        assert!(error.to_string().contains("ambiguous old"), "{error}");
        assert!(!out.exists());

        // Ambiguous object anchor: handler and suffix disagree.
        let script = ORIGINAL.replace(
            "Lampz.MassAssign(41) = \"l41\"",
            "Lampz.MassAssign(42) = \"l42\"",
        );
        let ambiguous_table = fixture_table(&script)?;
        let mut map = map_for(&ambiguous_table, &script, rows())?;
        map.table.sha256 = sha256_file(&ambiguous_table)?.sha256;
        let error = plan(&ambiguous_table, "Renumber.vpx", &map, &out, "refused.vbs")
            .expect_err("conflicting anchors must be refused");
        assert!(matches!(error, RenumberFailure::Refused(_)), "{error:?}");
        assert!(!out.exists());

        // Zero changes: every old number already equals its target.
        let identity = vec![
            row("switch", 21, Some(21), "Sw21"),
            row("switch", 22, Some(22), "Sw22"),
            row("driver", 19, Some(19), "LeftFlipper"),
            row("lamp", 41, Some(41), "l41"),
        ];
        let map = map_for(&table, ORIGINAL, identity)?;
        let error = plan(&table, "Renumber.vpx", &map, &out, "refused.vbs")
            .expect_err("zero changes must be refused");
        assert!(matches!(error, RenumberFailure::Refused(_)), "{error:?}");
        assert!(error.to_string().contains("zero changes"), "{error}");
        assert!(!out.exists());

        // Duplicate map row (non-unique target).
        let duplicate = vec![
            row("switch", 9, None, "Sw21"),
            row("switch", 9, None, "Sw21"),
            row("switch", 8, None, "Sw22"),
            row("driver", 3, Some(19), "LeftFlipper"),
            row("lamp", 7, None, "l41"),
        ];
        let map = map_for(&table, ORIGINAL, duplicate)?;
        let error = plan(&table, "Renumber.vpx", &map, &out, "refused.vbs")
            .expect_err("duplicate target must be refused");
        assert!(matches!(error, RenumberFailure::Refused(_)), "{error:?}");
        assert!(error.to_string().contains("non-unique target"), "{error}");
        assert!(!out.exists());
        Ok(())
    }

    #[test]
    fn conflicting_handler_and_object_suffix_anchor_is_refused() -> anyhow::Result<()> {
        let script = "Option Explicit\r\nSub Init()\r\n\
  Lampz.MassAssign(41) = \"OtherLamp\"\r\n\
  Lampz.MassAssign(42) = \"l41\"\r\nEnd Sub\r\n";
        let table = fixture_table(script)?;
        let map = map_for(&table, script, vec![row("lamp", 7, None, "l41")])?;
        let out_dir = tempfile::tempdir()?;
        let out = out_dir.path().join("ambiguous.vbs");
        let error = plan(&table, "Renumber.vpx", &map, &out, "ambiguous.vbs")
            .expect_err("conflicting anchors must be refused");
        assert!(matches!(error, RenumberFailure::Refused(_)), "{error:?}");
        assert!(
            error.to_string().contains("ambiguous old number"),
            "{error}"
        );
        assert!(!out.exists());
        Ok(())
    }

    #[test]
    fn stale_table_and_script_bindings_are_refused() -> anyhow::Result<()> {
        let table = fixture_table(ORIGINAL)?;
        let out_dir = tempfile::tempdir()?;
        let out = out_dir.path().join("stale.vbs");
        let mut map = map_for(&table, ORIGINAL, rows())?;
        map.table.sha256 = "0".repeat(64);
        let error = plan(&table, "Renumber.vpx", &map, &out, "stale.vbs")
            .expect_err("stale table must be refused");
        assert!(
            matches!(error, RenumberFailure::Refused(_))
                && error.to_string().contains("bound to table"),
            "{error:?}"
        );
        map.table.sha256 = sha256_file(&table)?.sha256;
        map.script_sha256 = Some("1".repeat(64));
        let error = plan(&table, "Renumber.vpx", &map, &out, "stale.vbs")
            .expect_err("stale script must be refused");
        assert!(
            matches!(error, RenumberFailure::Refused(_))
                && error.to_string().contains("bound to script"),
            "{error:?}"
        );
        // A map without a script digest is accepted and says so.
        map.script_sha256 = None;
        let report = plan(&table, "Renumber.vpx", &map, &out, "stale.vbs")
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        assert!(
            report
                .notes
                .iter()
                .any(|note| note.contains("no script_sha256"))
        );
        Ok(())
    }
}
