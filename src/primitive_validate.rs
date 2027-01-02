//! Bounded Wavefront OBJ primitive-asset validation.
//!
//! Reads one OBJ file with explicit size/count limits, reports deterministic
//! mesh statistics (counts, bounds, size, pivot suggestion, degenerate faces
//! and open/non-manifold edges), and checks an optional sibling `<name>.json`
//! metadata file plus referenced textures/atlas images when available.
//!
//! Exit codes: `0` valid, `2` invalid input or invalid asset, `4` execution or
//! output error. Validation is structural only; it makes no runtime or
//! Visual Pinball rendering claim.
use anyhow::{Context, Result, bail};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Maximum OBJ file size read (8 MiB, matching the primitive mesh importer).
pub const MAX_BYTES: u64 = 8 * 1024 * 1024;
/// Maximum sibling metadata JSON size read.
pub const MAX_METADATA_BYTES: u64 = 1024 * 1024;
const MAX_VERTICES: usize = 131_072;
const MAX_UVS: usize = 131_072;
const MAX_NORMALS: usize = 131_072;
const MAX_FACES: usize = 262_144;
const MAX_FACE_CORNERS: usize = 256;
const MAX_LINE_BYTES: usize = 4096;
const MAX_COORD: f32 = 1_000_000.0;
const DEGENERATE_AREA_SQ: f64 = 1e-12;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Issue {
    pub code: String,
    pub severity: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
}

impl Issue {
    fn error(code: &str, message: impl Into<String>, line: Option<usize>) -> Self {
        Self {
            code: code.to_string(),
            severity: "error".to_string(),
            message: message.into(),
            line,
        }
    }

