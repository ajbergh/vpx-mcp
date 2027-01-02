//! Bounded object-level schema-plus-semantics validation for extracted VPX
//! project trees (the `extract` / `assemble` directory layout).
//!
//! The validator never launches VPX and never writes into the validated tree.
//! It parses the extracted JSON structurally with `serde_json` so malformed
//! generated objects are caught before `assemble` turns them into a `.vpx`.
//! Every count and finding list is bounded; the report is deterministic for a
//! given tree.
use anyhow::{Context, Result, bail};
use regex::Regex;
use schemars::JsonSchema;
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, OpenOptions},
    io::Write,
    path::{Component, Path, PathBuf},
};
use walkdir::WalkDir;

pub const SCHEMA_VERSION: u32 = 1;

/// Upper bounds that keep validation cheap on hostile or accidental trees.
const MAX_ENTRIES: usize = 10_000;
const MAX_TREE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_JSON_BYTES: u64 = 16 * 1024 * 1024;
const MAX_SCANNED_JSON_BYTES: u64 = 64 * 1024 * 1024;
const MAX_SCRIPT_BYTES: usize = 8 * 1024 * 1024;
const MAX_FINDINGS: usize = 200;
const MAX_TEXT_CHARS: usize = 240;

const ITEM_TYPES: &[&str] = &[
    "Wall",
    "Flipper",
    "Timer",
    "Plunger",
    "TextBox",
    "Bumper",
    "Trigger",
    "Light",
    "Kicker",
    "Decal",
    "Gate",
    "Spinner",
    "Ramp",
    "Reel",
    "LightSequencer",
    "Primitive",
    "Flasher",
    "Rubber",
    "HitTarget",
    "Ball",
    "PartGroup",
];

