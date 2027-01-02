//! Primitive authoring import pipeline.
//!
//! Converts a validated Wavefront OBJ into one extracted-tree primitive item:
//! `gameitems/Primitive.<name>.json`, the matching sidecar mesh
//! `gameitems/Primitive.<name>.obj`, copied textures under `images/` and the
//! corresponding `gameitems.json`/`images.json` index entries. Nothing outside
//! the extracted tree is written and no `.vpx` table is touched.
//!
//! Coordinates follow the tree/VPX convention: the tree OBJ uses the exported
//! right-handed convention consumed by the assembler (`x=x_obj`, `y=y_obj`,
//! `z=-z_obj` in VPX-native mesh space, V flipped and winding reversed on
//! assembly). The supplied pivot is a source-OBJ point moved to the mesh local
//! origin and stored as the primitive world `position` after the same axis
//! conversion. Size and rotation are written to the primitive JSON transform
//! fields (`size` and `rot_and_tra[0..3]`).
//!
//! Exit codes: `0` imported, `2` invalid input or refused overwrite, `3`
//! validation/bore findings after writing, `4` execution or output error.
use crate::primitive_validate::{self, Bounds, Counts, Issue, ObjGeometry, resolve_reference};
use anyhow::Context;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use vpin::vpx::gameitem::{GameItemEnum, primitive::Primitive, vertex3d::Vertex3D};

const SCHEMA_VERSION: u32 = 1;
const MAX_BORE_SAMPLE: usize = 16;
const BORE_EPSILON: f32 = 1e-6;

struct BoreSpec {
    radius: f32,
    length: f32,
    axis: char,
}

struct Options {
    obj: PathBuf,
    name: String,
    out_dir: PathBuf,
    textures: Option<PathBuf>,
    pivot: [f32; 3],
    size: [f32; 3],
    rotation: [f32; 3],
    bore: Option<BoreSpec>,
    force: bool,
    _json: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            obj: PathBuf::new(),
            name: String::new(),
            out_dir: PathBuf::new(),
            textures: None,
            pivot: [0.0; 3],
            size: [1.0; 3],
            rotation: [0.0; 3],
            bore: None,
            force: false,
            _json: false,
        }
    }
}

#[derive(Debug, Serialize, Clone, PartialEq)]
struct SourceFile {
    file: String,
    bytes: u64,
    sha256: String,
}

#[derive(Debug, Serialize, Clone, PartialEq)]
struct CoordinatePolicy {
    source_to_vpx: String,
    tree_mesh_convention: String,
    note: String,
}

#[derive(Debug, Serialize, Clone, PartialEq)]
struct PivotInfo {
    source: [f32; 3],
    position_vpx: [f32; 3],
}

#[derive(Debug, Serialize, Clone, PartialEq)]
struct TransformInfo {
    size: [f32; 3],
    rotation_degrees: [f32; 3],
}

#[derive(Debug, Serialize, Clone, PartialEq)]
struct BoundsInfo {
    source: Bounds,
    vpx_local: Bounds,
}

#[derive(Debug, Serialize, Clone, PartialEq)]
struct TextureCopy {
    reference: String,
    source: String,
    destination: String,
    catalog_name: String,
}

#[derive(Debug, Serialize, Clone, PartialEq)]
struct GeneratedInfo {
    item_json: String,
    mesh: String,
    mesh_file_name: String,
    images: Vec<TextureCopy>,
    indexes_updated: Vec<String>,
}

#[derive(Debug, Serialize, Clone, PartialEq)]
struct BoreInfo {
    axis: String,
    radius: f32,
    length: f32,
    interval: [f32; 2],
    vertices_checked: usize,
    intrusion_vertices: usize,
    intrusion_sample: Vec<usize>,
    min_radial_distance: Option<f32>,
    max_radial_distance: Option<f32>,
    clear: bool,
}

#[derive(Debug, Serialize, Clone, PartialEq)]
struct ImportReport {
    schema_version: u32,
    status: String,
    exit_code: u8,
    name: String,
    source: SourceFile,
    out_dir: String,
    coordinate_policy: CoordinatePolicy,
    counts: Counts,
    #[serde(skip_serializing_if = "Option::is_none")]
    bounds: Option<BoundsInfo>,
    pivot: PivotInfo,
    transform: TransformInfo,
    texture_references: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    generated: Option<GeneratedInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bore: Option<BoreInfo>,
    findings: Vec<Issue>,
    notes: Vec<String>,
}

enum Failure {
    Invalid(String),
    Execution(anyhow::Error),
}

impl From<anyhow::Error> for Failure {
    fn from(value: anyhow::Error) -> Self {
        Self::Execution(value)
    }
}

type FResult<T> = std::result::Result<T, Failure>;

fn invalid(message: impl Into<String>) -> Failure {
    Failure::Invalid(message.into())
}

fn parse_vec3(text: &str, label: &str) -> std::result::Result<[f32; 3], String> {
    let parts: Vec<&str> = text.split(',').collect();
    if parts.len() != 3 {
        return Err(format!("{label} expects three comma-separated numbers"));
    }
    let mut result = [0.0f32; 3];
    for (index, part) in parts.iter().enumerate() {
        let value = part
            .trim()
            .parse::<f32>()
            .map_err(|_| format!("{label} contains an invalid number '{part}'"))?;
        if !value.is_finite() || value.abs() > 1_000_000.0 {
            return Err(format!("{label} components must be finite and bounded"));
        }
        result[index] = value;
    }
    Ok(result)
}

fn parse_positive_f32(text: &str, label: &str) -> std::result::Result<f32, String> {
    let value = text
        .parse::<f32>()
        .map_err(|_| format!("{label} expects a number"))?;
    if !value.is_finite() || value <= 0.0 || value > 1_000_000.0 {
        return Err(format!("{label} must be positive, finite and bounded"));
    }
    Ok(value)
}