    fn warning(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            severity: "warning".to_string(),
            message: message.into(),
            line: None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct Counts {
    pub vertices: usize,
    pub faces: usize,
    pub triangles: usize,
    pub face_corners: usize,
    pub normals: usize,
    pub uvs: usize,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Bounds {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PivotSuggestion {
    /// Bounding-box center in OBJ coordinates.
    pub center: [f32; 3],
    /// Bounding-box center resting on the mesh minimum Z.
    pub base_center: [f32; 3],
    /// Translation that moves the bounding-box center to the origin.
    pub translation_to_origin: [f32; 3],
    pub policy: String,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct TopologySummary {
    pub degenerate_faces: usize,
    pub open_edges: usize,
    pub non_manifold_edges: usize,
    pub unique_edges: usize,
    pub closed: bool,
    pub valid_indices: bool,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct MetadataInfo {
    pub present: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub valid: bool,
    pub texture_references: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TextureCheck {
    pub reference: String,
    pub exists: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TextureInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub directory: Option<String>,
    pub references: Vec<TextureCheck>,
    pub missing: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Report {
    pub schema_version: u32,
    pub file: String,
    pub bytes: u64,
    pub sha256: String,
    pub valid: bool,
    pub counts: Counts,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bounds: Option<Bounds>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<[f32; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub center: Option<[f32; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pivot_suggestion: Option<PivotSuggestion>,
    pub topology: TopologySummary,
    pub metadata: MetadataInfo,
    pub textures: TextureInfo,
    pub issues: Vec<Issue>,
}

impl Report {
    fn has_errors(&self) -> bool {
        self.issues.iter().any(|issue| issue.severity == "error")
    }
}

fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct GeometryCorner {
    pub vertex: usize,
    pub uv: Option<usize>,
    pub normal: Option<usize>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ObjGeometry {
    pub positions: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub faces: Vec<Vec<GeometryCorner>>,
    pub face_corners: usize,
    pub degenerate_faces: usize,
}

impl ObjGeometry {
    pub(crate) fn face_vertex_indices(&self) -> Vec<Vec<usize>> {
        self.faces
            .iter()
            .map(|face| face.iter().map(|corner| corner.vertex).collect())
            .collect()
    }
}
fn values<const N: usize>(fields: &[&str], line_no: usize) -> Result<[f32; N], Issue> {
    if fields.len() != N {
        return Err(Issue::error(
            "obj-component-count",
            format!("expected {N} numeric components, found {}", fields.len()),
            Some(line_no),
        ));
    }
    let mut result = [0.0f32; N];
    for (index, field) in fields.iter().enumerate() {
        let value = field.parse::<f32>().map_err(|_| {
            Issue::error(
                "obj-number",
                format!("invalid number '{field}'"),
                Some(line_no),
            )
        })?;
        if !value.is_finite() || value.abs() > MAX_COORD {
            return Err(Issue::error(
                "obj-number-range",
                format!("component '{field}' is not finite or exceeds the coordinate bound"),
                Some(line_no),
            ));
        }
        result[index] = value;
    }
    Ok(result)
}

fn resolve_index(token: &str, len: usize, line_no: usize) -> Result<usize, Issue> {
    let parsed = token.parse::<isize>().map_err(|_| {
        Issue::error(
            "obj-index",
            format!("invalid OBJ index '{token}'"),
            Some(line_no),
        )
    })?;
    if parsed == 0 {
        return Err(Issue::error(
            "obj-index",
            "OBJ index 0 is invalid",
            Some(line_no),
        ));
    }
    let resolved = if parsed > 0 {
        parsed - 1
    } else {
        len as isize + parsed
    };
    if resolved < 0 || resolved >= len as isize {
        return Err(Issue::error(
            "obj-index-range",
            format!("OBJ index '{token}' is out of range for {len} declared entries"),
            Some(line_no),
        ));
    }
    Ok(resolved as usize)
}

fn parse_corner(
    token: &str,
    positions: usize,
    uvs: usize,
    normals: usize,
    line_no: usize,
) -> Result<GeometryCorner, Issue> {
    let fields: Vec<&str> = token.split('/').collect();
    if fields.is_empty() || fields.len() > 3 || fields[0].is_empty() {
        return Err(Issue::error(
            "obj-face-corner",
            format!("invalid OBJ face corner '{token}'"),
            Some(line_no),
        ));
    }
    let vertex = resolve_index(fields[0], positions, line_no)?;
    let uv = if fields.len() >= 2 && !fields[1].is_empty() {
        Some(resolve_index(fields[1], uvs, line_no)?)
    } else {
        None
    };
    let normal = if fields.len() == 3 && !fields[2].is_empty() {
        Some(resolve_index(fields[2], normals, line_no)?)
    } else {
        None
    };
    Ok(GeometryCorner { vertex, uv, normal })
}

fn triangle_is_degenerate(a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> bool {
    let u = [
        f64::from(b[0]) - f64::from(a[0]),
        f64::from(b[1]) - f64::from(a[1]),
        f64::from(b[2]) - f64::from(a[2]),
    ];
    let v = [
        f64::from(c[0]) - f64::from(a[0]),
        f64::from(c[1]) - f64::from(a[1]),
        f64::from(c[2]) - f64::from(a[2]),
    ];
    let cross = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    cross.iter().map(|value| value * value).sum::<f64>() <= DEGENERATE_AREA_SQ
}

pub(crate) fn parse_geometry(bytes: &[u8]) -> Result<ObjGeometry, Issue> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| Issue::error("obj-encoding", "OBJ must be UTF-8 text", None))?;
    let mut positions = Vec::<[f32; 3]>::new();
    let mut uvs = Vec::<[f32; 3]>::new();
    let mut normals = Vec::<[f32; 3]>::new();
    let mut faces = Vec::<Vec<GeometryCorner>>::new();
    let mut face_corners = 0usize;
    let mut degenerate_faces = 0usize;
    for (line_index, line) in text.lines().enumerate() {
        let line_no = line_index + 1;
        if line.len() > MAX_LINE_BYTES {
            return Err(Issue::error(
                "obj-line-too-long",
                format!("line exceeds the {MAX_LINE_BYTES} byte bound"),
                Some(line_no),
            ));
        }
        let code = line.split('#').next().unwrap_or("");
        let mut fields = code.split_ascii_whitespace();
        let Some(kind) = fields.next() else {
            continue;
        };
        let args: Vec<&str> = fields.collect();
        match kind {
            "v" => {
                if positions.len() >= MAX_VERTICES {
                    return Err(Issue::error(
                        "obj-too-many-vertices",
                        format!("more than {MAX_VERTICES} vertices"),
                        Some(line_no),
                    ));
                }
                // Accept an optional homogeneous w component after x y z.
                if args.len() == 4 {
                    let mut xyz = [0.0f32; 3];
                    let parsed: [f32; 4] = values(&args, line_no)?;
                    xyz.copy_from_slice(&parsed[..3]);
                    positions.push(xyz);
                } else {
                    positions.push(values(&args, line_no)?);
                }
            }
            "vt" => {
                if uvs.len() >= MAX_UVS {
                    return Err(Issue::error(
                        "obj-too-many-uvs",
                        format!("more than {MAX_UVS} UV coordinates"),
                        Some(line_no),
                    ));
                }
                if !(1..=3).contains(&args.len()) {
                    return Err(Issue::error(
                        "obj-component-count",
                        "vt expects 1 to 3 components",
                        Some(line_no),
                    ));
                }
                let mut parsed = [0.0f32; 3];
                for (index, field) in args.iter().enumerate() {
                    let value = field.parse::<f32>().map_err(|_| {
                        Issue::error(
                            "obj-number",
                            format!("invalid number '{field}'"),
                            Some(line_no),
                        )
                    })?;
                    if !value.is_finite() || value.abs() > MAX_COORD {
                        return Err(Issue::error(
                            "obj-number-range",
                            format!(
                                "component '{field}' is not finite or exceeds the coordinate bound"
                            ),
                            Some(line_no),
                        ));
                    }
                    parsed[index] = value;
                }
                uvs.push(parsed);
            }
            "vn" => {
                if normals.len() >= MAX_NORMALS {
                    return Err(Issue::error(
                        "obj-too-many-normals",
                        format!("more than {MAX_NORMALS} normals"),
                        Some(line_no),
                    ));
                }
                let normal: [f32; 3] = values(&args, line_no)?;
                normals.push(normal);
            }
            "f" => {
                if faces.len() >= MAX_FACES {
                    return Err(Issue::error(
                        "obj-too-many-faces",
                        format!("more than {MAX_FACES} faces"),
                        Some(line_no),
                    ));
                }
                if args.len() < 3 || args.len() > MAX_FACE_CORNERS {
                    return Err(Issue::error(
                        "obj-face-size",
                        format!(
                            "faces need 3 to {MAX_FACE_CORNERS} corners, found {}",
                            args.len()
                        ),
                        Some(line_no),
                    ));
                }
                let mut corners = Vec::with_capacity(args.len());
                for token in &args {
                    corners.push(parse_corner(
                        token,
                        positions.len(),
                        uvs.len(),
                        normals.len(),
                        line_no,
                    )?);
                }
                face_corners += corners.len();
                for i in 1..corners.len() - 1 {
                    if triangle_is_degenerate(
                        positions[corners[0].vertex],
                        positions[corners[i].vertex],
                        positions[corners[i + 1].vertex],
                    ) {
                        degenerate_faces += 1;
                    }
                }
                faces.push(corners);
            }
            "o" | "g" | "s" | "usemtl" | "mtllib" => {
                // Metadata directives are accepted and do not affect mesh counts.
            }
            other => {
                return Err(Issue::error(
                    "obj-unsupported-directive",
                    format!("unsupported OBJ directive '{other}'"),
                    Some(line_no),
                ));
            }
        }
    }
    if positions.is_empty() {
        return Err(Issue::error("obj-empty", "OBJ declares no vertices", None));
    }
    if faces.is_empty() {
        return Err(Issue::error("obj-no-faces", "OBJ declares no faces", None));
    }
    Ok(ObjGeometry {
        positions,
        uvs,
        normals,
        faces,
        face_corners,
        degenerate_faces,
    })
}

fn topology(faces: &[Vec<usize>]) -> TopologySummary {
    let mut edges: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    for face in faces {
        let len = face.len();
        for i in 0..len {
            let a = face[i];
            let b = face[(i + 1) % len];
            let key = (a.min(b), a.max(b));
            *edges.entry(key).or_insert(0) += 1;
        }
    }
    let open_edges = edges.values().filter(|count| **count == 1).count();
    let non_manifold_edges = edges.values().filter(|count| **count > 2).count();
    TopologySummary {
        degenerate_faces: 0,
        open_edges,
        non_manifold_edges,
        unique_edges: edges.len(),
        closed: open_edges == 0 && non_manifold_edges == 0,
        valid_indices: true,
    }
}

/// Checks whether a string extracted from metadata looks like a texture or
/// atlas file reference rather than a mode/description value.
fn looks_like_reference(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.len() > 512 {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return false;
    }
    if trimmed.contains('/') || trimmed.contains('\\') {
        return true;
    }
    let extension = lower.rsplit_once('.').map(|(_, ext)| ext);
    matches!(
        extension,
        Some("png" | "jpg" | "jpeg" | "bmp" | "tga" | "webp" | "exr" | "dds" | "ktx" | "ktx2")
    )
}

fn collect_string_references(value: &serde_json::Value, out: &mut BTreeSet<String>) {
    match value {
        serde_json::Value::String(text) => {
            if looks_like_reference(text) {
                out.insert(text.trim().to_string());
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                collect_string_references(item, out);
            }
        }
        serde_json::Value::Object(map) => {
            for (key, child) in map {
                let lower = key.to_ascii_lowercase();
                let texture_key = lower.contains("texture")
                    || lower.contains("atlas")
                    || lower.ends_with("_map")
                    || matches!(
                        lower.as_str(),
                        "map" | "image" | "images" | "diffuse" | "albedo"
                    )
                    || lower.starts_with("map_");
                if texture_key {
                    collect_all_reference_strings(child, out);
                } else {
                    collect_string_references(child, out);
                }
            }
        }
        _ => {}
    }
}

fn collect_all_reference_strings(value: &serde_json::Value, out: &mut BTreeSet<String>) {
    match value {
        serde_json::Value::String(text) => {
            if looks_like_reference(text) {
                out.insert(text.trim().to_string());
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                collect_all_reference_strings(item, out);
            }
        }
        serde_json::Value::Object(map) => {
            for child in map.values() {
                collect_all_reference_strings(child, out);
            }
        }
        _ => {}
    }
}

pub(crate) fn resolve_reference(
    reference: &str,
    texture_dir: Option<&Path>,
    obj_dir: &Path,
) -> Option<PathBuf> {
    let path = Path::new(reference);
    if path.is_absolute() {
        return path.is_file().then(|| path.to_path_buf());
    }
    let mut candidates = Vec::new();
    if let Some(directory) = texture_dir {
        candidates.push(directory.join(path));
        if let Some(name) = path.file_name() {
            candidates.push(directory.join(name));
        }
    }
    candidates.push(obj_dir.join(path));
    if let Some(name) = path.file_name() {
        candidates.push(obj_dir.join(name));
    }
    candidates.into_iter().find(|candidate| candidate.is_file())
}

/// Validates one OBJ primitive asset and its optional metadata/texture links.
pub fn validate(obj_path: &Path, texture_dir: Option<&Path>) -> Result<Report> {
    let metadata = std::fs::metadata(obj_path)
        .with_context(|| format!("Cannot read {}", obj_path.display()))?;
    if !metadata.is_file() {
        bail!("{} is not a file", obj_path.display());
    }
    if metadata.len() > MAX_BYTES {
        bail!("OBJ file exceeds the {MAX_BYTES} byte bound");
    }
    let bytes =
        std::fs::read(obj_path).with_context(|| format!("Cannot read {}", obj_path.display()))?;
    if bytes.len() as u64 > MAX_BYTES {
        bail!("OBJ file exceeds the {MAX_BYTES} byte bound");
    }
    let obj_dir = obj_path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = obj_path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut issues: Vec<Issue> = Vec::new();
    let mut metadata_info = MetadataInfo::default();
    let mut references: BTreeSet<String> = BTreeSet::new();
    let metadata_path = obj_path.with_extension("json");
    if metadata_path.is_file() {
        metadata_info.present = true;
        metadata_info.path = metadata_path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        let meta = std::fs::metadata(&metadata_path)
            .with_context(|| format!("Cannot read metadata {}", metadata_path.display()))?;
        if meta.len() > MAX_METADATA_BYTES {
            metadata_info.valid = false;
            issues.push(Issue::error(
                "metadata-too-large",
                format!("metadata exceeds the {MAX_METADATA_BYTES} byte bound"),
                None,
            ));
        } else {
            let meta_bytes = std::fs::read(&metadata_path)
                .with_context(|| format!("Cannot read metadata {}", metadata_path.display()))?;
            match serde_json::from_slice::<serde_json::Value>(&meta_bytes) {
                Ok(value) => {
                    metadata_info.valid = true;
                    collect_string_references(&value, &mut references);
                }
                Err(error) => {
                    metadata_info.valid = false;
                    issues.push(Issue::error(
                        "metadata-invalid-json",
                        format!("metadata is not valid JSON: {error}"),
                        None,
                    ));
                }
            }
        }
    }

    let parsed = match parse_geometry(&bytes) {
        Ok(parsed) => Some(parsed),
        Err(issue) => {
            issues.push(issue);
            None
        }
    };

    let mut counts = Counts::default();
    let mut bounds = None;
    let mut size = None;
    let mut center = None;
    let mut pivot_suggestion = None;
    let mut topology_summary = TopologySummary::default();
    let mut topology_valid = true;
    if let Some(parsed) = &parsed {
        counts = Counts {
            vertices: parsed.positions.len(),
            faces: parsed.faces.len(),
            triangles: parsed
                .faces
                .iter()
                .map(|face| face.len().saturating_sub(2))
                .sum(),
            face_corners: parsed.face_corners,
            normals: parsed.normals.len(),
            uvs: parsed.uvs.len(),
        };
        let mut min = parsed.positions[0];
        let mut max = parsed.positions[0];
        for point in &parsed.positions {
            for axis in 0..3 {
                min[axis] = min[axis].min(point[axis]);
                max[axis] = max[axis].max(point[axis]);
            }
        }
        let center_value = [
            (min[0] + max[0]) / 2.0,
            (min[1] + max[1]) / 2.0,
            (min[2] + max[2]) / 2.0,
        ];
        let size_value = [max[0] - min[0], max[1] - min[1], max[2] - min[2]];
        bounds = Some(Bounds { min, max });
        size = Some(size_value);
        center = Some(center_value);
        pivot_suggestion = Some(PivotSuggestion {
            center: center_value,
            base_center: [center_value[0], center_value[1], min[2]],
            translation_to_origin: [-center_value[0], -center_value[1], -center_value[2]],
            policy: "bounding_box_center".to_string(),
        });
        topology_valid = true;
        topology_summary = topology(&parsed.face_vertex_indices());
        topology_summary.degenerate_faces = parsed.degenerate_faces;
        topology_summary.valid_indices = topology_valid;
        if parsed.degenerate_faces > 0 {
            issues.push(Issue::error(
                "degenerate-faces",
                format!(
                    "{} degenerate triangle(s) detected",
                    parsed.degenerate_faces
                ),
                None,
            ));
        }
        if topology_summary.open_edges > 0 {
            issues.push(Issue::warning(
                "open-edges",
                format!(
                    "{} boundary edge(s): mesh is an open surface",
                    topology_summary.open_edges
                ),
            ));
        }
        if topology_summary.non_manifold_edges > 0 {
            issues.push(Issue::warning(
                "non-manifold-edges",
                format!(
                    "{} edge(s) shared by more than two faces",
                    topology_summary.non_manifold_edges
                ),
            ));
        }
    }
    if !topology_valid {
        topology_summary.valid_indices = false;
    }

    metadata_info.texture_references = references.iter().cloned().collect();
    let mut texture_checks = Vec::new();
    let mut missing = Vec::new();
    for reference in &references {
        let resolved = resolve_reference(reference, texture_dir, obj_dir);
        let exists = resolved.is_some();
        if !exists {
            missing.push(reference.clone());
            issues.push(Issue::error(
                "texture-missing",
                format!("referenced texture or atlas image '{reference}' was not found"),
                None,
            ));
        }
        texture_checks.push(TextureCheck {
            reference: reference.clone(),
            exists,
            resolved: resolved.map(|path| path.display().to_string()),
        });
    }
    let texture_info = TextureInfo {
        directory: texture_dir.map(|path| path.display().to_string()),
        references: texture_checks,
        missing,
    };

    let mut report = Report {
        schema_version: 1,
        file: file_name,
        bytes: bytes.len() as u64,
        sha256: sha256(&bytes),
        valid: true,
        counts,
        bounds,
        size,
        center,
        pivot_suggestion,
        topology: topology_summary,
        metadata: metadata_info,
        textures: texture_info,
        issues,
    };
    report.valid = !report.has_errors();
    Ok(report)
}

struct Options {
    obj: PathBuf,
    textures: Option<PathBuf>,
    _json: bool,
}

fn parse(args: Vec<std::ffi::OsString>) -> Result<Options> {
    let mut args = args.into_iter();
    let mut obj = None;
    let mut textures = None;
    let mut json = false;
    while let Some(value) = args.next() {
        let text = value
            .into_string()
            .map_err(|_| anyhow::anyhow!("arguments must be Unicode"))?;
        let mut next = |name: &str| -> Result<String> {
            args.next()
                .and_then(|value| value.into_string().ok())
                .ok_or_else(|| anyhow::anyhow!("{name} requires a value"))
        };
        match text.as_str() {
            "--textures" => {
                if textures
                    .replace(PathBuf::from(next("--textures")?))
                    .is_some()
                {
                    bail!("--textures may be supplied once");
                }
            }
            "--json" => json = true,
            other if other.starts_with("--") => bail!("unknown option {other}"),
            other => {
                if obj.replace(PathBuf::from(other)).is_some() {
                    bail!("exactly one OBJ path is accepted");
                }
            }
        }
    }
    Ok(Options {
        obj: obj.ok_or_else(|| anyhow::anyhow!("an OBJ path is required"))?,
        textures,
        _json: json,
    })
}

/// Entry point for `--primitive-validate <obj> [--textures <dir>] [--json]`.
/// Returns `0` valid, `2` invalid input/asset, `4` execution/output error.
pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    let options = match parse(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_PRIMITIVE_VALIDATE_INVALID_INPUT: {error}");
            return 2;
        }
    };
    if !options.obj.is_file() {
        eprintln!(
            "VPX_PRIMITIVE_VALIDATE_INVALID_INPUT: {} is not a readable file",
            options.obj.display()
        );
        return 2;
    }
    if let Ok(metadata) = std::fs::metadata(&options.obj)
        && metadata.len() > MAX_BYTES
    {
        eprintln!(
            "VPX_PRIMITIVE_VALIDATE_INVALID_INPUT: OBJ file exceeds the {MAX_BYTES} byte bound"
        );
        return 2;
    }
    if let Some(textures) = &options.textures
        && !textures.is_dir()
    {
        eprintln!(
            "VPX_PRIMITIVE_VALIDATE_INVALID_INPUT: --textures {} is not a directory",
            textures.display()
        );
        return 2;
    }
    let report = match validate(&options.obj, options.textures.as_deref()) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("VPX_PRIMITIVE_VALIDATE_EXECUTION_ERROR: {error:#}");
            return 4;
        }
    };
    let text = match serde_json::to_string_pretty(&report) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("VPX_PRIMITIVE_VALIDATE_OUTPUT_ERROR: {error}");
            return 4;
        }
    };
    println!("{text}");
    if report.valid { 0 } else { 2 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, text: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, text).expect("write");
        path
    }

    const TRIANGLE: &str =
        "v 0 0 0\nv 2 0 0\nv 0 3 4\nvt 0 0\nvt 1 0\nvt 0 1\nvn 0 0 1\nf 1/1/1 2/2/1 3/3/1\n";

    #[test]
    fn valid_obj_reports_counts_bounds_pivot_and_is_deterministic() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let obj = write(dir.path(), "part.obj", TRIANGLE);
        std::fs::write(dir.path().join("part.json"), r#"{"texture":"tex.png"}"#)?;
        std::fs::write(dir.path().join("tex.png"), b"not decoded")?;
        let report = validate(&obj, Some(dir.path()))?;
        assert!(report.valid, "{report:?}");
        assert_eq!(report.counts.vertices, 3);
        assert_eq!(report.counts.faces, 1);
        assert_eq!(report.counts.triangles, 1);
        assert_eq!(report.counts.normals, 1);
        assert_eq!(report.counts.uvs, 3);
        let bounds = report.bounds.as_ref().unwrap();
        assert_eq!(bounds.min, [0.0, 0.0, 0.0]);
        assert_eq!(bounds.max, [2.0, 3.0, 4.0]);
        assert_eq!(report.size, Some([2.0, 3.0, 4.0]));
        assert_eq!(report.center, Some([1.0, 1.5, 2.0]));
        let pivot = report.pivot_suggestion.as_ref().unwrap();
        assert_eq!(pivot.translation_to_origin, [-1.0, -1.5, -2.0]);
        assert_eq!(pivot.base_center, [1.0, 1.5, 0.0]);
        assert_eq!(report.topology.degenerate_faces, 0);
        assert_eq!(report.topology.open_edges, 3);
        assert_eq!(report.metadata.texture_references, vec!["tex.png"]);
        assert!(report.textures.references[0].exists);
        assert!(report.textures.missing.is_empty());
        let first = serde_json::to_string(&report)?;
        let second = serde_json::to_string(&validate(&obj, Some(dir.path()))?)?;
        assert_eq!(first, second);
        Ok(())
    }

    #[test]
    fn malformed_or_degenerate_obj_is_invalid() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let bad = write(
            dir.path(),
            "bad.obj",
            "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1/1 2/1 3/1\n",
        );
        let report = validate(&bad, None)?;
        assert!(!report.valid);
        assert!(
            report
                .issues
                .iter()
                .any(|issue| issue.code == "obj-index-range")
        );
        assert!(report.bounds.is_none());

        let flat = write(
            dir.path(),
            "flat.obj",
            "v 0 0 0\nv 1 0 0\nv 2 0 0\nf 1 2 3\n",
        );
        let report = validate(&flat, None)?;
        assert!(!report.valid);
        assert_eq!(report.topology.degenerate_faces, 1);
        assert!(
            report
                .issues
                .iter()
                .any(|issue| issue.code == "degenerate-faces")
        );
        Ok(())
    }

    #[test]
    fn missing_texture_and_invalid_metadata_are_reported() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let obj = write(dir.path(), "part.obj", TRIANGLE);
        std::fs::write(
            dir.path().join("part.json"),
            r#"{"atlas":{"image":"missing.png"}}"#,
        )?;
        let textures = dir.path().join("textures");
        std::fs::create_dir(&textures)?;
        let report = validate(&obj, Some(&textures))?;
        assert!(!report.valid);
        assert_eq!(report.metadata.texture_references, vec!["missing.png"]);
        assert_eq!(report.textures.missing, vec!["missing.png"]);
        assert!(
            report
                .issues
                .iter()
                .any(|issue| issue.code == "texture-missing")
        );

        std::fs::write(dir.path().join("part.json"), "{ not json")?;
        let report = validate(&obj, None)?;
        assert!(!report.valid);
        assert!(
            report
                .issues
                .iter()
                .any(|issue| issue.code == "metadata-invalid-json")
        );
        Ok(())
    }

    #[test]
    fn cli_exit_codes_reflect_validity() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let good = write(dir.path(), "good.obj", TRIANGLE);
        let args = vec![good.into_os_string(), "--json".into()];
        assert_eq!(cli(args), 0);
        let bad = write(dir.path(), "bad.obj", "not an obj\n");
        let args = vec![bad.into_os_string(), "--json".into()];
        assert_eq!(cli(args), 2);
        let args = vec![dir.path().join("missing.obj").into_os_string()];
        assert_eq!(cli(args), 2);
        Ok(())
    }
}