const RULE_SCHEMA: &str = "schema.structure";
const RULE_NAMES: &str = "names";
const RULE_GEOMETRY_POINTS: &str = "geometry.points";
const RULE_GEOMETRY_FINITE: &str = "geometry.finite";
const RULE_TIMER_FIELDS: &str = "timer.fields";
const RULE_KICKER_FIELDS: &str = "kicker.fields";
const RULE_REFERENCES_IMAGES: &str = "references.images";
const RULE_REFERENCES_MATERIALS: &str = "references.materials";
const RULE_REFERENCES_SURFACES: &str = "references.surfaces";
const RULE_COLLECTIONS: &str = "collections.items";
const RULE_SCRIPT_HANDLERS: &str = "script.handlers";
const RULE_TREE_PATHS: &str = "tree.path-safety";
const RULE_TREE_BOUNDS: &str = "tree.bounds";

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Finding {
    pub severity: String,
    pub code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub object: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<usize>,
    pub message: String,
    pub fix: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Counts {
    pub files_scanned: usize,
    pub game_items: usize,
    pub walls: usize,
    pub lights: usize,
    pub triggers: usize,
    pub ramps: usize,
    pub rubbers: usize,
    pub flashers: usize,
    pub kickers: usize,
    pub timers: usize,
    pub findings: usize,
    pub findings_truncated: usize,
}

impl Default for Counts {
    fn default() -> Self {
        Self {
            files_scanned: 0,
            game_items: 0,
            walls: 0,
            lights: 0,
            triggers: 0,
            ramps: 0,
            rubbers: 0,
            flashers: 0,
            kickers: 0,
            timers: 0,
            findings: 0,
            findings_truncated: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct NotRun {
    pub rule: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Report {
    pub schema_version: u32,
    pub status: &'static str,
    pub counts: Counts,
    pub findings: Vec<Finding>,
    pub rules_run: Vec<String>,
    pub rules_not_run: Vec<NotRun>,
    pub notes: Vec<String>,
    pub runtime_tested: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<BaselineSummary>,
}

/// Baseline comparison summary for geometry/validation findings.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct BaselineSummary {
    pub baseline_findings: usize,
    pub new_findings: usize,
    pub existing_findings: usize,
    pub resolved_findings: usize,
    pub new_only: bool,
}

/// Optional finding filters shared by `--assemble-validate` and
/// `assemble --dry-run`.
#[derive(Debug, Clone, Default)]
pub struct FilterOptions {
    pub baseline: Option<PathBuf>,
    pub new_only: bool,
    pub severity: Vec<(String, String)>,
    pub limit: Option<usize>,
}

/// Opt-in validation checks beyond the default bounded report.
#[derive(Debug, Clone, Copy, Default)]
pub struct ValidateOptions {
    /// Enable the advisory `kicker.aim-blocked` geometry heuristic.
    pub kicker_aim: bool,
}
fn finding_key(code: &str, file: Option<&str>, object: Option<&str>, message: &str) -> String {
    format!(
        "{code}|{}|{}|{message}",
        file.unwrap_or(""),
        object.unwrap_or("")
    )
}

fn baseline_keys(bytes: &[u8]) -> Result<BTreeSet<String>> {
    let value: serde_json::Value =
        serde_json::from_slice(bytes).context("baseline is not valid JSON")?;
    let findings = value
        .get("findings")
        .and_then(serde_json::Value::as_array)
        .or_else(|| {
            value
                .get("validation")
                .and_then(|v| v.get("findings"))
                .and_then(serde_json::Value::as_array)
        })
        .or_else(|| value.as_array())
        .ok_or_else(|| {
            anyhow::anyhow!("baseline must be a report with 'findings' or a findings array")
        })?;
    let mut keys = BTreeSet::new();
    for finding in findings {
        let code = finding.get("code").and_then(serde_json::Value::as_str);
        let message = finding.get("message").and_then(serde_json::Value::as_str);
        if let (Some(code), Some(message)) = (code, message) {
            let file = finding.get("file").and_then(serde_json::Value::as_str);
            let object = finding.get("object").and_then(serde_json::Value::as_str);
            keys.insert(finding_key(code, file, object, message));
        } else if let Some(rule) = finding.get("rule").and_then(serde_json::Value::as_str) {
            let severity = finding
                .get("severity")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let line = finding
                .get("line")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            let column = finding
                .get("column")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            keys.insert(format!("{rule}|{severity}|{line}|{column}"));
        }
    }
    Ok(keys)
}

fn severity_rank(severity: &str) -> Result<()> {
    match severity {
        "error" | "warning" | "info" | "off" => Ok(()),
        other => bail!("severity override must be error, warning, info or off; not {other}"),
    }
}

/// Applies baseline, severity overrides and `--new-only` to a validation report.
pub fn apply_filters(report: &mut Report, options: &FilterOptions) -> Result<()> {
    let baseline = match &options.baseline {
        Some(path) => {
            let bytes = fs::read(path)
                .with_context(|| format!("Cannot read baseline {}", path.display()))?;
            if bytes.len() > 8 * 1024 * 1024 {
                bail!("baseline exceeds the 8 MiB limit");
            }
            Some(baseline_keys(&bytes)?)
        }
        None => None,
    };
    if options.new_only && baseline.is_none() {
        bail!("--new-only requires --baseline <file>");
    }
    let mut overrides = BTreeMap::new();
    for (code, severity) in &options.severity {
        severity_rank(severity)?;
        overrides.insert(code.as_str(), severity.as_str());
    }
    let mut kept = Vec::new();
    let mut new_findings = 0usize;
    let mut existing_findings = 0usize;
    let mut present_keys = BTreeSet::new();
    for mut finding in report.findings.drain(..) {
        if let Some(severity) = overrides.get(finding.code.as_str()) {
            if *severity == "off" {
                continue;
            }
            finding.severity = (*severity).to_string();
        }
        let key = finding_key(
            &finding.code,
            finding.file.as_deref(),
            finding.object.as_deref(),
            &finding.message,
        );
        present_keys.insert(key.clone());
        if let Some(keys) = &baseline {
            if keys.contains(&key) {
                existing_findings += 1;
                if options.new_only {
                    continue;
                }
            } else {
                new_findings += 1;
            }
        }
        kept.push(finding);
    }
    let resolved_findings = baseline
        .as_ref()
        .map(|keys| {
            keys.iter()
                .filter(|key| !present_keys.contains(*key))
                .count()
        })
        .unwrap_or(0);
    let baseline_total = baseline.as_ref().map(BTreeSet::len).unwrap_or(0);
    report.counts.findings = kept.len() + report.counts.findings_truncated;
    report.findings = kept;
    report.status = if report.counts.findings == 0 {
        "clean"
    } else {
        "findings"
    };
    report.baseline = baseline.map(|_| BaselineSummary {
        baseline_findings: baseline_total,
        new_findings,
        existing_findings,
        resolved_findings,
        new_only: options.new_only,
    });
    Ok(())
}

fn report_has_new_finding(report: &Report) -> bool {
    match &report.baseline {
        Some(baseline) => baseline.new_findings > 0,
        None => report.counts.findings > 0,
    }
}

#[derive(Default)]
struct ImageCatalog {
    names: BTreeSet<String>,
    present: bool,
}

#[derive(Default)]
struct Catalog {
    images: ImageCatalog,
    materials: Option<BTreeSet<String>>,
    collections: BTreeSet<String>,
    collection_items: Vec<(String, Vec<String>)>,
}

struct LoadedItem {
    file: String,
    kind: String,
    payload: serde_json::Value,
}

struct Validator {
    root: PathBuf,
    findings: Vec<Finding>,
    findings_truncated: usize,
    rules_run: BTreeSet<String>,
    rules_not_run: BTreeMap<String, String>,
    notes: Vec<String>,
    counts: Counts,
    scanned_json_bytes: u64,
}

fn bound_text(text: &str, max: usize) -> String {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    if end == text.len() {
        text.to_owned()
    } else {
        format!("{}...", &text[..end])
    }
}

fn is_known_item_type(kind: &str) -> bool {
    ITEM_TYPES.contains(&kind) || kind.starts_with("Generic_")
}

fn is_vb_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

fn image_fields(kind: &str) -> &'static [&'static str] {
    match kind {
        "Wall" => &["image", "side_image"],
        "Ball" => &["image", "image_decal"],
        "Decal" => &["image"],
        "Flasher" => &["image_a", "image_b", "light_map"],
        "Flipper" => &["image"],
        "HitTarget" => &["image"],
        "Light" => &["image"],
        "Plunger" => &["image"],
        "Primitive" => &["image", "normal_map", "light_map"],
        "Ramp" => &["image"],
        "Reel" => &["image"],
        "Rubber" => &["image"],
        "Spinner" => &["image"],
        _ => &[],
    }
}

fn material_fields(kind: &str) -> &'static [&'static str] {
    match kind {
        "Bumper" => &[
            "cap_material",
            "base_material",
            "ring_material",
            "socket_material",
        ],
        "Decal" => &["material"],
        "Flipper" => &["material", "rubber_material"],
        "Gate" => &["material"],
        "HitTarget" => &["material", "physics_material"],
        "Kicker" => &["material"],
        "Plunger" => &["material"],
        "Primitive" => &["material", "physics_material"],
        "Ramp" => &["material", "physics_material"],
        "Rubber" => &["material", "physics_material"],
        "Spinner" => &["material"],
        "Trigger" => &["material"],
        "Wall" => &[
            "top_material",
            "side_material",
            "slingshot_material",
            "physics_material",
        ],
        _ => &[],
    }
}

fn has_safe_child_name(name: &str) -> bool {
    if name.is_empty() || name.contains('/') || name.contains('\\') {
        return false;
    }
    let mut components = Path::new(name).components();
    matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none()
}

enum SplitError {
    UnknownType(String),
    InvalidShape(String),
}

fn split_item(
    value: serde_json::Value,
) -> std::result::Result<(String, serde_json::Value), SplitError> {
    let serde_json::Value::Object(mut map) = value else {
        return Err(SplitError::InvalidShape(
            "item JSON must be an object".to_string(),
        ));
    };
    if map.len() == 1 {
        let key = map
            .keys()
            .next()
            .cloned()
            .expect("map has one key after len check");
        let payload = map.remove(&key).expect("key exists");
        if !is_known_item_type(&key) {
            return Err(SplitError::UnknownType(key));
        }
        if !payload.is_object() {
            return Err(SplitError::InvalidShape(format!(
                "{key} payload must be an object"
            )));
        }
        return Ok((key, payload));
    }
    if let Some(serde_json::Value::String(kind)) = map.get("type").cloned() {
        if is_known_item_type(&kind) {
            map.remove("type");
            return Ok((kind, serde_json::Value::Object(map)));
        }
        return Err(SplitError::UnknownType(kind));
    }
    Err(SplitError::InvalidShape(format!(
        "expected a single game-item type key, found {} keys",
        map.len()
    )))
}

enum NumberRead {
    Missing,
    Finite(f64),
    NonFinite,
    WrongType,
}

fn read_number(value: Option<&serde_json::Value>) -> NumberRead {
    match value {
        None | Some(serde_json::Value::Null) => NumberRead::Missing,
        Some(serde_json::Value::Number(number)) => match number.as_f64() {
            Some(number) if number.is_finite() => NumberRead::Finite(number),
            _ => NumberRead::NonFinite,
        },
        Some(serde_json::Value::String(text)) => {
            let lower = text.to_ascii_lowercase();
            if lower == "inf" || lower == "-inf" || lower.starts_with("nan") {
                NumberRead::NonFinite
            } else {
                NumberRead::WrongType
            }
        }
        Some(_) => NumberRead::WrongType,
    }
}

struct ValidPoint {
    x: f64,
    y: f64,
    slingshot: bool,
}

impl Validator {
    fn new(root: PathBuf) -> Self {
        Self {
            root,
            findings: Vec::new(),
            findings_truncated: 0,
            rules_run: BTreeSet::new(),
            rules_not_run: BTreeMap::new(),
            notes: Vec::new(),
            counts: Counts::default(),
            scanned_json_bytes: 0,
        }
    }

    fn finding(
        &mut self,
        severity: &str,
        code: &str,
        file: Option<&str>,
        object: Option<&str>,
        message: String,
        fix: &str,
    ) {
        self.finding_at(severity, code, file, object, None, None, message, fix);
    }

    #[allow(clippy::too_many_arguments)]
    fn finding_at(
        &mut self,
        severity: &str,
        code: &str,
        file: Option<&str>,
        object: Option<&str>,
        line: Option<usize>,
        column: Option<usize>,
        message: String,
        fix: &str,
    ) {
        if self.findings.len() >= MAX_FINDINGS {
            self.findings_truncated += 1;
            return;
        }
        self.findings.push(Finding {
            severity: severity.to_string(),
            code: code.to_string(),
            file: file.map(|value| bound_text(value, 240)),
            object: object.map(|value| bound_text(value, 120)),
            line,
            column,
            message: bound_text(&message, MAX_TEXT_CHARS),
            fix: bound_text(fix, MAX_TEXT_CHARS),
        });
    }

    fn push_geometry_finding(&mut self, finding: crate::geometry_preflight::Finding) {
        let message = if finding.related_objects.is_empty() {
            finding.message
        } else {
            format!(
                "{} (related: {})",
                finding.message,
                finding.related_objects.join(", ")
            )
        };
        self.finding(
            &finding.severity,
            &finding.code,
            finding.file.as_deref(),
            finding.object.as_deref(),
            message,
            &finding.fix,
        );
    }

    fn run_rule(&mut self, rule: &str) {
        self.rules_run.insert(rule.to_string());
        self.rules_not_run.remove(rule);
    }

    fn skip_rule(&mut self, rule: &str, reason: &str) {
        if !self.rules_run.contains(rule) {
            self.rules_not_run
                .entry(rule.to_string())
                .or_insert_with(|| reason.to_string());
        }
    }

    fn note(&mut self, note: &str) {
        if !self.notes.iter().any(|existing| existing == note) {
            self.notes.push(note.to_string());
        }
    }

    fn present_file(&self, rel: &str) -> bool {
        fs::symlink_metadata(self.root.join(rel))
            .map(|metadata| metadata.file_type().is_file())
            .unwrap_or(false)
    }

    fn load_json(&mut self, rel: &str) -> Result<Option<serde_json::Value>> {
        let path = self.root.join(rel);
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(error).with_context(|| format!("Cannot inspect {rel}"));
            }
        };
        if metadata.file_type().is_symlink() {
            self.finding(
                "error",
                "tree.path-unsafe",
                Some(rel),
                None,
                format!("{rel} is a symbolic link; extracted trees must not contain them"),
                "Replace the link with the real extracted file.",
            );
            return Ok(None);
        }
        if !metadata.is_file() {
            self.finding(
                "error",
                "schema.invalid-shape",
                Some(rel),
                None,
                format!("{rel} is not a regular file"),
                "Regenerate the extracted tree.",
            );
            return Ok(None);
        }
        if metadata.len() > MAX_JSON_BYTES {
            self.finding(
                "error",
                "tree.file-too-large",
                Some(rel),
                None,
                format!(
                    "{rel} is {} bytes, above the {MAX_JSON_BYTES}-byte JSON limit",
                    metadata.len()
                ),
                "Inspect or split the generated object before assembling.",
            );
            return Ok(None);
        }
        if self.scanned_json_bytes.saturating_add(metadata.len()) > MAX_SCANNED_JSON_BYTES {
            self.finding(
                "error",
                "tree.too-large",
                Some(rel),
                None,
                format!(
                    "validation would read more than the {MAX_SCANNED_JSON_BYTES}-byte JSON budget"
                ),
                "Validate a smaller extracted tree or split the project.",
            );
            return Ok(None);
        }
        self.scanned_json_bytes += metadata.len();
        let bytes = fs::read(&path).with_context(|| format!("Cannot read {rel}"))?;
        match serde_json::from_slice::<serde_json::Value>(&bytes) {
            Ok(value) => Ok(Some(value)),
            Err(error) => {
                self.finding(
                    "error",
                    "schema.invalid-json",
                    Some(rel),
                    None,
                    format!(
                        "{rel} is not valid JSON: {}",
                        bound_text(&error.to_string(), 160)
                    ),
                    "Fix the JSON syntax or regenerate the extracted tree.",
                );
                Ok(None)
            }
        }
    }

    fn check_tree_bounds(&mut self) -> Result<()> {
        let mut entries = 0usize;
        let mut files = 0usize;
        let mut bytes = 0u64;
        let mut too_many = false;
        for entry in WalkDir::new(&self.root)
            .follow_links(false)
            .into_iter()
            .take(MAX_ENTRIES + 1)
        {
            let entry = entry.context("Cannot walk extracted tree")?;
            entries += 1;
            if entries > MAX_ENTRIES {
                too_many = true;
                break;
            }
            let metadata =
                fs::symlink_metadata(entry.path()).context("Cannot inspect extracted entry")?;
            if metadata.file_type().is_symlink() {
                let rel = entry
                    .path()
                    .strip_prefix(&self.root)
                    .map(|path| path.to_string_lossy().into_owned())
                    .unwrap_or_else(|_| entry.path().to_string_lossy().into_owned());
                self.finding(
                    "error",
                    "tree.path-unsafe",
                    Some(&rel),
                    None,
                    format!("symbolic link {rel} is not allowed inside an extracted tree"),
                    "Replace the link with the real extracted file.",
                );
            } else if metadata.is_file() {
                files += 1;
                bytes = bytes.saturating_add(metadata.len());
            }
        }
        self.counts.files_scanned = files;
        if too_many {
            self.finding(
                "error",
                "tree.too-many-entries",
                None,
                None,
                format!("tree has more than {MAX_ENTRIES} entries; validation is bounded"),
                "Validate a smaller or cleaned extracted tree.",
            );
            self.note("tree entry limit reached; validation may be incomplete");
        }
        if bytes > MAX_TREE_BYTES {
            self.finding(
                "error",
                "tree.too-large",
                None,
                None,
                format!("tree contains {bytes} bytes, above the {MAX_TREE_BYTES}-byte limit"),
                "Validate a smaller or cleaned extracted tree.",
            );
            self.note("tree size limit reached; validation may be incomplete");
        }
        Ok(())
    }

    fn load_materials(&mut self) -> Result<Option<BTreeSet<String>>> {
        let present_json = self.present_file("materials.json");
        let present_old = self.present_file("materials-old.json");
        if !present_json && !present_old {
            self.skip_rule(
                RULE_REFERENCES_MATERIALS,
                "no materials.json or materials-old.json in the tree",
            );
            self.note("materials catalog absent; material references were not checked");
            return Ok(None);
        }
        let mut names = BTreeSet::new();
        let mut parsed_any = false;
        for rel in ["materials.json", "materials-old.json"] {
            if !self.present_file(rel) {
                continue;
            }
            let Some(value) = self.load_json(rel)? else {
                continue;
            };
            let serde_json::Value::Array(entries) = value else {
                self.finding(
                    "error",
                    "schema.invalid-shape",
                    Some(rel),
                    None,
                    format!("{rel} must be an array of materials"),
                    "Regenerate the material catalog from the table.",
                );
                continue;
            };
            parsed_any = true;
            for (index, entry) in entries.iter().enumerate() {
                match entry.get("name").and_then(serde_json::Value::as_str) {
                    Some(name) => {
                        names.insert(name.to_ascii_lowercase());
                    }
                    None => self.finding(
                        "error",
                        "schema.field-type",
                        Some(rel),
                        Some(&format!("material[{index}]")),
                        "material entry has no string 'name'".to_string(),
                        "Add the material name or regenerate the catalog.",
                    ),
                }
            }
        }
        if parsed_any {
            self.run_rule(RULE_REFERENCES_MATERIALS);
            Ok(Some(names))
        } else {
            self.skip_rule(
                RULE_REFERENCES_MATERIALS,
                "material catalogs could not be parsed",
            );
            Ok(None)
        }
    }

    fn load_images(&mut self) -> Result<ImageCatalog> {
        let present_json = self.present_file("images.json");
        let images_dir = self.root.join("images");
        let dir_present = fs::symlink_metadata(&images_dir)
            .map(|metadata| metadata.is_dir())
            .unwrap_or(false);
        if !present_json && !dir_present {
            self.skip_rule(
                RULE_REFERENCES_IMAGES,
                "no images.json or images/ directory",
            );
            self.note("images catalog absent; image references were not checked");
            return Ok(ImageCatalog::default());
        }
        let mut catalog = ImageCatalog {
            names: BTreeSet::new(),
            present: true,
        };
        if present_json {
            if let Some(value) = self.load_json("images.json")? {
                let serde_json::Value::Array(entries) = value else {
                    self.finding(
                        "error",
                        "schema.invalid-shape",
                        Some("images.json"),
                        None,
                        "images.json must be an array of image entries".to_string(),
                        "Regenerate the image catalog from the table.",
                    );
                    entries_missing_after_shape_error(self, &mut catalog.names, &images_dir);
                    self.run_rule(RULE_REFERENCES_IMAGES);
                    return Ok(catalog);
                };
                for entry in entries {
                    if !entry.is_object() {
                        self.finding(
                            "warning",
                            "schema.invalid-shape",
                            Some("images.json"),
                            None,
                            "images.json entry is not an object".to_string(),
                            "Regenerate the image catalog.",
                        );
                        continue;
                    }
                    for key in ["name", "name_dedup", "internal_name", "jpeg_name"] {
                        if let Some(name) = entry.get(key).and_then(serde_json::Value::as_str)
                            && !name.is_empty()
                        {
                            catalog.names.insert(name.to_ascii_lowercase());
                        }
                    }
                }
            }
        }
        if dir_present {
            let dir_entries = fs::read_dir(&images_dir).context("Cannot list images directory")?;
            for entry in dir_entries {
                let entry = entry.context("Cannot read images directory entry")?;
                let metadata =
                    fs::symlink_metadata(entry.path()).context("Cannot inspect image file")?;
                if !metadata.is_file() || metadata.file_type().is_symlink() {
                    continue;
                }
                let file_name = entry.file_name().to_string_lossy().into_owned();
                catalog.names.insert(file_name.to_ascii_lowercase());
                if let Some(stem) = Path::new(&file_name)
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                {
                    catalog.names.insert(stem.to_ascii_lowercase());
                }
            }
        }
        self.run_rule(RULE_REFERENCES_IMAGES);
        Ok(catalog)
    }

    fn load_collections(&mut self) -> Result<(BTreeSet<String>, Vec<(String, Vec<String>)>)> {
        let mut names = BTreeSet::new();
        let mut items = Vec::new();
        if !self.present_file("collections.json") {
            self.skip_rule(RULE_COLLECTIONS, "no collections.json in the tree");
            self.note("collections.json absent; collection membership was not checked");
            return Ok((names, items));
        }
        let Some(value) = self.load_json("collections.json")? else {
            self.skip_rule(RULE_COLLECTIONS, "collections.json could not be parsed");
            return Ok((names, items));
        };
        let serde_json::Value::Array(entries) = value else {
            self.finding(
                "error",
                "schema.invalid-shape",
                Some("collections.json"),
                None,
                "collections.json must be an array of collections".to_string(),
                "Regenerate the collections catalog from the table.",
            );
            self.skip_rule(RULE_COLLECTIONS, "collections.json has an invalid shape");
            return Ok((names, items));
        };
        for (index, entry) in entries.iter().enumerate() {
            let Some(name) = entry.get("name").and_then(serde_json::Value::as_str) else {
                self.finding(
                    "error",
                    "schema.field-type",
                    Some("collections.json"),
                    Some(&format!("collection[{index}]")),
                    "collection entry has no string 'name'".to_string(),
                    "Add the collection name or regenerate the catalog.",
                );
                continue;
            };
            names.insert(name.to_ascii_lowercase());
            let members: Vec<String> = entry
                .get("items")
                .and_then(serde_json::Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            items.push((name.to_string(), members));
        }
        Ok((names, items))
    }

    fn load_script(&mut self) -> Result<Option<String>> {
        if !self.present_file("script.vbs") {
            self.skip_rule(RULE_SCRIPT_HANDLERS, "no script.vbs in the tree");
            self.note("script.vbs absent; event handlers were not checked");
            return Ok(None);
        }
        let path = self.root.join("script.vbs");
        let metadata = fs::symlink_metadata(&path).context("Cannot inspect script.vbs")?;
        if metadata.file_type().is_symlink() {
            self.finding(
                "error",
                "tree.path-unsafe",
                Some("script.vbs"),
                None,
                "script.vbs is a symbolic link; extracted trees must not contain them".to_string(),
                "Replace the link with the real extracted script.",
            );
            self.skip_rule(RULE_SCRIPT_HANDLERS, "script.vbs is a symbolic link");
            return Ok(None);
        }
        if metadata.len() > MAX_SCRIPT_BYTES as u64 {
            self.finding(
                "error",
                "script.too-large",
                Some("script.vbs"),
                None,
                format!(
                    "script.vbs is {} bytes, above the {MAX_SCRIPT_BYTES}-byte analysis limit",
                    metadata.len()
                ),
                "Inspect the script manually or reduce it before validation.",
            );
            self.skip_rule(RULE_SCRIPT_HANDLERS, "script.vbs exceeds the size limit");
            return Ok(None);
        }
        let bytes = fs::read(&path).context("Cannot read script.vbs")?;
        Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
    }

    fn collect_item(&mut self, rel: &str, value: serde_json::Value, items: &mut Vec<LoadedItem>) {
        match split_item(value) {
            Ok((kind, payload)) => {
                self.counts.game_items += 1;
                match kind.as_str() {
                    "Wall" => self.counts.walls += 1,
                    "Light" => self.counts.lights += 1,
                    "Trigger" => self.counts.triggers += 1,
                    "Ramp" => self.counts.ramps += 1,
                    "Rubber" => self.counts.rubbers += 1,
                    "Flasher" => self.counts.flashers += 1,
                    "Kicker" => self.counts.kickers += 1,
                    "Timer" => self.counts.timers += 1,
                    _ => {}
                }
                items.push(LoadedItem {
                    file: rel.to_string(),
                    kind,
                    payload,
                });
            }
            Err(SplitError::UnknownType(kind)) => self.finding(
                "warning",
                "schema.unknown-type",
                Some(rel),
                None,
                format!("unknown game item type '{kind}'"),
                "Use a VPX object type this validator knows, or inspect the object manually.",
            ),
            Err(SplitError::InvalidShape(message)) => self.finding(
                "error",
                "schema.invalid-shape",
                Some(rel),
                None,
                message,
                "A game item file must contain one typed object such as {\"Wall\": {...}}.",
            ),
        }
    }

    fn load_gameitems(&mut self) -> Result<Vec<LoadedItem>> {
        let index_present = self.present_file("gameitems.json");
        let dir = self.root.join("gameitems");
        let dir_present = fs::symlink_metadata(&dir)
            .map(|metadata| metadata.is_dir())
            .unwrap_or(false);
        if !index_present && !dir_present {
            self.note("gameitems.json and gameitems/ absent; no objects were validated");
            return Ok(Vec::new());
        }
        let mut items = Vec::new();
        let mut loaded_files = BTreeSet::new();
        if index_present {
            if let Some(value) = self.load_json("gameitems.json")? {
                let serde_json::Value::Array(entries) = value else {
                    self.finding(
                        "error",
                        "schema.invalid-shape",
                        Some("gameitems.json"),
                        None,
                        "gameitems.json must be an array (index entries or inline items)"
                            .to_string(),
                        "Regenerate the extracted tree.",
                    );
                    return Ok(items);
                };
                let is_index = entries.iter().any(|entry| entry.get("file_name").is_some());
                if is_index {
                    for (index, entry) in entries.iter().enumerate() {
                        let Some(file_name) =
                            entry.get("file_name").and_then(serde_json::Value::as_str)
                        else {
                            self.finding(
                                "error",
                                "schema.field-type",
                                Some("gameitems.json"),
                                Some(&format!("index[{index}]")),
                                "gameitems.json index entry has no string 'file_name'".to_string(),
                                "Regenerate the index or add the missing file_name.",
                            );
                            continue;
                        };
                        if !has_safe_child_name(file_name) {
                            self.finding(
                                "error",
                                "tree.path-unsafe",
                                Some("gameitems.json"),
                                Some(file_name),
                                format!(
                                    "gameitems.json references unsafe file name '{file_name}'"
                                ),
                                "Use a plain file name below gameitems/ without path separators or '..'.",
                            );
                            continue;
                        }
                        let item_path = dir.join(file_name);
                        let metadata = match fs::symlink_metadata(&item_path) {
                            Ok(metadata) => metadata,
                            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                                self.finding(
                                    "error",
                                    "catalog.missing-file",
                                    Some(&format!("gameitems/{file_name}")),
                                    None,
                                    format!(
                                        "gameitems.json lists {file_name}, but gameitems/{file_name} is missing"
                                    ),
                                    "Restore the object file or regenerate the extracted tree.",
                                );
                                continue;
                            }
                            Err(error) => {
                                return Err(error).with_context(|| {
                                    format!("Cannot inspect gameitems/{file_name}")
                                });
                            }
                        };
                        if metadata.file_type().is_symlink() {
                            self.finding(
                                "error",
                                "tree.path-unsafe",
                                Some(&format!("gameitems/{file_name}")),
                                None,
                                format!("gameitems/{file_name} is a symbolic link"),
                                "Replace the link with the real extracted file.",
                            );
                            continue;
                        }
                        if !metadata.is_file() {
                            self.finding(
                                "error",
                                "catalog.missing-file",
                                Some(&format!("gameitems/{file_name}")),
                                None,
                                format!("gameitems/{file_name} is not a regular file"),
                                "Restore the object file or regenerate the extracted tree.",
                            );
                            continue;
                        }
                        let rel = format!("gameitems/{file_name}");
                        if let Some(value) = self.load_json(&rel)? {
                            loaded_files.insert(file_name.to_string());
                            self.collect_item(&rel, value, &mut items);
                        }
                    }
                } else {
                    self.run_rule(RULE_SCHEMA);
                    for value in entries {
                        self.collect_item("gameitems.json", value, &mut items);
                    }
                }
            }
        }
        if dir_present {
            let mut names: Vec<String> = Vec::new();
            let entries = fs::read_dir(&dir).context("Cannot list gameitems directory")?;
            for entry in entries {
                let entry = entry.context("Cannot read gameitems directory entry")?;
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.to_ascii_lowercase().ends_with(".json") {
                    names.push(name);
                }
            }
            names.sort();
            for name in names {
                if loaded_files.contains(&name) {
                    continue;
                }
                let path = dir.join(&name);
                let metadata = fs::symlink_metadata(&path).context("Cannot inspect game item")?;
                if metadata.file_type().is_symlink() {
                    self.finding(
                        "error",
                        "tree.path-unsafe",
                        Some(&format!("gameitems/{name}")),
                        None,
                        format!("gameitems/{name} is a symbolic link"),
                        "Replace the link with the real extracted file.",
                    );
                    continue;
                }
                if !metadata.is_file() {
                    continue;
                }
                let rel = format!("gameitems/{name}");
                if let Some(value) = self.load_json(&rel)? {
                    self.collect_item(&rel, value, &mut items);
                }
            }
        }
        Ok(items)
    }

    fn collect_points(&mut self, item: &LoadedItem, object: Option<&str>) -> Vec<ValidPoint> {
        let Some(drag_points) = item.payload.get("drag_points") else {
            return Vec::new();
        };
        let serde_json::Value::Array(points) = drag_points else {
            self.finding(
                "error",
                "schema.field-type",
                Some(&item.file),
                object,
                format!(
                    "{} drag_points must be an array of point records",
                    item.kind
                ),
                "Write drag_points as an array of {x, y, z, ...} objects.",
            );
            return Vec::new();
        };
        let mut valid = Vec::new();
        for (index, point) in points.iter().enumerate() {
            if !point.is_object() {
                self.finding(
                    "error",
                    "geometry.malformed-point",
                    Some(&item.file),
                    object,
                    format!("{} drag_points[{index}] is not a point object", item.kind),
                    "Use {x, y, z, ...} point records for every drag point.",
                );
                continue;
            }
            let x = match read_number(point.get("x")) {
                NumberRead::Finite(value) => value,
                NumberRead::NonFinite => {
                    self.finding(
                        "error",
                        "geometry.nonfinite-value",
                        Some(&item.file),
                        object,
                        format!("{} drag_points[{index}].x is not finite", item.kind),
                        "Replace NaN/Inf coordinates with finite VPU values.",
                    );
                    continue;
                }
                NumberRead::Missing | NumberRead::WrongType => {
                    self.finding(
                        "error",
                        "geometry.malformed-point",
                        Some(&item.file),
                        object,
                        format!("{} drag_points[{index}] has no numeric x", item.kind),
                        "Add finite numeric x and y coordinates to the point record.",
                    );
                    continue;
                }
            };
            let y = match read_number(point.get("y")) {
                NumberRead::Finite(value) => value,
                NumberRead::NonFinite => {
                    self.finding(
                        "error",
                        "geometry.nonfinite-value",
                        Some(&item.file),
                        object,
                        format!("{} drag_points[{index}].y is not finite", item.kind),
                        "Replace NaN/Inf coordinates with finite VPU values.",
                    );
                    continue;
                }
                NumberRead::Missing | NumberRead::WrongType => {
                    self.finding(
                        "error",
                        "geometry.malformed-point",
                        Some(&item.file),
                        object,
                        format!("{} drag_points[{index}] has no numeric y", item.kind),
                        "Add finite numeric x and y coordinates to the point record.",
                    );
                    continue;
                }
            };
            if let Some(z) = point.get("z")
                && matches!(read_number(Some(z)), NumberRead::NonFinite)
            {
                self.finding(
                    "error",
                    "geometry.nonfinite-value",
                    Some(&item.file),
                    object,
                    format!("{} drag_points[{index}].z is not finite", item.kind),
                    "Replace NaN/Inf coordinates with finite VPU values.",
                );
            }
            if let Some(serde_json::Value::String(text)) = point.get("is_slingshot")
                && text != "true"
                && text != "false"
            {
                self.finding(
                    "warning",
                    "schema.field-type",
                    Some(&item.file),
                    object,
                    format!(
                        "{} drag_points[{index}].is_slingshot must be a boolean",
                        item.kind
                    ),
                    "Set is_slingshot to true or false.",
                );
            }
            let slingshot = point
                .get("is_slingshot")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            valid.push(ValidPoint { x, y, slingshot });
        }
        valid
    }

    fn validate_geometry(&mut self, item: &LoadedItem, object: Option<&str>) {
        let points = self.collect_points(item, object);
        let count = points.len();
        let slingshot = points.iter().any(|point| point.slingshot)
            || item
                .payload
                .get("slingshot_material")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|name| !name.is_empty());
        let minimum = match item.kind.as_str() {
            "Wall" => {
                let required = if slingshot { 3 } else { 2 };
                if count < required {
                    let label = if slingshot { "slingshot wall" } else { "wall" };
                    let fix = if slingshot {
                        "Add at least one more point so the slingshot encloses a triangle, for example [{x: 0.0, y: 0.0}, {x: 50.0, y: 0.0}, {x: 25.0, y: 60.0}], or clear the slingshot flag for a straight two-point wall."
                    } else {
                        "Add drag points so the wall has at least two distinct points, for example [{x: 0.0, y: 0.0}, {x: 100.0, y: 0.0}]."
                    };
                    self.finding(
                        "error",
                        "geometry.points-too-few",
                        Some(&item.file),
                        object,
                        format!("{label} has {count} point(s); at least {required} are required"),
                        fix,
                    );
                }
                required
            }
            "Light" => {
                if count < 3 {
                    self.finding(
                        "error",
                        "geometry.points-too-few",
                        Some(&item.file),
                        object,
                        format!("light has {count} point(s); at least 3 are required"),
                        "Add drag points so the light forms a polygon, for example [{x: 0.0, y: 0.0}, {x: 100.0, y: 0.0}, {x: 100.0, y: 80.0}].",

                    );
                }
                3
            }
            "Trigger" => {
                let shape = item
                    .payload
                    .get("shape")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("wire_a")
                    .to_ascii_lowercase();
                let circle = shape == "star" || shape == "button";
                if circle {
                    if count != 0 && count < 3 {
                        self.finding(
                            "error",
                            "geometry.points-too-few",
                            Some(&item.file),
                            object,
                            format!(
                                "{shape} trigger has {count} point(s); a polygon needs at least 3 or none for the radius shape"
                            ),
                            "Leave drag_points empty or provide at least 3 points, for example [{x: 0.0, y: 0.0}, {x: 50.0, y: 0.0}, {x: 25.0, y: 50.0}].",

                        );
                    }
                } else if count < 3 {
                    self.finding(
                        "error",
                        "geometry.points-too-few",
                        Some(&item.file),
                        object,
                        format!("trigger has {count} point(s); at least 3 are required"),
                        "Add drag points for the trigger polygon, for example [{x: 0.0, y: 0.0}, {x: 50.0, y: 0.0}, {x: 25.0, y: 50.0}].",

                    );
                }
                match read_number(item.payload.get("radius")) {
                    NumberRead::Finite(value) if value > 0.0 => {}
                    NumberRead::Finite(_) | NumberRead::Missing => self.finding(
                        "error",
                        "geometry.radius-invalid",
                        Some(&item.file),
                        object,
                        "trigger radius must be finite and greater than 0".to_string(),
                        "Set a positive trigger radius in VPU.",
                    ),
                    NumberRead::NonFinite => self.finding(
                        "error",
                        "geometry.nonfinite-value",
                        Some(&item.file),
                        object,
                        "trigger radius is not finite".to_string(),
                        "Set a finite positive trigger radius.",
                    ),
                    NumberRead::WrongType => self.finding(
                        "error",
                        "geometry.radius-invalid",
                        Some(&item.file),
                        object,
                        "trigger radius is not numeric".to_string(),
                        "Set a positive numeric trigger radius.",
                    ),
                }
                if circle { 0 } else { 3 }
            }
            "Ramp" => {
                if count < 2 {
                    self.finding(
                        "error",
                        "geometry.points-too-few",
                        Some(&item.file),
                        object,
                        format!("ramp has {count} point(s); at least 2 are required"),
                        "Add drag points for the ramp path, for example [{x: 0.0, y: 0.0}, {x: 100.0, y: 0.0}].",

                    );
                }
                2
            }
            "Rubber" => {
                if count < 2 {
                    self.finding(
                        "error",
                        "geometry.points-too-few",
                        Some(&item.file),
                        object,
                        format!("rubber has {count} point(s); at least 2 distinct points are required"),
                        "Add drag points so the rubber has at least two distinct points, for example [{x: 0.0, y: 0.0}, {x: 100.0, y: 0.0}] (add a third point such as {x: 50.0, y: 60.0} for a loop).",
                    );
                } else if count == 2 {
                    let distinct = points.iter().any(|point| {
                        (point.x - points[0].x).abs() > 1e-6 || (point.y - points[0].y).abs() > 1e-6
                    });
                    if distinct {
                        self.finding(
                            "info",
                            "geometry.points-too-few",
                            Some(&item.file),
                            object,
                            "rubber has 2 point(s); VPX accepts a two-point rubber as a straight rubber band".to_string(),
                            "Keep it if a straight rubber band is intended; add a third point (for example {x: 50.0, y: 60.0}) if a closed loop is intended.",
                        );
                    }
                }
                2
            }
            "Flasher" => {
                if count < 3 {
                    self.finding(
                        "error",
                        "geometry.points-too-few",
                        Some(&item.file),
                        object,
                        format!("flasher has {count} point(s); at least 3 are required"),
                        "Add drag points so the flasher forms a polygon, for example [{x: 0.0, y: 0.0}, {x: 100.0, y: 0.0}, {x: 100.0, y: 80.0}].",

                    );
                }
                3
            }
            _ => 0,
        };
        if minimum > 0 && count >= minimum {
            let min_x = points
                .iter()
                .map(|point| point.x)
                .fold(f64::INFINITY, f64::min);
            let max_x = points
                .iter()
                .map(|point| point.x)
                .fold(f64::NEG_INFINITY, f64::max);
            let min_y = points
                .iter()
                .map(|point| point.y)
                .fold(f64::INFINITY, f64::min);
            let max_y = points
                .iter()
                .map(|point| point.y)
                .fold(f64::NEG_INFINITY, f64::max);
            if (max_x - min_x).abs() < 1e-6 && (max_y - min_y).abs() < 1e-6 {
                self.finding(
                    "error",
                    "geometry.zero-size",
                    Some(&item.file),
                    object,
                    format!("{} polygon has zero width and height", item.kind),
                    "Move the drag points apart so the object has a real extent, for example [{x: 0.0, y: 0.0}, {x: 100.0, y: 0.0}].",
                );
            }
        }
    }

    fn check_center(&mut self, item: &LoadedItem, object: Option<&str>) {
        let Some(center) = item.payload.get("center") else {
            return;
        };
        if let Some(map) = center.as_object() {
            for axis in ["x", "y"] {
                if matches!(read_number(map.get(axis)), NumberRead::NonFinite) {
                    self.finding(
                        "error",
                        "geometry.nonfinite-value",
                        Some(&item.file),
                        object,
                        format!("{} center.{axis} is not finite", item.kind),
                        "Replace NaN/Inf coordinates with finite VPU values.",
                    );
                }
            }
        }
    }

    fn validate_fields(&mut self, item: &LoadedItem, object: Option<&str>) {
        self.check_center(item, object);
        // Shared timer data is flattened into most items.
        if let Some(interval) = item.payload.get("timer_interval") {
            match interval.as_i64() {
                Some(value) if value > 0 || value == -1 => {}
                Some(value) => self.finding(
                    "error",
                    "timer.interval-invalid",
                    Some(&item.file),
                    object,
                    format!(
                        "timer interval {value} ms is invalid; use a positive value or -1 for per-frame"
                    ),
                    "Set timer_interval to a positive millisecond period or -1.",
                ),
                None => self.finding(
                    "error",
                    "timer.interval-invalid",
                    Some(&item.file),
                    object,
                    "timer_interval must be an integer number of milliseconds".to_string(),
                    "Set timer_interval to a positive integer or -1.",
                ),
            }
        }
        if let Some(enabled) = item.payload.get("is_timer_enabled")
            && !enabled.is_boolean()
        {
            self.finding(
                "warning",
                "schema.field-type",
                Some(&item.file),
                object,
                "is_timer_enabled must be a boolean".to_string(),
                "Write true or false for is_timer_enabled.",
            );
        }
        if item.kind == "Kicker" {
            match read_number(item.payload.get("radius")) {
                NumberRead::Finite(value) if value > 0.0 => {}
                NumberRead::Finite(_) | NumberRead::Missing => self.finding(
                    "error",
                    "kicker.radius-invalid",
                    Some(&item.file),
                    object,
                    "kicker radius must be finite and greater than 0".to_string(),
                    "Set a positive kicker radius in VPU.",
                ),
                NumberRead::NonFinite => self.finding(
                    "error",
                    "geometry.nonfinite-value",
                    Some(&item.file),
                    object,
                    "kicker radius is not finite".to_string(),
                    "Set a finite positive kicker radius.",
                ),
                NumberRead::WrongType => self.finding(
                    "error",
                    "kicker.radius-invalid",
                    Some(&item.file),
                    object,
                    "kicker radius is not numeric".to_string(),
                    "Set a finite positive kicker radius.",
                ),
            }
            match read_number(item.payload.get("orientation")) {
                NumberRead::Finite(_) | NumberRead::Missing => {}
                NumberRead::NonFinite => self.finding(
                    "error",
                    "geometry.nonfinite-value",
                    Some(&item.file),
                    object,
                    "kicker orientation is not finite".to_string(),
                    "Set a finite orientation angle in degrees.",
                ),
                NumberRead::WrongType => self.finding(
                    "error",
                    "kicker.orientation-invalid",
                    Some(&item.file),
                    object,
                    "kicker orientation is not numeric".to_string(),
                    "Set a finite orientation angle in degrees.",
                ),
            }
            if item.payload.get("hit_height").is_some() {
                match read_number(item.payload.get("hit_height")) {
                    NumberRead::Finite(value) if value > 0.0 => {}
                    NumberRead::Finite(_) | NumberRead::Missing => self.finding(
                        "error",
                        "kicker.hit-height-invalid",
                        Some(&item.file),
                        object,
                        "kicker hit_height must be finite and greater than 0".to_string(),
                        "Set a positive hit height in VPU or remove the field.",
                    ),
                    NumberRead::NonFinite => self.finding(
                        "error",
                        "geometry.nonfinite-value",
                        Some(&item.file),
                        object,
                        "kicker hit_height is not finite".to_string(),
                        "Set a positive finite hit height in VPU.",
                    ),
                    NumberRead::WrongType => self.finding(
                        "error",
                        "kicker.hit-height-invalid",
                        Some(&item.file),
                        object,
                        "kicker hit_height is not numeric".to_string(),
                        "Set a positive numeric hit height in VPU.",
                    ),
                }
            }
            if let Some(accuracy) = item.payload.get("hit_accuracy") {
                match read_number(Some(accuracy)) {
                    NumberRead::Finite(value) if (0.0..=1.0).contains(&value) => {}
                    NumberRead::Finite(_) => self.finding(
                        "warning",
                        "kicker.hit-accuracy-invalid",
                        Some(&item.file),
                        object,
                        "kicker hit_accuracy should be between 0.0 and 1.0".to_string(),
                        "Clamp hit_accuracy to the 0.0..=1.0 range.",
                    ),
                    NumberRead::NonFinite => self.finding(
                        "error",
                        "geometry.nonfinite-value",
                        Some(&item.file),
                        object,
                        "kicker hit_accuracy is not finite".to_string(),
                        "Set a finite hit_accuracy between 0.0 and 1.0.",
                    ),
                    NumberRead::Missing | NumberRead::WrongType => self.finding(
                        "warning",
                        "kicker.hit-accuracy-invalid",
                        Some(&item.file),
                        object,
                        "kicker hit_accuracy is not numeric".to_string(),
                        "Set a numeric hit_accuracy between 0.0 and 1.0.",
                    ),
                }
            }
            if let Some(enabled) = item.payload.get("is_enabled")
                && !enabled.is_boolean()
            {
                self.finding(
                    "warning",
                    "schema.field-type",
                    Some(&item.file),
                    object,
                    "kicker is_enabled must be a boolean".to_string(),
                    "Write true or false for is_enabled.",
                );
            }
        }
        if item.kind == "Trigger" {
            if let Some(hit_height) = item.payload.get("hit_height") {
                match read_number(Some(hit_height)) {
                    NumberRead::Finite(value) if value > 0.0 => {}
                    NumberRead::Finite(_) => self.finding(
                        "error",
                        "trigger.hit-height-invalid",
                        Some(&item.file),
                        object,
                        "trigger hit_height must be greater than 0".to_string(),
                        "Set a positive trigger hit height in VPU.",
                    ),
                    NumberRead::NonFinite => self.finding(
                        "error",
                        "geometry.nonfinite-value",
                        Some(&item.file),
                        object,
                        "trigger hit_height is not finite".to_string(),
                        "Set a positive finite trigger hit height.",
                    ),
                    NumberRead::Missing | NumberRead::WrongType => self.finding(
                        "error",
                        "trigger.hit-height-invalid",
                        Some(&item.file),
                        object,
                        "trigger hit_height is not numeric".to_string(),
                        "Set a positive numeric trigger hit height.",
                    ),
                }
            }
        }
    }

    fn validate_references(
        &mut self,
        item: &LoadedItem,
        object: Option<&str>,
        catalog: &Catalog,
        object_names: &BTreeSet<String>,
    ) {
        if catalog.images.present {
            for key in image_fields(&item.kind) {
                if let Some(name) = item.payload.get(*key).and_then(serde_json::Value::as_str)
                    && !name.is_empty()
                    && !catalog.images.names.contains(&name.to_ascii_lowercase())
                {
                    self.finding(
                        "warning",
                        "reference.missing-image",
                        Some(&item.file),
                        object,
                        format!(
                            "{} references image '{name}' via {key}, but it is not in the image catalog",
                            item.kind
                        ),
                        "Add the image to images/ or clear/rename the reference.",
                    );
                }
            }
        }
        if let Some(surface) = item
            .payload
            .get("surface")
            .and_then(serde_json::Value::as_str)
            && !surface.is_empty()
            && !object_names.contains(&surface.to_ascii_lowercase())
        {
            self.finding(
                "warning",
                "reference.missing-surface",
                Some(&item.file),
                object,
                format!(
                    "{} references surface '{surface}', but no wall or ramp with that name exists",
                    item.kind
                ),
                "Create the named wall/ramp surface or clear the surface reference.",
            );
        }
        if let Some(materials) = &catalog.materials {
            for key in material_fields(&item.kind) {
                if let Some(name) = item.payload.get(*key).and_then(serde_json::Value::as_str)
                    && !name.is_empty()
                    && !materials.contains(&name.to_ascii_lowercase())
                {
                    self.finding(
                        "warning",
                        "reference.missing-material",
                        Some(&item.file),
                        object,
                        format!(
                            "{} references material '{name}' via {key}, but it is not in the material catalog",
                            item.kind
                        ),
                        "Add the material to materials.json or clear/rename the reference.",
                    );
                }
            }
        }
    }

    fn validate_collections(
        &mut self,
        entries: &[(String, Vec<String>)],
        object_names: &BTreeSet<String>,
    ) {
        for (collection, members) in entries {
            for member in members {
                if !object_names.contains(&member.to_ascii_lowercase()) {
                    self.finding(
                        "warning",
                        "reference.missing-collection-item",
                        Some("collections.json"),
                        Some(collection),
                        format!(
                            "collection '{collection}' names '{member}', which is not a game item in the tree"
                        ),
                        "Add the object or remove the stale collection member.",
                    );
                }
            }
        }
    }

    fn validate_script(
        &mut self,
        script: &str,
        items: &[LoadedItem],
        object_names: &BTreeSet<String>,
        collections: &BTreeSet<String>,
    ) {
        let declaration = Regex::new(
            r"(?i)^\s*(?:public\s+|private\s+)?(?:sub|function)\s+([A-Za-z_][A-Za-z0-9_]*)",
        )
        .expect("valid procedure regex");
        let mut handlers: BTreeSet<String> = BTreeSet::new();
        for line in script.lines() {
            let trimmed = line.trim_start();
            if trimmed.starts_with('\'') {
                continue;
            }
            if let Some(captures) = declaration.captures(trimmed) {
                handlers.insert(captures[1].to_ascii_lowercase());
            }
        }
        const HANDLER_SUFFIXES: &[&str] = &["_hit", "_unhit", "_slingshot", "_spin"];
        for handler in &handlers {
            for suffix in HANDLER_SUFFIXES {
                let Some(base) = handler.strip_suffix(suffix) else {
                    continue;
                };
                if !base.is_empty() && !object_names.contains(base) && !collections.contains(base) {
                    self.finding(
                        "warning",
                        "script.handler-without-object",
                        Some("script.vbs"),
                        Some(handler),
                        format!(
                            "script handler '{handler}' targets '{base}', which is not a game item or collection in the tree"
                        ),
                        "Add the matching object or remove/rename the stale handler.",
                    );
                }
                break;
            }
        }
        for item in items {
            let Some(name) = item.payload.get("name").and_then(serde_json::Value::as_str) else {
                continue;
            };
            if name.is_empty() {
                continue;
            }
            let lower = name.to_ascii_lowercase();
            let expected: Vec<String> = match item.kind.as_str() {
                "Wall" => {
                    let slingshot = item
                        .payload
                        .get("drag_points")
                        .and_then(serde_json::Value::as_array)
                        .is_some_and(|points| {
                            points.iter().any(|point| {
                                point
                                    .get("is_slingshot")
                                    .and_then(serde_json::Value::as_bool)
                                    .unwrap_or(false)
                            })
                        })
                        || item
                            .payload
                            .get("slingshot_material")
                            .and_then(serde_json::Value::as_str)
                            .is_some_and(|material| !material.is_empty());
                    let hit_event = item
                        .payload
                        .get("hit_event")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false);
                    if slingshot {
                        vec![format!("{lower}_slingshot"), format!("{lower}_hit")]
                    } else if hit_event {
                        vec![format!("{lower}_hit")]
                    } else {
                        Vec::new()
                    }
                }
                "Trigger" => {
                    let enabled = item
                        .payload
                        .get("is_enabled")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(true);
                    if enabled {
                        vec![format!("{lower}_hit"), format!("{lower}_unhit")]
                    } else {
                        Vec::new()
                    }
                }
                "Spinner" => vec![format!("{lower}_spin"), format!("{lower}_hit")],
                _ => Vec::new(),
            };
            if !expected.is_empty() && !expected.iter().any(|handler| handlers.contains(handler)) {
                self.finding(
                    "warning",
                    "script.object-without-handler",
                    Some(&item.file),
                    Some(name),
                    format!(
                        "{} '{}' expects an event handler such as '{}', but script.vbs has none",
                        item.kind, name, expected[0]
                    ),
                    "Add the event handler to script.vbs or turn off the object's events.",
                );
            }
        }
        // WF-03 / WF-11: bounded non-executing VBScript dialect lint and
        // compile preflight. Compile-preflight findings are promoted to error
        // severity so an allow_warnings assemble policy cannot bypass them.
        let mut known: BTreeSet<String> = object_names.iter().cloned().collect();
        for collection in collections {
            known.insert(collection.to_ascii_lowercase());
        }
        self.rules_run.insert("script.compile".to_string());
        match crate::script_dialect::audit_script_text_with_known(
            script,
            &known,
            &crate::script_dialect::LintOptions::default(),
        ) {
            Ok(dialect) => {
                let token_limit_skipped = dialect
                    .rules_not_run
                    .iter()
                    .any(|entry| entry.reason.contains("4096-token"));
                for rule in &dialect.rules_run {
                    self.run_rule(rule);
                }
                for not_run in dialect.rules_not_run {
                    self.rules_run.remove(&not_run.rule);
                    self.rules_not_run.insert(not_run.rule, not_run.reason);
                }
                if token_limit_skipped {
                    self.rules_run.remove("script.compile");
                    self.rules_not_run.insert(
                        "script.compile".to_string(),
                        "script analysis was incomplete: one or more statements exceeded the 4096-token analysis limit and were skipped".to_string(),
                    );
                }
                if dialect.findings_truncated {
                    self.findings_truncated = self.findings_truncated.saturating_add(1);
                    self.note("script lint findings were truncated by analysis limits");
                }
                for finding in dialect.findings {
                    let severity = if is_compile_preflight_rule(&finding.rule) {
                        "error".to_string()
                    } else {
                        finding.severity
                    };
                    self.finding_at(
                        &severity,
                        &finding.rule,
                        Some("script.vbs"),
                        finding.object.as_deref(),
                        finding.line,
                        finding.column,
                        finding.message,
                        &finding.fix,
                    );
                }
            }
            Err(error) => {
                self.rules_run.remove("script.compile");
                self.rules_not_run.insert(
                    "script.compile".to_string(),
                    format!("script compile preflight could not run: {error}"),
                );
            }
        }
    }
}