fn parse_bore(text: &str) -> std::result::Result<BoreSpec, String> {
    let parts: Vec<&str> = text.split(',').collect();
    if !(2..=3).contains(&parts.len()) {
        return Err("--bore expects <radius,length[,axis]>".to_string());
    }
    let radius = parse_positive_f32(parts[0].trim(), "--bore radius")?;
    let length = parse_positive_f32(parts[1].trim(), "--bore length")?;
    let axis = if parts.len() == 3 {
        match parts[2].trim().to_ascii_lowercase().as_str() {
            "x" => 'x',
            "y" => 'y',
            "z" => 'z',
            other => return Err(format!("--bore axis must be x, y or z, found '{other}'")),
        }
    } else {
        'z'
    };
    Ok(BoreSpec {
        radius,
        length,
        axis,
    })
}

fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    name.len() <= 31
        && (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

fn parse(args: Vec<OsString>) -> std::result::Result<Options, String> {
    let mut options = Options::default();
    let mut iter = args.into_iter();
    let mut size_arg: Option<f32> = None;
    let mut scale_arg: Option<[f32; 3]> = None;
    let mut textures_seen = false;
    while let Some(value) = iter.next() {
        let text = value
            .into_string()
            .map_err(|_| "arguments must be Unicode".to_string())?;
        let mut next = |flag: &str| -> std::result::Result<String, String> {
            iter.next()
                .and_then(|value| value.into_string().ok())
                .ok_or_else(|| format!("{flag} requires a value"))
        };
        match text.as_str() {
            "--name" => {
                if !options.name.is_empty() {
                    return Err("--name may be supplied once".to_string());
                }
                options.name = next("--name")?;
            }
            "--out-dir" => {
                if options.out_dir.as_os_str().is_empty() {
                    options.out_dir = PathBuf::from(next("--out-dir")?);
                } else {
                    return Err("--out-dir may be supplied once".to_string());
                }
            }
            "--textures" => {
                if textures_seen {
                    return Err("--textures may be supplied once".to_string());
                }
                textures_seen = true;
                options.textures = Some(PathBuf::from(next("--textures")?));
            }
            "--pivot" => options.pivot = parse_vec3(&next("--pivot")?, "--pivot")?,
            "--size" => {
                if size_arg.is_some() {
                    return Err("--size may be supplied once".to_string());
                }
                size_arg = Some(parse_positive_f32(&next("--size")?, "--size")?);
            }
            "--scale" => {
                if scale_arg.is_some() {
                    return Err("--scale may be supplied once".to_string());
                }
                let scale = parse_vec3(&next("--scale")?, "--scale")?;
                if scale.iter().any(|value| *value <= 0.0) {
                    return Err("--scale components must be positive".to_string());
                }
                scale_arg = Some(scale);
            }
            "--rot" => options.rotation = parse_vec3(&next("--rot")?, "--rot")?,
            "--bore" => options.bore = Some(parse_bore(&next("--bore")?)?),
            "--force" => options.force = true,
            "--json" => options._json = true,
            other if other.starts_with("--") => return Err(format!("unknown option {other}")),
            other => {
                if options.obj.as_os_str().is_empty() {
                    options.obj = PathBuf::from(other);
                } else {
                    return Err("exactly one OBJ path is accepted".to_string());
                }
            }
        }
    }
    if size_arg.is_some() && scale_arg.is_some() {
        return Err("--size and --scale cannot be combined".to_string());
    }
    if let Some(size) = size_arg {
        options.size = [size; 3];
    }
    if let Some(scale) = scale_arg {
        options.size = scale;
    }
    if options.obj.as_os_str().is_empty() {
        return Err("an OBJ path is required".to_string());
    }
    if options.name.is_empty() {
        return Err("--name is required".to_string());
    }
    if !valid_name(&options.name) {
        return Err(
            "--name must be a script-friendly identifier (1-31 ASCII letters, digits or underscore)"
                .to_string(),
        );
    }
    if options.out_dir.as_os_str().is_empty() {
        return Err("--out-dir is required".to_string());
    }
    Ok(options)
}

fn validate_options(options: &Options) -> std::result::Result<(), String> {
    let metadata = fs::metadata(&options.obj)
        .map_err(|_| format!("{} is not a readable file", options.obj.display()))?;
    if !metadata.is_file() {
        return Err(format!("{} is not a file", options.obj.display()));
    }
    if metadata.len() > primitive_validate::MAX_BYTES {
        return Err(format!(
            "OBJ file exceeds the {} byte bound",
            primitive_validate::MAX_BYTES
        ));
    }
    if let Some(textures) = &options.textures
        && !textures.is_dir()
    {
        return Err(format!(
            "--textures {} is not a directory",
            textures.display()
        ));
    }
    let out = fs::metadata(&options.out_dir)
        .map_err(|_| format!("--out-dir {} is not a directory", options.out_dir.display()))?;
    if !out.is_dir() {
        return Err(format!(
            "--out-dir {} is not a directory",
            options.out_dir.display()
        ));
    }
    Ok(())
}

fn source_bounds_to_vpx(bounds: &Bounds, pivot: [f32; 3]) -> Bounds {
    let convert = |point: [f32; 3]| {
        [
            point[0] - pivot[0],
            point[1] - pivot[1],
            -(point[2] - pivot[2]),
        ]
    };
    let a = convert(bounds.min);
    let b = convert(bounds.max);
    Bounds {
        min: [a[0].min(b[0]), a[1].min(b[1]), a[2].min(b[2])],
        max: [a[0].max(b[0]), a[1].max(b[1]), a[2].max(b[2])],
    }
}

fn base_report(
    options: &Options,
    validation: &primitive_validate::Report,
    bounds: Option<BoundsInfo>,
    findings: Vec<Issue>,
    notes: Vec<String>,
) -> ImportReport {
    ImportReport {
        schema_version: SCHEMA_VERSION,
        status: "rejected".to_string(),
        exit_code: 2,
        name: options.name.clone(),
        source: SourceFile {
            file: validation.file.clone(),
            bytes: validation.bytes,
            sha256: validation.sha256.clone(),
        },
        out_dir: options.out_dir.display().to_string(),
        coordinate_policy: CoordinatePolicy {
            source_to_vpx: "x=x_obj,y=y_obj,z=-z_obj".to_string(),
            tree_mesh_convention: "vpx_export_obj_right_handed".to_string(),
            note: "The sidecar tree OBJ keeps the exported right-handed convention; \
                   assembling reflects Z, flips V and reverses winding into VPX-native mesh space."
                .to_string(),
        },
        counts: validation.counts.clone(),
        bounds,
        pivot: PivotInfo {
            source: options.pivot,
            position_vpx: [options.pivot[0], options.pivot[1], -options.pivot[2]],
        },
        transform: TransformInfo {
            size: options.size,
            rotation_degrees: options.rotation,
        },
        texture_references: validation.metadata.texture_references.clone(),
        generated: None,
        bore: None,
        findings,
        notes,
    }
}

fn strip_comment(line: &str) -> &str {
    line.split('#').next().unwrap_or("")
}

fn mtl_map_image(line: &str) -> Option<String> {
    let code = strip_comment(line);
    let mut parts = code.split_ascii_whitespace();
    let kind = parts.next()?.to_ascii_lowercase();
    let is_map = matches!(
        kind.as_str(),
        "map_kd"
            | "map_ka"
            | "map_ks"
            | "map_ns"
            | "map_d"
            | "map_bump"
            | "bump"
            | "disp"
            | "decal"
            | "refl"
            | "norm"
    ) || kind.starts_with("map_");
    if !is_map {
        return None;
    }
    let tokens: Vec<&str> = parts.collect();
    tokens
        .into_iter()
        .rev()
        .find(|token| !token.starts_with('-') && token.parse::<f32>().is_err())
        .map(|token| token.trim_matches('"').to_string())
        .filter(|token| !token.is_empty())
}

fn collect_mtl_references(
    bytes: &[u8],
    obj_dir: &Path,
    textures: Option<&Path>,
    findings: &mut Vec<Issue>,
) -> (BTreeSet<String>, Option<String>) {
    let text = String::from_utf8_lossy(bytes);
    let mut libraries: Vec<PathBuf> = Vec::new();
    let mut seen = BTreeSet::new();
    for line in text.lines() {
        let code = strip_comment(line);
        let mut parts = code.split_ascii_whitespace();
        if parts.next() != Some("mtllib") {
            continue;
        }
        for token in parts {
            if !seen.insert(token.to_string()) {
                continue;
            }
            match resolve_reference(token, textures, obj_dir) {
                Some(path) => libraries.push(path),
                None => findings.push(Issue {
                    code: "mtllib-missing".to_string(),
                    severity: "warning".to_string(),
                    message: format!("OBJ material library '{token}' was not found"),
                    line: None,
                }),
            }
        }
    }
    let mut references = BTreeSet::new();
    let mut diffuse = None;
    for library in libraries {
        let Ok(library_bytes) = fs::read(&library) else {
            findings.push(Issue {
                code: "mtllib-unreadable".to_string(),
                severity: "warning".to_string(),
                message: format!(
                    "OBJ material library '{}' could not be read",
                    library.display()
                ),
                line: None,
            });
            continue;
        };
        let library_text = String::from_utf8_lossy(&library_bytes);
        for line in library_text.lines() {
            let Some(reference) = mtl_map_image(line) else {
                continue;
            };
            if diffuse.is_none() && {
                let code = strip_comment(line);
                code.split_ascii_whitespace()
                    .next()
                    .is_some_and(|kind| kind.eq_ignore_ascii_case("map_Kd"))
            } {
                diffuse = Some(reference.clone());
            }
            references.insert(reference);
        }
    }
    (references, diffuse)
}

fn metadata_image_reference(obj_path: &Path) -> Option<String> {
    let metadata_path = obj_path.with_extension("json");
    let bytes = fs::read(metadata_path).ok()?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    fn visit(value: &serde_json::Value, best: &mut Option<(u8, String)>) {
        match value {
            serde_json::Value::Object(map) => {
                for (key, child) in map {
                    if let Some(text) = child.as_str() {
                        let lower = key.to_ascii_lowercase();
                        let priority = match lower.as_str() {
                            "image" => Some(0),
                            "diffuse" => Some(1),
                            "albedo" => Some(2),
                            "map_kd" => Some(3),
                            "texture" if text.contains('.') => Some(4),
                            _ => None,
                        };
                        if let Some(priority) = priority
                            && !text.trim().is_empty()
                        {
                            let candidate = (priority, text.trim().to_string());
                            if best
                                .as_ref()
                                .is_none_or(|existing| candidate.0 < existing.0)
                            {
                                *best = Some(candidate);
                            }
                        }
                    }
                    visit(child, best);
                }
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    visit(item, best);
                }
            }
            _ => {}
        }
    }
    let mut best = None;
    visit(&value, &mut best);
    best.map(|(_, reference)| reference)
}