/// Script compile/preflight rules. Findings from these rules are promoted to
/// error severity in assemble validation so `allow_warnings=true` cannot
/// bypass a script compile failure.
fn is_compile_preflight_rule(rule: &str) -> bool {
    matches!(
        rule,
        "script.option-explicit-undeclared"
            | "script.missing-end"
            | "script.block-nesting"
            | "script.duplicate-declaration"
            | "script.duplicate-procedure"
            | "script.malformed-statement"
            | "script.const-redefinition"
    )
}

fn entries_missing_after_shape_error(
    validator: &mut Validator,
    names: &mut BTreeSet<String>,
    images_dir: &Path,
) {
    if let Ok(entries) = fs::read_dir(images_dir) {
        for entry in entries.flatten() {
            let file_name = entry.file_name().to_string_lossy().into_owned();
            names.insert(file_name.to_ascii_lowercase());
            if let Some(stem) = Path::new(&file_name)
                .file_stem()
                .and_then(|stem| stem.to_str())
            {
                names.insert(stem.to_ascii_lowercase());
            }
        }
    }
    let _ = validator;
}

/// Validates an extracted table directory and returns a bounded report.
///
/// The directory must exist; a missing or non-directory path is an input
/// error. Malformed or semantically dubious contents are reported as findings
/// instead of failing the call.
pub fn validate_directory(directory: &Path) -> Result<Report> {
    validate_directory_with_options(directory, ValidateOptions::default())
}