fn write_mesh_obj(geometry: &ObjGeometry, name: &str, pivot: [f32; 3]) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    out.push_str("# VPX MCP primitive import\n");
    out.push_str("# source_to_vpx: x=x_obj y=y_obj z=-z_obj\n");
    let _ = writeln!(&mut out, "o {name}");
    for point in &geometry.positions {
        let _ = writeln!(
            &mut out,
            "v {} {} {}",
            point[0] - pivot[0],
            point[1] - pivot[1],
            point[2] - pivot[2]
        );
    }
    if geometry.uvs.is_empty() {
        out.push_str("vt 0 0\n");
    } else {
        for uv in &geometry.uvs {
            let _ = writeln!(&mut out, "vt {} {}", uv[0], uv[1]);
        }
    }
    if geometry.normals.is_empty() {
        out.push_str("vn 0 0 1\n");
    } else {
        for normal in &geometry.normals {
            let _ = writeln!(&mut out, "vn {} {} {}", normal[0], normal[1], normal[2]);
        }
    }
    let uv_count = geometry.uvs.len().max(1);
    let normal_count = geometry.normals.len().max(1);
    for face in &geometry.faces {
        out.push('f');
        for corner in face {
            let v = corner.vertex + 1;
            let vt = corner.uv.map(|index| index + 1).unwrap_or(1).min(uv_count);
            let vn = corner
                .normal
                .map(|index| index + 1)
                .unwrap_or(1)
                .min(normal_count);
            let _ = write!(&mut out, " {v}/{vt}/{vn}");
        }
        out.push('\n');
    }
    out
}