/// Validates an extracted table directory with optional opt-in checks.
pub fn validate_directory_with_options(
    directory: &Path,
    options: ValidateOptions,
) -> Result<Report> {
    let root = dunce::canonicalize(directory)
        .with_context(|| format!("Cannot resolve {}", directory.display()))?;
    let metadata = fs::metadata(&root).context("Cannot inspect extracted directory")?;
    if !metadata.is_dir() {
        bail!("{} is not a directory", directory.display());
    }
    let mut validator = Validator::new(root.clone());
    validator.run_rule(RULE_SCHEMA);
    validator.run_rule(RULE_NAMES);
    validator.run_rule(RULE_GEOMETRY_POINTS);
    validator.run_rule(RULE_GEOMETRY_FINITE);
    validator.run_rule(RULE_TIMER_FIELDS);
    validator.run_rule(RULE_KICKER_FIELDS);
    validator.run_rule(RULE_REFERENCES_SURFACES);
    validator.run_rule(RULE_TREE_PATHS);
    validator.run_rule(RULE_TREE_BOUNDS);
    validator.check_tree_bounds()?;

    // Parse the core metadata files when present so syntax errors surface.
    for rel in ["gamedata.json", "info.json"] {
        if validator.present_file(rel) {
            let _ = validator.load_json(rel)?;
        } else {
            validator.note(&format!(
                "{rel} absent; object-level validation continued without it"
            ));
        }
    }

    let materials = validator.load_materials()?;
    let images = validator.load_images()?;
    let (collections, collection_items) = validator.load_collections()?;
    let script = validator.load_script()?;
    let catalog = Catalog {
        images,
        materials,
        collections: collections.clone(),
        collection_items,
    };

    let items = validator.load_gameitems()?;

    // First pass: names, identifier shape and case-insensitive uniqueness.
    let mut object_names: BTreeSet<String> = BTreeSet::new();
    let mut seen: BTreeMap<String, (String, String)> = BTreeMap::new();
    for item in &items {
        match item.payload.get("name").and_then(serde_json::Value::as_str) {
            Some(name) if name.trim().is_empty() => {
                validator.finding(
                    "error",
                    "name.empty",
                    Some(&item.file),
                    None,
                    format!("{} has an empty object name", item.kind),
                    "Give the object a unique scriptable name.",
                );
            }
            Some(name) => {
                object_names.insert(name.to_ascii_lowercase());
                if !is_vb_identifier(name) {
                    validator.finding(
                        "warning",
                        "name.not-identifier",
                        Some(&item.file),
                        Some(name),
                        format!(
                            "{} name '{name}' is not a VBScript identifier; scripts may not reference it directly",
                            item.kind
                        ),
                        "Use letters, digits and underscores, starting with a letter or underscore.",
                    );
                }
                let key = name.to_ascii_lowercase();
                if let Some((original, file)) = seen.get(&key) {
                    validator.finding(
                        "error",
                        "name.duplicate",
                        Some(&item.file),
                        Some(name),
                        format!(
                            "duplicate object name '{name}' (case-insensitive); first used as '{original}' in {file}"
                        ),
                        "Rename one object so every game item name is unique (case-insensitive).",
                    );
                } else {
                    seen.insert(key, (name.to_string(), item.file.clone()));
                }
            }
            None => validator.finding(
                "error",
                "schema.field-type",
                Some(&item.file),
                None,
                format!("{} is missing a string 'name' field", item.kind),
                "Add a unique string name to the object.",
            ),
        }
    }

    // Second pass: geometry, field ranges and catalog references.
    for item in &items {
        let object = item
            .payload
            .get("name")
            .and_then(serde_json::Value::as_str)
            .filter(|name| !name.is_empty());
        validator.validate_geometry(item, object);
        validator.validate_fields(item, object);
        validator.validate_references(item, object, &catalog, &object_names);
    }

    if validator.present_file("collections.json") {
        validator.validate_collections(&catalog.collection_items, &object_names);
        validator.run_rule(RULE_COLLECTIONS);
    }
    if let Some(script) = script {
        validator.validate_script(&script, &items, &object_names, &catalog.collections);
        validator.run_rule(RULE_SCRIPT_HANDLERS);
    } else {
        validator.rules_not_run.insert(
            "script.compile".to_string(),
            "script.vbs is absent; compile preflight did not run".to_string(),
        );
    }

    // WF-02: bounded static geometry/spatial preflight.
    validator.run_rule("geometry.preflight");
    let geometry_options = crate::geometry_preflight::Options {
        kicker_aim: options.kicker_aim,
    };
    match crate::geometry_preflight::validate_directory_with_options(&root, geometry_options) {
        Ok(geometry) => {
            for rule in &geometry.rules_run {
                validator.run_rule(rule);
            }
            for not_run in geometry.rules_not_run {
                validator.rules_run.remove(&not_run.rule);
                validator.rules_not_run.insert(not_run.rule, not_run.reason);
            }
            for finding in geometry.findings {
                validator.push_geometry_finding(finding);
            }
            validator.findings_truncated = validator
                .findings_truncated
                .saturating_add(geometry.counts.findings_truncated);
            if geometry.counts.findings_truncated > 0 {
                validator.note(&format!(
                    "geometry preflight truncated {} additional finding(s)",
                    geometry.counts.findings_truncated
                ));
            }
            for note in geometry.notes {
                validator.note(&note);
            }
        }
        Err(error) => {
            validator.rules_run.remove("geometry.preflight");
            validator
                .rules_not_run
                .insert("geometry.preflight".to_string(), format!("{error:#}"));
        }
    }

    validator.counts.findings = validator.findings.len() + validator.findings_truncated;
    validator.counts.findings_truncated = validator.findings_truncated;
    if validator.findings_truncated > 0 {
        validator.note(&format!(
            "findings truncated at {MAX_FINDINGS}; {} additional finding(s) were not recorded",
            validator.findings_truncated
        ));
    }
    validator
        .note("static validation only; VPX was not launched and runtime behavior was not tested");

    let status = if validator.counts.findings == 0 {
        "clean"
    } else {
        "findings"
    };
    Ok(Report {
        schema_version: SCHEMA_VERSION,
        status,
        counts: validator.counts,
        findings: validator.findings,
        rules_run: validator.rules_run.into_iter().collect(),
        rules_not_run: validator
            .rules_not_run
            .into_iter()
            .map(|(rule, reason)| NotRun { rule, reason })
            .collect(),
        notes: validator.notes,
        runtime_tested: false,
        baseline: None,
    })
}