fn analyse_bore(
    geometry: &ObjGeometry,
    pivot: [f32; 3],
    spec: &BoreSpec,
    findings: &mut Vec<Issue>,
) -> BoreInfo {
    let half = spec.length / 2.0;
    let mut checked = 0usize;
    let mut intrusion = 0usize;
    let mut sample = Vec::new();
    let mut min_radial = f32::INFINITY;
    let mut max_radial = 0.0f32;
    for (index, point) in geometry.positions.iter().enumerate() {
        let d = [
            point[0] - pivot[0],
            point[1] - pivot[1],
            point[2] - pivot[2],
        ];
        let (axial, radial_sq) = match spec.axis {
            'x' => (d[0], d[1] * d[1] + d[2] * d[2]),
            'y' => (d[1], d[0] * d[0] + d[2] * d[2]),
            _ => (d[2], d[0] * d[0] + d[1] * d[1]),
        };
        if axial.abs() > half {
            continue;
        }
        checked += 1;
        let radial = radial_sq.sqrt();
        min_radial = min_radial.min(radial);
        max_radial = max_radial.max(radial);
        if radial + BORE_EPSILON < spec.radius {
            intrusion += 1;
            if sample.len() < MAX_BORE_SAMPLE {
                sample.push(index);
            }
        }
    }
    let clear = intrusion == 0;
    if intrusion > 0 {
        findings.push(Issue {
            code: "bore.intrusion".to_string(),
            severity: "error".to_string(),
            message: format!(
                "{} mesh vertices lie inside the {:.4}-radius bore around the {} axis over length {:.4} (minimum radial distance {:.4}); specified bore clearance is not met",
                intrusion,
                spec.radius,
                spec.axis,
                spec.length,
                if min_radial.is_finite() {
                    min_radial
                } else {
                    0.0
                }
            ),
            line: None,
        });
    } else if checked == 0 {
        findings.push(Issue {
            code: "bore.no-geometry".to_string(),
            severity: "warning".to_string(),
            message: format!(
                "no mesh vertices fall inside the bore axial window [-{:.4},{:.4}] on the {} axis; clearance is vacuously clear but unverified",
                half, half, spec.axis
            ),
            line: None,
        });
    }
    BoreInfo {
        axis: spec.axis.to_string(),
        radius: spec.radius,
        length: spec.length,
        interval: [-half, half],
        vertices_checked: checked,
        intrusion_vertices: intrusion,
        intrusion_sample: sample,
        min_radial_distance: checked.gt(&0).then_some(min_radial),
        max_radial_distance: checked.gt(&0).then_some(max_radial),
        clear,
    }
}