struct Cli {
    directory: PathBuf,
    json: Option<PathBuf>,
    filters: FilterOptions,
    validate: ValidateOptions,
}

fn parse_filters(
    option: &str,
    args: &mut std::iter::Peekable<std::vec::IntoIter<std::ffi::OsString>>,
    filters: &mut FilterOptions,
) -> Result<bool> {
    match option {
        "--baseline" => {
            let path = args
                .next()
                .and_then(|value| value.into_string().ok())
                .ok_or_else(|| anyhow::anyhow!("--baseline requires a path"))?;
            if filters.baseline.replace(PathBuf::from(path)).is_some() {
                bail!("--baseline may be supplied once");
            }
            Ok(true)
        }
        "--new-only" => {
            if filters.new_only {
                bail!("--new-only may be supplied once");
            }
            filters.new_only = true;
            Ok(true)
        }
        "--severity" => {
            let value = args
                .next()
                .and_then(|value| value.into_string().ok())
                .ok_or_else(|| {
                    anyhow::anyhow!("--severity requires <code>=<error|warning|info|off>")
                })?;
            let (code, severity) = value
                .split_once('=')
                .ok_or_else(|| anyhow::anyhow!("--severity expects <code>=<severity>"))?;
            if code.trim().is_empty() {
                bail!("--severity needs a finding code before '='");
            }
            filters
                .severity
                .push((code.to_string(), severity.to_string()));
            Ok(true)
        }
        "--limit" => {
            let value = args
                .next()
                .and_then(|value| value.into_string().ok())
                .ok_or_else(|| anyhow::anyhow!("--limit requires a positive integer"))?;
            let limit: usize = value
                .parse()
                .map_err(|_| anyhow::anyhow!("--limit requires a positive integer"))?;
            if limit == 0 || limit > 1000 {
                bail!("--limit must be between 1 and 1000");
            }
            filters.limit = Some(limit);
            Ok(true)
        }
        _ => Ok(false),
    }
}

fn parse(args: Vec<std::ffi::OsString>) -> Result<Cli> {
    let mut args = args.into_iter().peekable();
    let mut directory = None;
    let mut json = None;
    let mut filters = FilterOptions::default();
    let mut validate = ValidateOptions::default();
    while let Some(value) = args.next() {
        let text = value
            .into_string()
            .map_err(|_| anyhow::anyhow!("arguments must be Unicode"))?;
        if parse_filters(&text, &mut args, &mut filters)? {
            continue;
        }
        match text.as_str() {
            "--json" => {
                let path = args
                    .next()
                    .and_then(|value| value.into_string().ok())
                    .ok_or_else(|| anyhow::anyhow!("--json requires a path"))?;
                if json.replace(PathBuf::from(path)).is_some() {
                    bail!("--json may be supplied once");
                }
            }
            "--geometry-kicker-aim" => {
                validate.kicker_aim = true;
            }
            other if other.starts_with("--") => bail!("unknown option {other}"),
            other => {
                if directory.replace(PathBuf::from(other)).is_some() {
                    bail!("exactly one extracted directory path is accepted");
                }
            }
        }
    }
    if filters.new_only && filters.baseline.is_none() {
        bail!("--new-only requires --baseline <file>");
    }
    Ok(Cli {
        directory: directory
            .ok_or_else(|| anyhow::anyhow!("an extracted directory path is required"))?,
        json: json.filter(|path| path != Path::new("-")),
        filters,
        validate,
    })
}