fn write_output(path: &Path, bytes: &[u8], force: bool, label: &str) -> FResult<()> {
    if path.exists() && !force {
        return Err(invalid(format!(
            "{label} {} already exists; pass --force to overwrite",
            path.display()
        )));
    }
    if force {
        fs::write(path, bytes)
            .with_context(|| format!("Cannot write {label} {}", path.display()))?;
        return Ok(());
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .with_context(|| format!("Cannot create {label} {}", path.display()))?;
    file.write_all(bytes)
        .with_context(|| format!("Cannot write {label} {}", path.display()))?;
    Ok(())
}

fn import(options: &Options) -> FResult<ImportReport> {
    let obj_path = &options.obj;
    let obj_dir = obj_path.parent().unwrap_or_else(|| Path::new("."));
    let validation = primitive_validate::validate(obj_path, options.textures.as_deref())
        .map_err(Failure::from)?;
    let source_bytes =
        fs::read(obj_path).with_context(|| format!("Cannot read {}", obj_path.display()))?;
    let source_bounds = validation.bounds.clone();
    let bounds_info = source_bounds.as_ref().map(|bounds| BoundsInfo {
        source: bounds.clone(),
        vpx_local: source_bounds_to_vpx(bounds, options.pivot),
    });

    if !validation.valid {
        return Ok(base_report(
            options,
            &validation,
            bounds_info,
            validation.issues.clone(),
            vec![
                "input OBJ or referenced metadata/textures failed validation; nothing was written"
                    .to_string(),
            ],
        ));
    }

    let geometry = match primitive_validate::parse_geometry(&source_bytes) {
        Ok(geometry) => geometry,
        Err(issue) => {
            let mut findings = validation.issues.clone();
            findings.push(issue);
            return Ok(base_report(
                options,
                &validation,
                bounds_info,
                findings,
                vec!["input OBJ geometry could not be parsed; nothing was written".to_string()],
            ));
        }
    };

    let mut findings = validation.issues.clone();
    let mut notes = Vec::new();

    let mut resolved_metadata: BTreeMap<String, Option<PathBuf>> = BTreeMap::new();
    for check in &validation.textures.references {
        resolved_metadata.insert(
            check.reference.clone(),
            check.resolved.as_ref().map(PathBuf::from),
        );
    }
    let (mtl_references, mtl_diffuse) = collect_mtl_references(
        &source_bytes,
        obj_dir,
        options.textures.as_deref(),
        &mut findings,
    );
    let mut all_references: BTreeSet<String> = validation
        .metadata
        .texture_references
        .iter()
        .cloned()
        .collect();
    all_references.extend(mtl_references);

    let mut resolved_sources: BTreeMap<String, PathBuf> = BTreeMap::new();
    let mut missing_texture = false;
    for reference in &all_references {
        let resolved = resolved_metadata
            .get(reference)
            .cloned()
            .flatten()
            .or_else(|| resolve_reference(reference, options.textures.as_deref(), obj_dir));
        match resolved {
            Some(path) => {
                resolved_sources.insert(reference.clone(), path);
            }
            None => {
                missing_texture = true;
                findings.push(Issue {
                    code: "texture-missing".to_string(),
                    severity: "error".to_string(),
                    message: format!(
                        "referenced texture or atlas image '{reference}' was not found"
                    ),
                    line: None,
                });
            }
        }
    }
    if missing_texture {
        let mut report = base_report(
            options,
            &validation,
            bounds_info,
            findings,
            vec!["referenced textures are missing; nothing was written".to_string()],
        );
        report.texture_references = all_references.into_iter().collect();
        return Ok(report);
    }

    let item_stem = format!("Primitive.{}", options.name);
    let item_file = format!("{item_stem}.json");
    let mesh_file = format!("{item_stem}.obj");
    let item_rel = format!("gameitems/{item_file}");
    let mesh_rel = format!("gameitems/{mesh_file}");

    let mut texture_copies = Vec::new();
    let mut destination_names: BTreeSet<String> = BTreeSet::new();
    let mut catalog_by_basename: BTreeMap<String, String> = BTreeMap::new();
    let mut catalog_names: BTreeSet<String> = BTreeSet::new();
    for (reference, source) in &resolved_sources {
        let file_name = source
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty())
            .ok_or_else(|| {
                invalid(format!(
                    "cannot derive a safe file name for texture reference '{reference}'"
                ))
            })?;
        if !destination_names.insert(file_name.to_ascii_lowercase()) {
            return Err(invalid(format!(
                "multiple texture references resolve to the same image file name '{file_name}'"
            )));
        }
        let catalog_name = Path::new(&file_name)
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_else(|| file_name.clone());
        catalog_names.insert(catalog_name.to_ascii_lowercase());
        catalog_by_basename.insert(file_name.to_ascii_lowercase(), catalog_name.clone());
        texture_copies.push(TextureCopy {
            reference: reference.clone(),
            source: source.display().to_string(),
            destination: format!("images/{file_name}"),
            catalog_name,
        });
    }

    let image_reference = metadata_image_reference(obj_path)
        .or(mtl_diffuse)
        .or_else(|| all_references.iter().next().cloned());
    let image_field = image_reference
        .as_deref()
        .map(|reference| {
            let base = Path::new(reference)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())?;
            let stem = Path::new(&base)
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())?;
            if catalog_names.contains(&stem.to_ascii_lowercase()) {
                Some(stem)
            } else {
                catalog_by_basename.get(&base.to_ascii_lowercase()).cloned()
            }
        })
        .flatten()
        .or_else(|| texture_copies.first().map(|copy| copy.catalog_name.clone()))
        .unwrap_or_default();

    let mut bore_info = options
        .bore
        .as_ref()
        .map(|spec| analyse_bore(&geometry, options.pivot, spec, &mut findings));

    let mut primitive = Primitive::default();
    primitive.name = options.name.clone();
    primitive.use_3d_mesh = true;
    primitive.mesh_file_name = Some(mesh_file.clone());
    primitive.position = Vertex3D::new(options.pivot[0], options.pivot[1], -options.pivot[2]);
    primitive.size = Vertex3D::new(options.size[0], options.size[1], options.size[2]);
    primitive.rot_and_tra = [
        options.rotation[0],
        options.rotation[1],
        options.rotation[2],
        0.0,
        0.0,
        0.0,
        0.0,
        0.0,
        0.0,
    ];
    primitive.image = image_field;
    primitive.material = String::new();

    let item_value = serde_json::to_value(GameItemEnum::Primitive(Box::new(primitive)))
        .context("Cannot serialize primitive game item")?;
    let item_bytes =
        serde_json::to_vec_pretty(&item_value).context("Cannot encode primitive game item JSON")?;
    let mesh_text = write_mesh_obj(&geometry, &options.name, options.pivot);
    let mesh_bytes = mesh_text.as_bytes();

    // No-clobber preflight for every generated file.
    let mut planned: Vec<(PathBuf, &str)> = vec![
        (options.out_dir.join(&item_rel), "primitive item"),
        (options.out_dir.join(&mesh_rel), "primitive mesh"),
    ];
    for copy in &texture_copies {
        planned.push((options.out_dir.join(&copy.destination), "texture image"));
    }
    if !options.force {
        for (path, label) in &planned {
            if path.exists() {
                return Err(invalid(format!(
                    "{label} {} already exists; pass --force to overwrite",
                    path.display()
                )));
            }
        }
    }

    // Prepare index updates before writing any output.
    let gameitems_path = options.out_dir.join("gameitems.json");
    let images_path = options.out_dir.join("images.json");
    let mut gameitems_value: serde_json::Value = if gameitems_path.exists() {
        let bytes = fs::read(&gameitems_path)
            .with_context(|| format!("Cannot read {}", gameitems_path.display()))?;
        serde_json::from_slice(&bytes)
            .with_context(|| format!("{} is not valid JSON", gameitems_path.display()))?
    } else {
        serde_json::Value::Array(Vec::new())
    };
    let gameitems_array = gameitems_value.as_array_mut().ok_or_else(|| {
        Failure::Execution(anyhow::anyhow!(
            "{} must be a JSON array",
            gameitems_path.display()
        ))
    })?;
    let mut index_has_entry = false;
    for entry in gameitems_array.iter() {
        let Some(object) = entry.as_object() else {
            return Err(Failure::Execution(anyhow::anyhow!(
                "{} contains a non-object entry",
                gameitems_path.display()
            )));
        };
        if let Some(file_name) = object.get("file_name").and_then(|value| value.as_str()) {
            if file_name.eq_ignore_ascii_case(&item_file) {
                index_has_entry = true;
            }
        } else if !object.is_empty() {
            return Err(Failure::Execution(anyhow::anyhow!(
                "{} contains inline items instead of file_name index entries",
                gameitems_path.display()
            )));
        }
    }
    let mut indexes_updated = vec!["gameitems.json".to_string()];
    if !index_has_entry {
        gameitems_array.push(serde_json::json!({"file_name": item_file}));
    }

    let mut images_value: Option<serde_json::Value> = None;
    let mut images_array: Option<&mut Vec<serde_json::Value>> = None;
    if images_path.exists() {
        let bytes = fs::read(&images_path)
            .with_context(|| format!("Cannot read {}", images_path.display()))?;
        images_value = Some(
            serde_json::from_slice(&bytes)
                .with_context(|| format!("{} is not valid JSON", images_path.display()))?,
        );
        if let Some(value) = images_value.as_mut() {
            images_array = Some(value.as_array_mut().ok_or_else(|| {
                Failure::Execution(anyhow::anyhow!(
                    "{} must be a JSON array",
                    images_path.display()
                ))
            })?);
        }
    } else if !texture_copies.is_empty() {
        images_value = Some(serde_json::Value::Array(Vec::new()));
        images_array = images_value.as_mut().and_then(|value| value.as_array_mut());
    }
    if !texture_copies.is_empty() {
        if let Some(array) = images_array.as_mut() {
            let mut existing_names: BTreeSet<String> = BTreeSet::new();
            for entry in array.iter() {
                if let Some(object) = entry.as_object() {
                    for key in ["name", "name_dedup", "internal_name", "jpeg_name"] {
                        if let Some(name) = object.get(key).and_then(|value| value.as_str())
                            && !name.is_empty()
                        {
                            existing_names.insert(name.to_ascii_lowercase());
                        }
                    }
                }
            }
            for copy in &texture_copies {
                if existing_names.insert(copy.catalog_name.to_ascii_lowercase()) {
                    array.push(serde_json::json!({
                        "name": copy.catalog_name,
                        "path": copy.destination,
                    }));
                }
            }
            indexes_updated.push("images.json".to_string());
        }
    }

    // Write all files. Existing trees never get modified outside --force.
    let gameitems_dir = options.out_dir.join("gameitems");
    fs::create_dir_all(&gameitems_dir)
        .with_context(|| format!("Cannot create {}", gameitems_dir.display()))?;
    write_output(
        &options.out_dir.join(&item_rel),
        &item_bytes,
        options.force,
        "primitive item",
    )?;
    write_output(
        &options.out_dir.join(&mesh_rel),
        mesh_bytes,
        options.force,
        "primitive mesh",
    )?;
    if !texture_copies.is_empty() {
        let images_dir = options.out_dir.join("images");
        fs::create_dir_all(&images_dir)
            .with_context(|| format!("Cannot create {}", images_dir.display()))?;
        for copy in &texture_copies {
            let source = resolved_sources
                .get(&copy.reference)
                .expect("texture copy source was resolved");
            let bytes = fs::read(source)
                .with_context(|| format!("Cannot read texture {}", source.display()))?;
            write_output(
                &options.out_dir.join(&copy.destination),
                &bytes,
                options.force,
                "texture image",
            )?;
        }
    }
    let gameitems_bytes =
        serde_json::to_vec_pretty(&gameitems_value).context("Cannot encode gameitems.json")?;
    fs::write(&gameitems_path, gameitems_bytes)
        .with_context(|| format!("Cannot write {}", gameitems_path.display()))?;
    if let Some(value) = images_value.as_ref()
        && !texture_copies.is_empty()
    {
        let images_bytes = serde_json::to_vec_pretty(value).context("Cannot encode images.json")?;
        fs::write(&images_path, images_bytes)
            .with_context(|| format!("Cannot write {}", images_path.display()))?;
    }

    if texture_copies.is_empty() {
        notes
            .push("no texture or atlas references were found; images/ was not written".to_string());
    }
    let exit_code = if findings.is_empty() { 0 } else { 3 };
    let status = if exit_code == 0 {
        "imported"
    } else {
        "imported_with_findings"
    };
    let report = ImportReport {
        schema_version: SCHEMA_VERSION,
        status: status.to_string(),
        exit_code,
        name: options.name.clone(),
        source: SourceFile {
            file: validation.file.clone(),
            bytes: validation.bytes,
            sha256: validation.sha256.clone(),
        },
        out_dir: options.out_dir.display().to_string(),
        coordinate_policy: CoordinatePolicy {
            source_to_vpx: "x=x_obj,y=y_obj,z=-z_obj".to_string(),
            tree_mesh_convention: "vpx_export_obj_right_handed".to_string(),
            note: "The sidecar tree OBJ keeps the exported right-handed convention; \
                   assembling reflects Z, flips V and reverses winding into VPX-native mesh space."
                .to_string(),
        },
        counts: validation.counts.clone(),
        bounds: Some(BoundsInfo {
            source: source_bounds.expect("valid OBJ has bounds"),
            vpx_local: bounds_info
                .as_ref()
                .map(|bounds| bounds.vpx_local.clone())
                .unwrap_or(Bounds {
                    min: [0.0; 3],
                    max: [0.0; 3],
                }),
        }),
        pivot: PivotInfo {
            source: options.pivot,
            position_vpx: [options.pivot[0], options.pivot[1], -options.pivot[2]],
        },
        transform: TransformInfo {
            size: options.size,
            rotation_degrees: options.rotation,
        },
        texture_references: all_references.into_iter().collect(),
        generated: Some(GeneratedInfo {
            item_json: item_rel,
            mesh: mesh_rel,
            mesh_file_name: mesh_file,
            images: texture_copies,
            indexes_updated,
        }),
        bore: bore_info.take(),
        findings,
        notes,
    };
    Ok(report)
}