/// Entry point for `--assemble-validate <dir> [--json <fresh file>]`.
///
/// Returns 0 for a clean tree, 2 for invalid input, 3 for findings or blocked
/// validation and 4 for execution or output errors.
pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    let options = match parse(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_ASSEMBLE_VALIDATION_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let directory =
        match crate::cli_path::resolve_existing(&options.directory, "extracted directory") {
            Ok(directory) => directory,
            Err(error) => {
                eprintln!("VPX_ASSEMBLE_VALIDATION_INVALID_INPUT: {error:#}");
                return 2;
            }
        };
    if !directory.is_dir() {
        eprintln!(
            "VPX_ASSEMBLE_VALIDATION_INVALID_INPUT: {} is not a directory",
            directory.display()
        );
        return 2;
    }
    let mut report = match validate_directory_with_options(&directory, options.validate) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("VPX_ASSEMBLE_VALIDATION_EXECUTION_ERROR: {error:#}");
            return 4;
        }
    };
    if let Err(error) = apply_filters(&mut report, &options.filters) {
        eprintln!("VPX_ASSEMBLE_VALIDATION_INVALID_INPUT: {error}");
        return 2;
    }
    let text = match serde_json::to_string_pretty(&report) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("VPX_ASSEMBLE_VALIDATION_OUTPUT_ERROR: {error}");
            return 4;
        }
    };
    if let Some(path) = &options.json {
        if path.exists() {
            eprintln!(
                "VPX_ASSEMBLE_VALIDATION_OUTPUT_ERROR: {} already exists",
                path.display()
            );
            return 4;
        }
        let mut file = match OpenOptions::new().write(true).create_new(true).open(path) {
            Ok(file) => file,
            Err(error) => {
                eprintln!(
                    "VPX_ASSEMBLE_VALIDATION_OUTPUT_ERROR: {}: {error}",
                    path.display()
                );
                return 4;
            }
        };
        if let Err(error) = file
            .write_all(format!("{text}\n").as_bytes())
            .and_then(|()| file.flush())
        {
            eprintln!(
                "VPX_ASSEMBLE_VALIDATION_OUTPUT_ERROR: {}: {error}",
                path.display()
            );
            return 4;
        }
    }
    println!("{text}");
    if report_has_new_finding(&report) {
        3
    } else {
        0
    }
}

pub const DRY_RUN_SCHEMA_VERSION: u32 = 1;

/// Planned output summary for `assemble --dry-run`. No bytes are written.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct PlannedOutput {
    pub path: String,
    pub exists: bool,
    pub write: bool,
    pub action: String,
    pub stream_summary: String,
}

/// Structured report for `assemble --dry-run [--json]`.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct DryRunReport {
    pub schema_version: u32,
    pub mode: String,
    /// Resolved extracted-tree directory path.
    pub tree: String,
    /// Planned `.vpx` output path.
    pub output: String,
    pub output_exists: bool,
    pub planned_output: PlannedOutput,
    pub validation: Report,
    pub counts: Counts,
    pub findings: Vec<Finding>,
    pub runtime_tested: bool,
}

fn absolute_planned_output(path: &Path) -> Result<PathBuf> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        Ok(std::env::current_dir()
            .context("Cannot resolve the current directory")?
            .join(path))
    }
}

/// Validates an extracted tree and describes the planned output without
/// creating or modifying any file.
#[allow(dead_code)]
pub fn dry_run_report(directory: &Path, output: Option<&Path>) -> Result<DryRunReport> {
    dry_run_report_with_options(directory, output, ValidateOptions::default())
}