/// Entry point for
/// `--primitive-import <file.obj> --name <name> --out-dir <tree> [--textures <dir>]
/// [--pivot x,y,z] [--size <f>] [--rot x,y,z] [--scale x,y,z]
/// [--bore radius,length[,axis]] [--force] [--json]`.
pub fn cli(args: Vec<OsString>) -> u8 {
    let options = match parse(args) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("VPX_PRIMITIVE_IMPORT_INVALID_INPUT: {message}");
            return 2;
        }
    };
    if let Err(message) = validate_options(&options) {
        eprintln!("VPX_PRIMITIVE_IMPORT_INVALID_INPUT: {message}");
        return 2;
    }
    let report = match import(&options) {
        Ok(report) => report,
        Err(Failure::Invalid(message)) => {
            eprintln!("VPX_PRIMITIVE_IMPORT_INVALID_INPUT: {message}");
            return 2;
        }
        Err(Failure::Execution(error)) => {
            eprintln!("VPX_PRIMITIVE_IMPORT_EXECUTION_ERROR: {error:#}");
            return 4;
        }
    };
    let text = match serde_json::to_string_pretty(&report) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("VPX_PRIMITIVE_IMPORT_OUTPUT_ERROR: {error}");
            return 4;
        }
    };
    println!("{text}");
    report.exit_code
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    const CUBE: &str = "o cube\nv 0 0 0\nv 2 0 0\nv 2 2 0\nv 0 2 0\nv 0 0 4\nv 2 0 4\nv 2 2 4\nv 0 2 4\n\
vt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nvn 0 0 1\n\
f 1/1/1 2/2/1 3/3/1\nf 1/1/1 3/3/1 4/4/1\n\
f 5/1/1 6/2/1 7/3/1\nf 5/1/1 7/3/1 8/4/1\n\
f 1/1/1 2/2/1 6/3/1\nf 1/1/1 6/3/1 5/4/1\n\
f 2/1/1 3/2/1 7/3/1\nf 2/1/1 7/3/1 6/4/1\n\
f 3/1/1 4/2/1 8/3/1\nf 3/1/1 8/3/1 7/4/1\n\
f 4/1/1 1/2/1 5/3/1\nf 4/1/1 5/3/1 8/4/1\n";

    fn write(path: &Path, text: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, text).unwrap();
    }

    fn tree(dir: &Path) {
        write(
            &dir.join("gameitems.json"),
            &serde_json::to_string_pretty(&serde_json::json!([])).unwrap(),
        );
        write(
            &dir.join("images.json"),
            &serde_json::to_string_pretty(&serde_json::json!([])).unwrap(),
        );
        fs::create_dir_all(dir.join("gameitems")).unwrap();
        fs::create_dir_all(dir.join("images")).unwrap();
    }

    fn args(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    fn parse_vertices(obj: &str) -> Vec<[f32; 3]> {
        obj.lines()
            .filter_map(|line| line.strip_prefix("v "))
            .map(|line| {
                let parts: Vec<f32> = line
                    .split_whitespace()
                    .map(|part| part.parse().unwrap())
                    .collect();
                [parts[0], parts[1], parts[2]]
            })
            .collect()
    }

    #[test]
    fn import_generates_json_mesh_textures_and_indexes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let source = dir.path().join("src");
        write(&source.join("part.obj"), CUBE);
        write(&source.join("part.json"), r#"{"image":"atlas.png"}"#);
        fs::write(source.join("atlas.png"), b"png-data")?;
        let out = dir.path().join("tree");
        fs::create_dir_all(&out)?;
        tree(&out);

        let code = cli(args(&[
            source.join("part.obj").to_str().unwrap(),
            "--name",
            "ImportedPart",
            "--out-dir",
            out.to_str().unwrap(),
            "--textures",
            source.to_str().unwrap(),
            "--pivot",
            "1,1,2",
            "--size",
            "2",
            "--rot",
            "10,20,30",
            "--json",
        ]));
        assert_eq!(code, 0);

        let item_path = out.join("gameitems/Primitive.ImportedPart.json");
        let item: serde_json::Value = serde_json::from_slice(&fs::read(&item_path)?)?;
        let primitive = &item["Primitive"];
        assert_eq!(primitive["name"], "ImportedPart");
        assert_eq!(primitive["use_3d_mesh"], true);
        assert_eq!(primitive["mesh_file_name"], "Primitive.ImportedPart.obj");
        assert_eq!(
            primitive["position"],
            serde_json::json!({"x": 1.0, "y": 1.0, "z": -2.0})
        );
        assert_eq!(
            primitive["size"],
            serde_json::json!({"x": 2.0, "y": 2.0, "z": 2.0})
        );
        assert_eq!(
            primitive["rot_and_tra"],
            serde_json::json!([10.0, 20.0, 30.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0])
        );
        assert_eq!(primitive["image"], "atlas");
        assert_eq!(primitive["is_visible"], true);
        assert_eq!(primitive["is_collidable"], true);
        let parsed: GameItemEnum = serde_json::from_value(item)?;
        assert!(matches!(parsed, GameItemEnum::Primitive(_)));

        let mesh_path = out.join("gameitems/Primitive.ImportedPart.obj");
        let mesh = fs::read_to_string(&mesh_path)?;
        assert!(mesh.contains("o ImportedPart\n"));
        let vertices = parse_vertices(&mesh);
        assert_eq!(vertices[0], [-1.0, -1.0, -2.0]);
        assert_eq!(vertices[6], [1.0, 1.0, 2.0]);
        assert_eq!(vertices.len(), 8);

        assert_eq!(
            fs::read(out.join("images/atlas.png"))?,
            b"png-data".to_vec()
        );
        let gameitems: serde_json::Value =
            serde_json::from_slice(&fs::read(out.join("gameitems.json"))?)?;
        assert_eq!(
            gameitems,
            serde_json::json!([{"file_name": "Primitive.ImportedPart.json"}])
        );
        let images: serde_json::Value =
            serde_json::from_slice(&fs::read(out.join("images.json"))?)?;
        assert_eq!(images[0]["name"], "atlas");
        assert_eq!(images[0]["path"], "images/atlas.png");
        Ok(())
    }

    #[test]
    fn report_contains_bounds_pivot_counts_and_is_deterministic() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let source = dir.path().join("src");
        write(&source.join("part.obj"), CUBE);
        let out = dir.path().join("tree");
        fs::create_dir_all(&out)?;
        tree(&out);
        let run_args = args(&[
            source.join("part.obj").to_str().unwrap(),
            "--name",
            "BoundsPart",
            "--out-dir",
            out.to_str().unwrap(),
            "--pivot",
            "1,1,2",
            "--force",
        ]);
        let options = parse(run_args.clone()).map_err(|e| anyhow::anyhow!(e))?;
        let first = import(&options).map_err(|_| anyhow::anyhow!("import failed"))?;
        let text_one = serde_json::to_string(&first)?;
        assert_eq!(first.exit_code, 0);
        assert_eq!(first.counts.vertices, 8);
        assert_eq!(first.counts.faces, 12);
        assert_eq!(first.counts.triangles, 12);
        let bounds = first.bounds.as_ref().unwrap();
        assert_eq!(bounds.source.min, [0.0, 0.0, 0.0]);
        assert_eq!(bounds.source.max, [2.0, 2.0, 4.0]);
        assert_eq!(bounds.vpx_local.min, [-1.0, -1.0, -2.0]);
        assert_eq!(bounds.vpx_local.max, [1.0, 1.0, 2.0]);
        assert_eq!(first.pivot.source, [1.0, 1.0, 2.0]);
        assert_eq!(first.pivot.position_vpx, [1.0, 1.0, -2.0]);
        assert_eq!(
            first.generated.as_ref().unwrap().mesh,
            "gameitems/Primitive.BoundsPart.obj"
        );

        let second = import(&options).map_err(|_| anyhow::anyhow!("import failed"))?;
        assert_eq!(text_one, serde_json::to_string(&second)?);
        Ok(())
    }

    #[test]
    fn no_clobber_refuses_existing_outputs_until_force() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let source = dir.path().join("part.obj");
        write(&source, CUBE);
        let out = dir.path().join("tree");
        fs::create_dir_all(&out)?;
        tree(&out);
        let base = args(&[
            source.to_str().unwrap(),
            "--name",
            "ClobberPart",
            "--out-dir",
            out.to_str().unwrap(),
        ]);
        assert_eq!(cli(base.clone()), 0);
        let item_path = out.join("gameitems/Primitive.ClobberPart.json");
        let before = fs::read(&item_path)?;
        let before_items = fs::read(out.join("gameitems.json"))?;
        assert_eq!(cli(base.clone()), 2);
        assert_eq!(fs::read(&item_path)?, before);
        assert_eq!(fs::read(out.join("gameitems.json"))?, before_items);

        let mut forced = base.clone();
        forced.push(OsString::from("--force"));
        forced.push(OsString::from("--size"));
        forced.push(OsString::from("3"));
        assert_eq!(cli(forced), 0);
        let after: serde_json::Value = serde_json::from_slice(&fs::read(&item_path)?)?;
        assert_eq!(
            after["Primitive"]["size"],
            serde_json::json!({"x": 3.0, "y": 3.0, "z": 3.0})
        );
        let index: serde_json::Value =
            serde_json::from_slice(&fs::read(out.join("gameitems.json"))?)?;
        assert_eq!(index.as_array().unwrap().len(), 1);
        Ok(())
    }

    #[test]
    fn bore_reports_clear_intrusion_and_missing_geometry() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let source = dir.path().join("part.obj");
        write(&source, CUBE);
        let out = dir.path().join("tree");
        fs::create_dir_all(&out)?;
        tree(&out);

        // Intruding bore: cube spans -1..1 around pivot (1,1,2), radius 2 catches vertices at sqrt(2).
        let intrusion = args(&[
            source.to_str().unwrap(),
            "--name",
            "BoreIntrusion",
            "--out-dir",
            out.to_str().unwrap(),
            "--pivot",
            "1,1,2",
            "--bore",
            "2,4,z",
        ]);
        assert_eq!(cli(intrusion), 3);
        let report: ImportReport = {
            let options = parse(args(&[
                source.to_str().unwrap(),
                "--name",
                "BoreIntrusion",
                "--out-dir",
                out.to_str().unwrap(),
                "--pivot",
                "1,1,2",
                "--bore",
                "2,4,z",
                "--force",
            ]))
            .map_err(|e| anyhow::anyhow!(e))?;
            import(&options).map_err(|_| anyhow::anyhow!("import failed"))?
        };
        let bore = report.bore.as_ref().unwrap();
        assert!(!bore.clear);
        assert_eq!(bore.intrusion_vertices, 8);
        assert!(!bore.intrusion_sample.is_empty());
        assert!(
            report
                .findings
                .iter()
                .any(|finding| finding.code == "bore.intrusion")
        );

        // Clear bore: cube at 4..5 has vertices far from the origin bore axis.
        let far = dir.path().join("far.obj");
        write(
            &far,
            "o far\nv 4 4 -1\nv 5 4 -1\nv 5 5 -1\nv 4 5 -1\nv 4 4 1\nv 5 4 1\nv 5 5 1\nv 4 5 1\n\
vn 0 0 1\nf 1 2 3\nf 1 3 4\nf 5 6 7\nf 5 7 8\nf 1 2 6\nf 1 6 5\nf 2 3 7\nf 2 7 6\n\
f 3 4 8\nf 3 8 7\nf 4 1 5\nf 4 5 8\n",
        );
        let clear = args(&[
            far.to_str().unwrap(),
            "--name",
            "BoreClear",
            "--out-dir",
            out.to_str().unwrap(),
            "--bore",
            "1,2,z",
        ]);
        assert_eq!(cli(clear), 0);
        let options = parse(args(&[
            far.to_str().unwrap(),
            "--name",
            "BoreClear2",
            "--out-dir",
            out.to_str().unwrap(),
            "--bore",
            "1,2,z",
        ]))
        .map_err(|e| anyhow::anyhow!(e))?;
        let report = import(&options).map_err(|_| anyhow::anyhow!("import failed"))?;
        let bore = report.bore.as_ref().unwrap();
        assert!(bore.clear);
        assert_eq!(bore.intrusion_vertices, 0);
        assert_eq!(bore.vertices_checked, 8);
        assert_eq!(report.exit_code, 0);
        Ok(())
    }

    #[test]
    fn invalid_obj_and_missing_texture_leave_tree_unchanged() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let out = dir.path().join("tree");
        fs::create_dir_all(&out)?;
        tree(&out);
        let before = fs::read(out.join("gameitems.json"))?;
        let bad = dir.path().join("bad.obj");
        write(&bad, "v 0 0 0\nv 1 0 0\nv 2 0 0\nf 1 2 3\n");
        assert_eq!(
            cli(args(&[
                bad.to_str().unwrap(),
                "--name",
                "BadPart",
                "--out-dir",
                out.to_str().unwrap(),
            ])),
            2
        );
        assert!(!out.join("gameitems/Primitive.BadPart.json").exists());
        assert_eq!(fs::read(out.join("gameitems.json"))?, before);

        let good = dir.path().join("good.obj");
        write(&good, CUBE);
        write(
            &dir.path().join("good.json"),
            r#"{"texture":"missing.png"}"#,
        );
        assert_eq!(
            cli(args(&[
                good.to_str().unwrap(),
                "--name",
                "MissingTex",
                "--out-dir",
                out.to_str().unwrap(),
            ])),
            2
        );
        assert!(!out.join("gameitems/Primitive.MissingTex.json").exists());
        assert_eq!(fs::read(out.join("gameitems.json"))?, before);
        Ok(())
    }
}