/// Validates an extracted tree with optional checks and describes the planned output.
pub fn dry_run_report_with_options(
    directory: &Path,
    output: Option<&Path>,
    options: ValidateOptions,
) -> Result<DryRunReport> {
    let tree = dunce::canonicalize(directory)
        .with_context(|| format!("Cannot resolve {}", directory.display()))?;
    let metadata = fs::metadata(&tree).context("Cannot inspect extracted directory")?;
    if !metadata.is_dir() {
        bail!("{} is not a directory", directory.display());
    }
    let output_path = match output {
        Some(path) => absolute_planned_output(path)?,
        None => {
            let file_name = match tree.file_name() {
                Some(name) => format!("{}.vpx", name.to_string_lossy()),
                None => bail!("Invalid extracted directory path"),
            };
            tree.with_file_name(file_name)
        }
    };
    let output_exists = match fs::symlink_metadata(&output_path) {
        Ok(_) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => {
            return Err(error).with_context(|| {
                format!("Cannot inspect planned output {}", output_path.display())
            });
        }
    };
    let validation = validate_directory_with_options(&tree, options)?;
    let counts = validation.counts.clone();
    let findings = validation.findings.clone();
    let planned_output = PlannedOutput {
        path: output_path.to_string_lossy().into_owned(),
        exists: output_exists,
        write: false,
        action: "assemble".into(),
        stream_summary: "VPXTool would write a fresh .vpx container (GameData plus media streams) from the validated extracted tree; --dry-run writes nothing.".into(),
    };
    Ok(DryRunReport {
        schema_version: DRY_RUN_SCHEMA_VERSION,
        mode: "dry_run".into(),
        tree: tree.to_string_lossy().into_owned(),
        output: output_path.to_string_lossy().into_owned(),
        output_exists,
        planned_output,
        validation,
        counts,
        findings,
        runtime_tested: false,
    })
}

struct DryRunCli {
    directory: PathBuf,
    output: Option<PathBuf>,
    json: bool,
    filters: FilterOptions,
    validate: ValidateOptions,
}

fn parse_dry_run_cli(args: Vec<std::ffi::OsString>) -> Result<DryRunCli> {
    let mut args = args.into_iter().peekable();
    let mut directory = None;
    let mut output = None;
    let mut json = false;
    let mut dry_run = false;
    let mut filters = FilterOptions::default();
    let mut validate = ValidateOptions::default();
    while let Some(value) = args.next() {
        let text = value
            .into_string()
            .map_err(|_| anyhow::anyhow!("arguments must be Unicode"))?;
        if parse_filters(&text, &mut args, &mut filters)? {
            continue;
        }
        match text.as_str() {
            "--dry-run" => {
                if dry_run {
                    bail!("--dry-run may be supplied once");
                }
                dry_run = true;
            }
            "--json" => {
                if json {
                    bail!("--json may be supplied once");
                }
                json = true;
            }
            "--geometry-kicker-aim" => {
                validate.kicker_aim = true;
            }
            other if other.starts_with('-') => bail!("unknown option {other}"),
            other => {
                if directory.is_none() {
                    directory = Some(PathBuf::from(other));
                } else if output.is_none() {
                    output = Some(PathBuf::from(other));
                } else {
                    bail!("assemble accepts at most <tree> and [output.vpx]");
                }
            }
        }
    }
    if !dry_run {
        bail!("assemble dry-run requires --dry-run");
    }
    if filters.new_only && filters.baseline.is_none() {
        bail!("--new-only requires --baseline <file>");
    }
    Ok(DryRunCli {
        directory: directory
            .ok_or_else(|| anyhow::anyhow!("an extracted directory path is required"))?,
        output,
        json,
        filters,
        validate,
    })
}

fn print_human_dry_run(report: &DryRunReport, limit: usize) {
    println!(
        "assemble dry-run: {} -> {} ({}; nothing written)",
        report.tree,
        report.output,
        if report.output_exists {
            "output exists and would not be overwritten"
        } else {
            "output does not exist"
        }
    );
    let counts = &report.counts;
    println!(
        "validation: {} - {} file(s), {} game item(s) ({} walls, {} lights, {} triggers), {} finding(s){}",
        report.validation.status,
        counts.files_scanned,
        counts.game_items,
        counts.walls,
        counts.lights,
        counts.triggers,
        counts.findings,
        if counts.findings_truncated > 0 {
            format!(" ({} truncated)", counts.findings_truncated)
        } else {
            String::new()
        }
    );
    let mut severity_counts = BTreeMap::new();
    let mut code_counts = BTreeMap::new();
    for finding in &report.findings {
        *severity_counts
            .entry(finding.severity.as_str())
            .or_insert(0) += 1;
        *code_counts.entry(finding.code.as_str()).or_insert(0) += 1;
    }
    if !severity_counts.is_empty() {
        let summary = severity_counts
            .iter()
            .map(|(severity, count)| format!("{severity}={count}"))
            .collect::<Vec<_>>()
            .join(" ");
        println!("severity summary: {summary}");
    }
    let top_codes = code_counts
        .iter()
        .take(8)
        .map(|(code, count)| format!("{code}={count}"))
        .collect::<Vec<_>>()
        .join(" ");
    println!("code summary: {top_codes}");
    if let Some(baseline) = &report.validation.baseline {
        println!(
            "baseline: presented={} new={} existing={} resolved={}{}",
            baseline.baseline_findings,
            baseline.new_findings,
            baseline.existing_findings,
            baseline.resolved_findings,
            if baseline.new_only { " (new-only)" } else { "" }
        );
    }
    for finding in report.findings.iter().take(limit) {
        let location = match (&finding.file, &finding.object) {
            (Some(file), Some(object)) => format!("{file}; {object}"),
            (Some(file), None) => file.clone(),
            (None, Some(object)) => object.clone(),
            (None, None) => "tree".into(),
        };
        println!(
            "  [{}] {} ({}): {} | fix: {}",
            finding.severity, finding.code, location, finding.message, finding.fix
        );
    }
    if report.findings.len() > limit {
        println!(
            "  ... {} more finding(s); use --limit N or --json for the bounded report",
            report.findings.len() - limit
        );
    }
    println!("planned output: {}", report.planned_output.stream_summary);
}

/// Entry point for `assemble --dry-run [--json] <tree> [output.vpx]`.
///
/// Returns 0 for a clean tree, 2 for invalid input, 3 for findings and 4 for
/// execution or output errors. The output table is never written.
pub fn assemble_dry_run_cli(args: Vec<std::ffi::OsString>) -> u8 {
    let options = match parse_dry_run_cli(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_ASSEMBLE_DRY_RUN_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let directory =
        match crate::cli_path::resolve_existing(&options.directory, "extracted directory") {
            Ok(directory) => directory,
            Err(error) => {
                eprintln!("VPX_ASSEMBLE_DRY_RUN_INVALID_INPUT: {error:#}");
                return 2;
            }
        };
    if !directory.is_dir() {
        eprintln!(
            "VPX_ASSEMBLE_DRY_RUN_INVALID_INPUT: {} is not a directory",
            directory.display()
        );
        return 2;
    }
    let mut report = match dry_run_report_with_options(
        &directory,
        options.output.as_deref(),
        options.validate,
    ) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("VPX_ASSEMBLE_DRY_RUN_EXECUTION_ERROR: {error:#}");
            return 4;
        }
    };
    if let Err(error) = apply_filters(&mut report.validation, &options.filters) {
        eprintln!("VPX_ASSEMBLE_DRY_RUN_INVALID_INPUT: {error}");
        return 2;
    }
    report.counts = report.validation.counts.clone();
    report.findings = report.validation.findings.clone();
    let shown = options.filters.limit.unwrap_or(20);
    if options.json {
        match serde_json::to_string_pretty(&report) {
            Ok(text) => println!("{text}"),
            Err(error) => {
                eprintln!("VPX_ASSEMBLE_DRY_RUN_OUTPUT_ERROR: {error}");
                return 4;
            }
        }
    } else {
        print_human_dry_run(&report, shown);
    }
    if report_has_new_finding(&report.validation) {
        3
    } else {
        0
    }
}

#[cfg(test)]
mod filter_tests {
    use super::*;

    fn report(findings: Vec<Finding>) -> Report {
        Report {
            schema_version: SCHEMA_VERSION,
            status: "findings",
            counts: Counts {
                findings: findings.len(),
                ..Default::default()
            },
            findings,
            rules_run: Vec::new(),
            rules_not_run: Vec::new(),
            notes: Vec::new(),
            runtime_tested: false,
            baseline: None,
        }
    }

    fn finding(code: &str, message: &str, severity: &str) -> Finding {
        Finding {
            severity: severity.to_string(),
            code: code.to_string(),
            file: Some("gameitems/Test.json".into()),
            object: Some("Test".into()),
            line: None,
            column: None,
            message: message.to_string(),
            fix: "fix".into(),
        }
    }

    #[test]
    fn severity_override_can_downgrade_or_suppress_codes() {
        let mut r = report(vec![
            finding("wall.degenerate-two-point", "a", "error"),
            finding("collider.narrow-gap", "b", "error"),
        ]);
        let options = FilterOptions {
            severity: vec![
                ("wall.degenerate-two-point".into(), "info".into()),
                ("collider.narrow-gap".into(), "off".into()),
            ],
            ..Default::default()
        };
        apply_filters(&mut r, &options).unwrap();
        assert_eq!(r.findings.len(), 1);
        assert_eq!(r.findings[0].severity, "info");
        assert_eq!(r.counts.findings, 1);
    }

    #[test]
    fn baseline_marks_new_and_existing_findings() {
        let dir = tempfile::tempdir().unwrap();
        let baseline_path = dir.path().join("baseline.json");
        let baseline = serde_json::json!({
            "findings": [
                { "code": "wall.degenerate-two-point", "file": "gameitems/Test.json", "object": "Test", "message": "a" }
            ]
        });
        std::fs::write(&baseline_path, baseline.to_string()).unwrap();
        let mut r = report(vec![
            finding("wall.degenerate-two-point", "a", "warning"),
            finding("collider.narrow-gap", "b", "warning"),
        ]);
        let options = FilterOptions {
            baseline: Some(baseline_path),
            ..Default::default()
        };
        apply_filters(&mut r, &options).unwrap();
        let summary = r.baseline.as_ref().unwrap();
        assert_eq!(summary.baseline_findings, 1);
        assert_eq!(summary.existing_findings, 1);
        assert_eq!(summary.new_findings, 1);
        assert_eq!(r.findings.len(), 2);

        let mut new_only = report(vec![
            finding("wall.degenerate-two-point", "a", "warning"),
            finding("collider.narrow-gap", "b", "warning"),
        ]);
        let options = FilterOptions {
            baseline: Some(options.baseline.unwrap()),
            new_only: true,
            ..Default::default()
        };
        apply_filters(&mut new_only, &options).unwrap();
        assert_eq!(new_only.findings.len(), 1);
        assert_eq!(new_only.findings[0].code, "collider.narrow-gap");
        assert!(report_has_new_finding(&new_only));
    }
}
