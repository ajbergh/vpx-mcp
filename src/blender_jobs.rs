//! Phase 09 (Blender slice): typed background Blender jobs with asset receipts.
//!
//! A job is a small typed description of one generated visual asset — an
//! extruded plastic (`plastic_extrusion`) or a swept wire (`wire_sweep`) — in
//! VPX coordinates. The coordinator writes one deterministic Blender Python
//! script into a fresh run directory, runs Blender headless
//! (`--background --factory-startup --python`), and validates the mesh Blender
//! wrote with the repository's own mesh asset loader before it reports an
//! asset receipt.
//!
//! Nothing here opens or writes a table: a generated visual cannot change the
//! collision or hardware manifests, and the receipt says so.
use crate::{change_plan, mesh_asset};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const MAX_REQUEST_BYTES: u64 = 256 * 1024;
const MAX_CONTOUR_POINTS: usize = 256;
const MAX_CENTERLINE_POINTS: usize = 512;
const MAX_SIDES: u32 = 32;
/// `mesh_asset` refuses anything above 8 MiB, so a job cannot beat that.
const MAX_MESH_BYTES: u64 = 8 * 1024 * 1024;
const MAX_TRIANGLES_CEILING: usize = 100_000;
const DEFAULT_TIMEOUT_SECONDS: u64 = 180;
const MAX_TIMEOUT_SECONDS: u64 = 900;
const DIMENSION_TOLERANCE_VPU: f64 = 1.0;
const DEFAULT_SIDES: u32 = 8;
pub const SCRIPT_FILE: &str = "job.py";
pub const MESH_FILE: &str = "mesh.obj";
pub const LOG_FILE: &str = "blender.log";
const VERSION_MARKER: &str = "VPX_BLENDER_VERSION";
const DONE_MARKER: &str = "VPX_JOB_DONE";

/// A typed background job request.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub schema_version: u32,
    pub job_id: String,
    /// The geometry to generate; its `kind` is the job kind.
    pub geometry: Geometry,
    /// Who the generated asset is credited to.
    #[serde(default)]
    pub attribution: Option<String>,
    /// Licence of the generated asset.
    #[serde(default)]
    pub license: Option<String>,
    /// Pin of the catalog snapshot the job was derived from, when any.
    #[serde(default)]
    pub catalog: Option<CatalogPin>,
    #[serde(default = "default_max_triangles")]
    pub max_triangles: usize,
    #[serde(default)]
    pub expect: Option<Expect>,
    /// Mirror the generated geometry across the YZ plane (x -> -x).
    #[serde(default)]
    pub mirror: bool,
    #[serde(default = "default_timeout_seconds")]
    pub timeout_seconds: u64,
}

fn default_max_triangles() -> usize {
    12_000
}

fn default_timeout_seconds() -> u64 {
    DEFAULT_TIMEOUT_SECONDS
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Geometry {
    /// A 2D contour in playfield VPU, extruded up by `thickness` VPU.
    PlasticExtrusion {
        contour: Vec<[f64; 2]>,
        thickness: f64,
        /// Texture coordinates per VPU; defaults to 1/64.
        #[serde(default)]
        uv_scale: Option<f64>,
    },
    /// A circular section swept along a 3D centreline.
    WireSweep {
        centerline: Vec<[f64; 3]>,
        radius: f64,
        #[serde(default)]
        sides: Option<u32>,
    },
    /// A neutral box stand-in for an optional visual that is not available.
    NeutralProxy {
        size: [f64; 3],
        #[serde(default)]
        origin: Option<[f64; 3]>,
    },
}

impl Geometry {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::PlasticExtrusion { .. } => "plastic_extrusion",
            Self::WireSweep { .. } => "wire_sweep",
            Self::NeutralProxy { .. } => "neutral_proxy",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogPin {
    pub id: String,
    pub pinned_at: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Expect {
    /// Bounding-box extents the generated mesh must have, in VPU.
    #[serde(default)]
    pub size: Option<[f64; 3]>,
    /// Lower corner of the generated mesh in VPX coordinates.
    #[serde(default)]
    pub origin: Option<[f64; 3]>,
}

#[derive(Debug, Serialize)]
pub struct Issue {
    pub code: &'static str,
    pub message: String,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub schema_version: u32,
    /// `generated` when the mesh was produced and every check passed, else
    /// `blocked`.
    pub status: &'static str,
    pub job_id: String,
    pub kind: &'static str,
    pub blender: BlenderReport,
    pub script: Option<ScriptReport>,
    pub output: Option<OutputReport>,
    pub mirror: bool,
    pub attribution: Option<String>,
    pub license: Option<String>,
    pub catalog: Option<CatalogPin>,
    pub issues: Vec<Issue>,
    /// The coordinator never opens a table, so collision and hardware stay as
    /// built.
    pub collision_unchanged: bool,
    pub note: &'static str,
}

#[derive(Debug, Serialize)]
pub struct BlenderReport {
    /// Path of the Blender executable the job used, when one was resolved.
    pub executable: Option<String>,
    /// Version string reported by the script (`bpy.app.version_string`).
    pub version: Option<String>,
    /// Jobs always run `--background --factory-startup`.
    pub headless: bool,
}

#[derive(Debug, Serialize)]
pub struct ScriptReport {
    pub file: String,
    pub sha256: String,
    pub bytes: u64,
}

#[derive(Debug, Serialize)]
pub struct OutputReport {
    pub file: String,
    pub sha256: String,
    pub bytes: u64,
    pub vertices: usize,
    pub triangles: usize,
    pub vpx_min: [f32; 3],
    pub vpx_max: [f32; 3],
    pub size: [f64; 3],
    /// Signed volume of the closed mesh; positive means outward winding.
    pub signed_volume: f64,
    /// `outward` when the signed volume is positive, `inverted` when it is
    /// negative and `open` when the mesh is too flat to tell.
    pub winding: &'static str,
    /// Texture-coordinate hygiene of the generated mesh.
    pub uv: UvReport,
    pub coordinate_policy: String,
}

#[derive(Debug, Serialize)]
pub struct UvReport {
    /// Mesh edges whose two faces disagree about the texture coordinates at a
    /// shared position, i.e. the UV seams of the mesh.
    pub seam_edges: usize,
    /// Triangles that collapse to zero area in texture space.
    pub degenerate_triangles: usize,
}

const DEFAULT_UV_SCALE: f64 = 1.0 / 64.0;

/// Validates a request; every failure here is invalid input (exit code 2).
pub fn validate(request: &Request) -> Result<()> {
    if request.schema_version != 1 {
        bail!("unsupported job schema_version {}", request.schema_version);
    }
    let id = request.job_id.trim();
    if id.is_empty() || id.len() > 128 {
        bail!("job_id must be between 1 and 128 characters");
    }
    if !id
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
    {
        bail!("job_id may only use letters, digits, '.', '_' and '-'");
    }
    if request.max_triangles == 0 || request.max_triangles > MAX_TRIANGLES_CEILING {
        bail!("max_triangles must be between 1 and {MAX_TRIANGLES_CEILING}");
    }
    if request.timeout_seconds == 0 || request.timeout_seconds > MAX_TIMEOUT_SECONDS {
        bail!("timeout_seconds must be between 1 and {MAX_TIMEOUT_SECONDS}");
    }
    for (label, text) in [
        ("attribution", request.attribution.as_deref()),
        ("license", request.license.as_deref()),
    ] {
        if text.is_some_and(|value| value.trim().is_empty() || value.len() > 256) {
            bail!("{label} must be between 1 and 256 characters when given");
        }
    }
    if let Some(expect) = &request.expect {
        if let Some(size) = expect.size
            && size.iter().any(|value| !value.is_finite() || *value < 0.0)
        {
            bail!("expect.size must be finite and not negative");
        }
        if let Some(origin) = expect.origin
            && origin.iter().any(|value| !value.is_finite())
        {
            bail!("expect.origin must be finite");
        }
    }
    match &request.geometry {
        Geometry::PlasticExtrusion {
            contour,
            thickness,
            uv_scale,
        } => {
            if contour.len() < 3 || contour.len() > MAX_CONTOUR_POINTS {
                bail!(
                    "a plastic contour needs between 3 and {MAX_CONTOUR_POINTS} points, got {}",
                    contour.len()
                );
            }
            if contour
                .iter()
                .any(|[x, y]| !x.is_finite() || !y.is_finite())
            {
                bail!("contour points must be finite");
            }
            let area = polygon_area(contour).abs();
            if area < 1.0 {
                bail!("the contour is degenerate: its area is {area:.3} VPU^2, below 1 VPU^2");
            }
            if !thickness.is_finite() || !(0.1..=200.0).contains(thickness) {
                bail!("thickness must be between 0.1 and 200 VPU");
            }
            let scale = uv_scale.unwrap_or(DEFAULT_UV_SCALE);
            if !scale.is_finite() || scale <= 0.0 {
                bail!("uv_scale must be a positive number");
            }
        }
        Geometry::WireSweep {
            centerline,
            radius,
            sides,
        } => {
            if centerline.len() < 2 || centerline.len() > MAX_CENTERLINE_POINTS {
                bail!(
                    "a wire centreline needs between 2 and {MAX_CENTERLINE_POINTS} points, got {}",
                    centerline.len()
                );
            }
            if centerline
                .iter()
                .any(|point| point.iter().any(|value| !value.is_finite()))
            {
                bail!("centreline points must be finite");
            }
            for pair in centerline.windows(2) {
                if distance(pair[0], pair[1]) < 0.5 {
                    bail!("centreline segments must be at least 0.5 VPU long");
                }
            }
            if !radius.is_finite() || !(0.1..=50.0).contains(radius) {
                bail!("radius must be between 0.1 and 50 VPU");
            }
            let sides = sides.unwrap_or(DEFAULT_SIDES);
            if !(3..=MAX_SIDES).contains(&sides) {
                bail!("sides must be between 3 and {MAX_SIDES}");
            }
        }
        Geometry::NeutralProxy { size, origin } => {
            if size
                .iter()
                .any(|value| !value.is_finite() || !(0.5..=2000.0).contains(value))
            {
                bail!("a neutral proxy needs a size of 0.5 to 2000 VPU on every axis");
            }
            if let Some(origin) = origin
                && origin.iter().any(|value| !value.is_finite())
            {
                bail!("proxy origin must be finite");
            }
        }
    }
    Ok(())
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2) + (b[2] - a[2]).powi(2)).sqrt()
}

/// Signed area of a closed 2D polygon (shoelace formula).
fn polygon_area(contour: &[[f64; 2]]) -> f64 {
    let mut sum = 0.0;
    for index in 0..contour.len() {
        let [x0, y0] = contour[index];
        let [x1, y1] = contour[(index + 1) % contour.len()];
        sum += x0 * y1 - x1 * y0;
    }
    sum / 2.0
}

/// The parameters the generated script needs, as one JSON document.
#[derive(Serialize)]
struct ScriptParams<'a> {
    job_id: &'a str,
    mirror: bool,
    geometry: &'a Geometry,
}

/// Deterministic Blender Python for one request: the same request always
/// produces byte-identical script text.
pub fn generate_script(request: &Request) -> Result<String> {
    let params = serde_json::to_string(&ScriptParams {
        job_id: request.job_id.trim(),
        mirror: request.mirror,
        geometry: &request.geometry,
    })?;
    if params.contains("'''") || params.contains('\r') {
        bail!("the job parameters cannot be embedded in the generated script");
    }
    Ok(format!("{SCRIPT_HEADER}{params}{SCRIPT_BODY}"))
}

const SCRIPT_HEADER: &str = r##"# Generated by vpx-mcp blender-jobs (schema 1). Deterministic for one request.
# Coordinates are VPX coordinates (x right, y down the playfield, z up). The
# exporter negates z because the repository's mesh loader reflects z again
# (the VPin OBJ convention), so the validated mesh comes back in VPX space.
import json
import math
import sys

import bmesh
import bpy

PARAMS = json.loads(r'''"##;

const SCRIPT_BODY: &str = r##"''')


def output_path():
    argv = sys.argv
    if "--" not in argv:
        raise SystemExit("no output path: pass it after --")
    rest = argv[argv.index("--") + 1 :]
    if not rest:
        raise SystemExit("no output path after --")
    return rest[0]


def orthonormal(tangent):
    tx, ty, tz = tangent
    if abs(tz) < 0.9:
        rx, ry, rz = 0.0, 0.0, 1.0
    else:
        rx, ry, rz = 1.0, 0.0, 0.0
    ux = ty * rz - tz * ry
    uy = tz * rx - tx * rz
    uz = tx * ry - ty * rx
    norm = math.sqrt(ux * ux + uy * uy + uz * uz) or 1.0
    ux, uy, uz = ux / norm, uy / norm, uz / norm
    vx = ty * uz - tz * uy
    vy = tz * ux - tx * uz
    vz = tx * uy - ty * ux
    return (ux, uy, uz), (vx, vy, vz)


def build_plastic(bm, contour, thickness, mirror):
    sign = -1.0 if mirror else 1.0
    verts = [bm.verts.new((sign * float(x), float(y), 0.0)) for x, y in contour]
    face = bm.faces.new(verts)
    extruded = bmesh.ops.extrude_face_region(bm, geom=[face])
    moved = [item for item in extruded["geom"] if isinstance(item, bmesh.types.BMVert)]
    bmesh.ops.translate(bm, verts=moved, vec=(0.0, 0.0, float(thickness)))


def build_wire(bm, centerline, radius, sides, mirror):
    sign = -1.0 if mirror else 1.0
    points = [(sign * float(x), float(y), float(z)) for x, y, z in centerline]
    rings = []
    for index, point in enumerate(points):
        if index == 0:
            a, c = points[0], points[1]
        elif index == len(points) - 1:
            a, c = points[-2], points[-1]
        else:
            a, c = points[index - 1], points[index + 1]
        dx, dy, dz = c[0] - a[0], c[1] - a[1], c[2] - a[2]
        length = math.sqrt(dx * dx + dy * dy + dz * dz) or 1.0
        u, v = orthonormal((dx / length, dy / length, dz / length))
        ring = []
        for step in range(sides):
            angle = 2.0 * math.pi * step / sides
            cu = math.cos(angle) * radius
            sv = math.sin(angle) * radius
            ring.append(
                bm.verts.new(
                    (
                        point[0] + u[0] * cu + v[0] * sv,
                        point[1] + u[1] * cu + v[1] * sv,
                        point[2] + u[2] * cu + v[2] * sv,
                    )
                )
            )
        rings.append(ring)
    for index in range(len(rings) - 1):
        ring, following = rings[index], rings[index + 1]
        for step in range(sides):
            nxt = (step + 1) % sides
            bm.faces.new((ring[step], ring[nxt], following[nxt], following[step]))
    bm.faces.new(list(reversed(rings[0])))
    bm.faces.new(rings[-1])


def build_proxy(bm, size, origin, mirror):
    sign = -1.0 if mirror else 1.0
    sx, sy, sz = float(size[0]), float(size[1]), float(size[2])
    ox, oy, oz = float(origin[0]), float(origin[1]), float(origin[2])
    created = bmesh.ops.create_cube(bm, size=1.0)
    verts = created["verts"]
    bmesh.ops.scale(bm, vec=(sign * sx, sy, sz), verts=verts)
    bmesh.ops.translate(
        bm, vec=(sign * (ox + sx / 2.0), oy + sy / 2.0, oz + sz / 2.0), verts=verts
    )


def finish(bm):
    bmesh.ops.triangulate(
        bm, faces=[face for face in bm.faces], quad_method="FIXED", ngon_method="EAR_CLIP"
    )
    bmesh.ops.recalc_face_normals(bm, faces=[face for face in bm.faces])
    bm.normal_update()


def position_key(co):
    return (round(co.x, 4), round(co.y, 4), round(-co.z, 4))


def normal_key(no):
    length = math.sqrt(no.x * no.x + no.y * no.y + no.z * no.z) or 1.0
    key = (round(no.x / length, 6), round(no.y / length, 6), round(-no.z / length, 6))
    norm = math.sqrt(key[0] ** 2 + key[1] ** 2 + key[2] ** 2) or 1.0
    return (key[0] / norm, key[1] / norm, key[2] / norm)


def uv_key(uv):
    return (round(uv[0], 4), round(uv[1], 4))


def write_obj(bm, path, uv_scale, name):
    layer = bm.loops.layers.uv.verify()
    triangles = []
    for face in bm.faces:
        normal = face.normal
        axis = max(range(3), key=lambda index: abs(normal[index]))
        corners = []
        for loop in face.loops:
            co = loop.vert.co
            if axis == 2:
                uv = (co.x * uv_scale, co.y * uv_scale)
            elif axis == 0:
                uv = (co.y * uv_scale, co.z * uv_scale)
            else:
                uv = (co.x * uv_scale, co.z * uv_scale)
            loop[layer].uv = uv
            corners.append((position_key(co), uv_key(uv), normal_key(normal)))
        corners.reverse()
        triangles.append(tuple(corners))
    # Blender's internal face order is not stable between runs, so sort the
    # triangles and number the vertices from that order: the same request then
    # produces byte-identical output and a stable digest.
    triangles.sort()

    positions, uvs, normals = {}, {}, {}
    v_lines, vt_lines, vn_lines, f_lines = [], [], [], []

    def number(table, lines, key, pattern):
        found = table.get(key)
        if found is None:
            found = len(table) + 1
            table[key] = found
            lines.append(pattern % key)
        return found

    for corners in triangles:
        parts = []
        for point, texel, normal in corners:
            parts.append(
                "%d/%d/%d"
                % (
                    number(positions, v_lines, point, "v %.4f %.4f %.4f"),
                    number(uvs, vt_lines, texel, "vt %.4f %.4f"),
                    number(normals, vn_lines, normal, "vn %.6f %.6f %.6f"),
                )
            )
        f_lines.append("f " + " ".join(parts))

    lines = ["# vpx-mcp blender job", "o %s" % name] + v_lines + vt_lines + vn_lines + f_lines
    with open(path, "w", encoding="utf-8", newline="\n") as handle:
        handle.write("\n".join(lines) + "\n")


def main():
    out = output_path()
    geometry = PARAMS["geometry"]
    kind = geometry["kind"]
    mirror = bool(PARAMS.get("mirror"))
    bm = bmesh.new()
    if kind == "plastic_extrusion":
        build_plastic(bm, geometry["contour"], geometry["thickness"], mirror)
        uv_scale = geometry.get("uv_scale") or (1.0 / 64.0)
    elif kind == "wire_sweep":
        sides = int(geometry.get("sides") or 8)
        build_wire(bm, geometry["centerline"], float(geometry["radius"]), sides, mirror)
        uv_scale = 1.0 / 16.0
    elif kind == "neutral_proxy":
        build_proxy(
            bm,
            geometry["size"],
            geometry.get("origin") or [0.0, 0.0, 0.0],
            mirror,
        )
        uv_scale = 1.0 / 64.0
    else:
        raise SystemExit("unsupported geometry kind: %s" % kind)
    finish(bm)
    write_obj(bm, out, float(uv_scale), PARAMS["job_id"])
    print("VPX_BLENDER_VERSION", bpy.app.version_string)
    print("VPX_JOB_DONE", len(bm.faces), "triangles", len(bm.verts), "vertices")
    bm.free()


main()
"##;

/// Outcome of one headless Blender run.
pub enum BlenderOutcome {
    Finished(String),
    TimedOut,
    Failed(String),
}

/// Runs a generated job script. Production uses [`ProcessBlender`]; tests
/// substitute their own implementation so CI needs no Blender.
pub trait Blender {
    fn executable(&self) -> Option<String>;
    fn run(&self, script: &Path, mesh: &Path, log: &Path, timeout: Duration) -> BlenderOutcome;
}

/// A real `blender --background --factory-startup --python <script> -- <mesh>`.
pub struct ProcessBlender {
    pub executable: PathBuf,
}

impl Blender for ProcessBlender {
    fn executable(&self) -> Option<String> {
        Some(self.executable.display().to_string())
    }

    fn run(&self, script: &Path, mesh: &Path, log: &Path, timeout: Duration) -> BlenderOutcome {
        let file = match fs::File::create(log) {
            Ok(file) => file,
            Err(error) => {
                return BlenderOutcome::Failed(format!("cannot write {}: {error}", log.display()));
            }
        };
        let clone = match file.try_clone() {
            Ok(clone) => clone,
            Err(error) => {
                return BlenderOutcome::Failed(format!("cannot share the log handle: {error}"));
            }
        };
        let mut child = match Command::new(&self.executable)
            .arg("--background")
            .arg("--factory-startup")
            .arg("--python")
            .arg(script)
            .arg("--")
            .arg(mesh)
            .stdin(Stdio::null())
            .stdout(Stdio::from(file))
            .stderr(Stdio::from(clone))
            .spawn()
        {
            Ok(child) => child,
            Err(error) => {
                return BlenderOutcome::Failed(format!(
                    "cannot start {}: {error}",
                    self.executable.display()
                ));
            }
        };
        let deadline = Instant::now() + timeout;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    let text = fs::read_to_string(log).unwrap_or_default();
                    if status.success() {
                        return BlenderOutcome::Finished(text);
                    }
                    return BlenderOutcome::Failed(format!("blender exited with {status}"));
                }
                Ok(None) => {}
                Err(error) => {
                    return BlenderOutcome::Failed(format!("cannot wait for blender: {error}"));
                }
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                return BlenderOutcome::TimedOut;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
    }
}

const NOTE: &str = "A typed background Blender job: one deterministic script runs headless and the generated mesh is validated by the repository's mesh asset loader. The job never opens a table, so the collision and hardware manifests are unchanged.";

/// Refuses to reuse a directory that already holds files, so a job can never
/// overwrite an earlier asset or receipt.
fn prepare_out_root(out_root: &Path) -> Result<()> {
    if out_root.exists() {
        if !out_root.is_dir() {
            bail!("output root {} is not a directory", out_root.display());
        }
        if fs::read_dir(out_root)?.next().is_some() {
            bail!(
                "output root {} is not empty; every job runs in a fresh directory",
                out_root.display()
            );
        }
    } else {
        fs::create_dir_all(out_root)
            .with_context(|| format!("cannot create {}", out_root.display()))?;
    }
    Ok(())
}

fn marker_value(log: &str, marker: &str) -> Option<String> {
    log.lines().find_map(|line| {
        let trimmed = line.trim();
        trimmed
            .strip_prefix(marker)
            .map(|rest| rest.trim().to_string())
            .filter(|value| !value.is_empty())
    })
}

/// Signed volume of the triangle soup, `None` when the buffers are malformed.
fn signed_volume(vertex_bytes: &[u8], index_bytes: &[u8]) -> Option<f64> {
    const VERTEX_STRIDE: usize = 32;
    if !vertex_bytes.len().is_multiple_of(VERTEX_STRIDE) || !index_bytes.len().is_multiple_of(6) {
        return None;
    }
    let count = vertex_bytes.len() / VERTEX_STRIDE;
    let position = |index: usize| -> Option<[f64; 3]> {
        if index >= count {
            return None;
        }
        let base = index * VERTEX_STRIDE;
        let read = |offset: usize| -> f64 {
            f32::from_le_bytes([
                vertex_bytes[base + offset],
                vertex_bytes[base + offset + 1],
                vertex_bytes[base + offset + 2],
                vertex_bytes[base + offset + 3],
            ]) as f64
        };
        Some([read(0), read(4), read(8)])
    };
    let mut volume = 0.0;
    for triangle in index_bytes.chunks_exact(6) {
        let i0 = u16::from_le_bytes([triangle[0], triangle[1]]) as usize;
        let i1 = u16::from_le_bytes([triangle[2], triangle[3]]) as usize;
        let i2 = u16::from_le_bytes([triangle[4], triangle[5]]) as usize;
        let (a, b, c) = (position(i0)?, position(i1)?, position(i2)?);
        let cross = [
            b[1] * c[2] - b[2] * c[1],
            b[2] * c[0] - b[0] * c[2],
            b[0] * c[1] - b[1] * c[0],
        ];
        volume += (a[0] * cross[0] + a[1] * cross[1] + a[2] * cross[2]) / 6.0;
    }
    Some(volume)
}

/// Runs one job: validate, write the script into a fresh directory, run Blender
/// headless, validate the mesh it wrote and report the asset receipt.
pub fn run_job(request: &Request, out_root: &Path, blender: &dyn Blender) -> Result<Report> {
    validate(request)?;
    prepare_out_root(out_root)?;
    let script_text = generate_script(request)?;
    let script_path = out_root.join(SCRIPT_FILE);
    fs::write(&script_path, script_text.as_bytes())
        .with_context(|| format!("cannot write {}", script_path.display()))?;
    let script = ScriptReport {
        file: SCRIPT_FILE.to_string(),
        sha256: change_plan::sha(script_text.as_bytes()),
        bytes: script_text.len() as u64,
    };
    let mut issues: Vec<Issue> = Vec::new();
    if request.attribution.is_none() {
        issues.push(Issue {
            code: "missing_attribution",
            message: "the generated asset has no attribution".into(),
        });
    }
    if request.license.is_none() {
        issues.push(Issue {
            code: "missing_license",
            message: "the generated asset has no licence".into(),
        });
    }
    let mesh_path = out_root.join(MESH_FILE);
    let log_path = out_root.join(LOG_FILE);
    let mut version = None;
    let mut output = None;
    if blender.executable().is_none() {
        issues.push(Issue {
            code: "missing_blender",
            message: "no Blender executable: pass --blender <path>, or set VPX_BLENDER_EXE or BLENDER_EXECUTABLE".into(),
        });
    } else {
        match blender.run(
            &script_path,
            &mesh_path,
            &log_path,
            Duration::from_secs(request.timeout_seconds),
        ) {
            BlenderOutcome::TimedOut => issues.push(Issue {
                code: "blender_timeout",
                message: format!(
                    "Blender did not finish within {} seconds",
                    request.timeout_seconds
                ),
            }),
            BlenderOutcome::Failed(message) => issues.push(Issue {
                code: "script_failed",
                message,
            }),
            BlenderOutcome::Finished(log) => {
                version = marker_value(&log, VERSION_MARKER);
                if !log.lines().any(|line| line.trim().starts_with(DONE_MARKER)) {
                    issues.push(Issue {
                        code: "script_failed",
                        message: "the job script exited without reaching its completion marker"
                            .into(),
                    });
                } else {
                    output = inspect_output(request, out_root, &mesh_path, &mut issues);
                }
            }
        }
    }
    let status = if issues.is_empty() {
        "generated"
    } else {
        "blocked"
    };
    Ok(Report {
        schema_version: 1,
        status,
        job_id: request.job_id.trim().to_string(),
        kind: request.geometry.kind(),
        blender: BlenderReport {
            executable: blender.executable(),
            version,
            headless: true,
        },
        script: Some(script),
        output,
        mirror: request.mirror,
        attribution: request.attribution.clone(),
        license: request.license.clone(),
        catalog: request.catalog.clone(),
        issues,
        collision_unchanged: true,
        note: NOTE,
    })
}

/// Texture-coordinate checks over the loaded mesh buffers. Positions are
/// compared by value (rounded to a thousandth of a VPU) because the loader
/// splits a position into one vertex per texture/normal combination.
fn uv_checks(vertex_bytes: &[u8], index_bytes: &[u8]) -> Option<UvReport> {
    use std::collections::{BTreeMap, BTreeSet};
    const VERTEX_STRIDE: usize = 32;
    if !vertex_bytes.len().is_multiple_of(VERTEX_STRIDE) || !index_bytes.len().is_multiple_of(6) {
        return None;
    }
    let count = vertex_bytes.len() / VERTEX_STRIDE;
    let read = |index: usize, offset: usize| -> Option<f32> {
        if index >= count {
            return None;
        }
        let base = index * VERTEX_STRIDE + offset;
        Some(f32::from_le_bytes([
            vertex_bytes[base],
            vertex_bytes[base + 1],
            vertex_bytes[base + 2],
            vertex_bytes[base + 3],
        ]))
    };
    let position = |index: usize| -> Option<(i64, i64, i64)> {
        let key = |offset: usize| -> Option<i64> {
            read(index, offset).map(|value| (f64::from(value) * 1000.0).round() as i64)
        };
        Some((key(0)?, key(4)?, key(8)?))
    };
    let texel = |index: usize| -> Option<(i64, i64)> {
        let key = |offset: usize| -> Option<i64> {
            read(index, offset).map(|value| (f64::from(value) * 10000.0).round() as i64)
        };
        Some((key(24)?, key(28)?))
    };
    let mut edges: BTreeMap<
        ((i64, i64, i64), (i64, i64, i64)),
        BTreeSet<((i64, i64), (i64, i64))>,
    > = BTreeMap::new();
    let mut degenerate = 0;
    for triangle in index_bytes.chunks_exact(6) {
        let indices = [
            u16::from_le_bytes([triangle[0], triangle[1]]) as usize,
            u16::from_le_bytes([triangle[2], triangle[3]]) as usize,
            u16::from_le_bytes([triangle[4], triangle[5]]) as usize,
        ];
        let mut points = [(0_i64, 0_i64, 0_i64); 3];
        let mut texels = [(0_i64, 0_i64); 3];
        for corner in 0..3 {
            points[corner] = position(indices[corner])?;
            texels[corner] = texel(indices[corner])?;
        }
        let area = (texels[1].0 - texels[0].0) as i128 * (texels[2].1 - texels[0].1) as i128
            - (texels[2].0 - texels[0].0) as i128 * (texels[1].1 - texels[0].1) as i128;
        if area == 0 {
            degenerate += 1;
        }
        for corner in 0..3 {
            let next = (corner + 1) % 3;
            let (a, b) = (points[corner], points[next]);
            let (ta, tb) = (texels[corner], texels[next]);
            if a <= b {
                edges.entry((a, b)).or_default().insert((ta, tb));
            } else {
                edges.entry((b, a)).or_default().insert((tb, ta));
            }
        }
    }
    let seam_edges = edges.values().filter(|seen| seen.len() > 1).count();
    Some(UvReport {
        seam_edges,
        degenerate_triangles: degenerate,
    })
}

/// Validates the mesh Blender wrote: size ceiling, mesh loader, triangle
/// budget, declared envelope, origin and winding.
fn inspect_output(
    request: &Request,
    out_root: &Path,
    mesh_path: &Path,
    issues: &mut Vec<Issue>,
) -> Option<OutputReport> {
    let metadata = match fs::metadata(mesh_path) {
        Ok(metadata) if metadata.is_file() => metadata,
        _ => {
            issues.push(Issue {
                code: "missing_output",
                message: format!("the job did not write {MESH_FILE}"),
            });
            return None;
        }
    };
    if metadata.len() == 0 || metadata.len() > MAX_MESH_BYTES {
        issues.push(Issue {
            code: "oversized_mesh",
            message: format!(
                "{MESH_FILE} is {} bytes; the ceiling is {MAX_MESH_BYTES} bytes",
                metadata.len()
            ),
        });
        return None;
    }
    let bytes = match fs::read(mesh_path) {
        Ok(bytes) => bytes,
        Err(_) => {
            issues.push(Issue {
                code: "missing_output",
                message: format!("the job did not write {MESH_FILE}"),
            });
            return None;
        }
    };
    let sha256 = change_plan::sha(&bytes);
    let mesh = match mesh_asset::load(out_root, MESH_FILE) {
        Ok(mesh) => mesh,
        Err(error) => {
            issues.push(Issue {
                code: "invalid_mesh",
                message: format!("the generated mesh was refused by the mesh loader: {error}"),
            });
            return None;
        }
    };
    let summary = mesh.summary;
    let size = [
        f64::from(summary.vpx_max[0]) - f64::from(summary.vpx_min[0]),
        f64::from(summary.vpx_max[1]) - f64::from(summary.vpx_min[1]),
        f64::from(summary.vpx_max[2]) - f64::from(summary.vpx_min[2]),
    ];
    if summary.triangles > request.max_triangles {
        issues.push(Issue {
            code: "oversized_mesh",
            message: format!(
                "the generated mesh has {} triangles, above the {} budget",
                summary.triangles, request.max_triangles
            ),
        });
    }
    if let Some(expect) = &request.expect {
        if let Some(wanted) = expect.size
            && (0..3).any(|axis| (wanted[axis] - size[axis]).abs() > DIMENSION_TOLERANCE_VPU)
        {
            issues.push(Issue {
                code: "bounds_mismatch",
                message: format!("the job expects size {wanted:?} but the mesh measures {size:?}"),
            });
        }
        if let Some(origin) = expect.origin
            && (0..3).any(|axis| {
                let measured = f64::from(summary.vpx_min[axis]);
                (origin[axis] - measured).abs() > DIMENSION_TOLERANCE_VPU
            })
        {
            issues.push(Issue {
                code: "origin_mismatch",
                message: format!(
                    "the job expects origin {origin:?} but the mesh starts at {:?}",
                    summary.vpx_min
                ),
            });
        }
    }
    let volume = signed_volume(&mesh.vertex_bytes, &mesh.index_bytes).unwrap_or(0.0);
    let winding = if volume > 0.5 {
        "outward"
    } else if volume < -0.5 {
        "inverted"
    } else {
        "open"
    };
    if winding == "inverted" {
        issues.push(Issue {
            code: "inverted_winding",
            message: format!(
                "the generated mesh is inside out: signed volume {volume:.3} VPU^3 (a mirrored transform would do this)"
            ),
        });
    }
    if winding == "open" {
        issues.push(Issue {
            code: "open_mesh",
            message: format!(
                "the generated mesh is not a closed solid: signed volume {volume:.3} VPU^3"
            ),
        });
    }
    let uv = uv_checks(&mesh.vertex_bytes, &mesh.index_bytes).unwrap_or(UvReport {
        seam_edges: 0,
        degenerate_triangles: 0,
    });
    if uv.degenerate_triangles > 0 {
        issues.push(Issue {
            code: "degenerate_uv",
            message: format!(
                "{} of {} triangles collapse to zero area in texture space",
                uv.degenerate_triangles, summary.triangles
            ),
        });
    }
    Some(OutputReport {
        file: MESH_FILE.to_string(),
        sha256,
        bytes: bytes.len() as u64,
        vertices: summary.vertices,
        triangles: summary.triangles,
        vpx_min: summary.vpx_min,
        vpx_max: summary.vpx_max,
        size,
        signed_volume: volume,
        winding,
        uv,
        coordinate_policy: summary.coordinate_policy,
    })
}

/// Used when no Blender executable was resolved: the job still produces a
/// report that names what is missing instead of failing to start.
pub struct AbsentBlender;

impl Blender for AbsentBlender {
    fn executable(&self) -> Option<String> {
        None
    }

    fn run(&self, _script: &Path, _mesh: &Path, _log: &Path, _timeout: Duration) -> BlenderOutcome {
        BlenderOutcome::Failed("no Blender executable".into())
    }
}

fn resolve_blender(explicit: Option<PathBuf>) -> Option<PathBuf> {
    let candidate = explicit
        .or_else(|| std::env::var_os("VPX_BLENDER_EXE").map(PathBuf::from))
        .or_else(|| std::env::var_os("BLENDER_EXECUTABLE").map(PathBuf::from))?;
    candidate.is_file().then_some(candidate)
}

fn parse_args(args: Vec<std::ffi::OsString>) -> Result<(PathBuf, PathBuf, Option<PathBuf>)> {
    let mut request: Option<PathBuf> = None;
    let mut out_root: Option<PathBuf> = None;
    let mut blender: Option<PathBuf> = None;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.to_string_lossy().as_ref() {
            "--blender-jobs" => {}
            "--request" => {
                request = Some(PathBuf::from(
                    args.next().context("--request needs a path")?,
                ))
            }
            "--out-root" => {
                out_root = Some(PathBuf::from(
                    args.next().context("--out-root needs a path")?,
                ))
            }
            "--blender" => {
                blender = Some(PathBuf::from(
                    args.next().context("--blender needs a path")?,
                ))
            }
            other => bail!("unexpected argument: {other}"),
        }
    }
    Ok((
        request.context("--request <job json> is required")?,
        out_root.context("--out-root <fresh directory> is required")?,
        blender,
    ))
}

pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    let (request_path, out_root, blender) = match parse_args(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_BLENDER_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let bytes = match fs::metadata(&request_path) {
        Ok(metadata) if metadata.len() <= MAX_REQUEST_BYTES => match fs::read(&request_path) {
            Ok(bytes) => bytes,
            Err(error) => {
                eprintln!("VPX_BLENDER_INVALID_INPUT: {error}");
                return 2;
            }
        },
        Ok(_) => {
            eprintln!("VPX_BLENDER_INVALID_INPUT: the request is larger than 256 KiB");
            return 2;
        }
        Err(error) => {
            eprintln!("VPX_BLENDER_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let request: Request = match serde_json::from_slice(&bytes) {
        Ok(request) => request,
        Err(error) => {
            eprintln!("VPX_BLENDER_INVALID_INPUT: {error}");
            return 2;
        }
    };
    if let Err(error) = validate(&request) {
        eprintln!("VPX_BLENDER_INVALID_INPUT: {error:#}");
        return 2;
    }
    let resolved = resolve_blender(blender);
    let runner = resolved.map(|executable| ProcessBlender { executable });
    let blender: &dyn Blender = match &runner {
        Some(runner) => runner,
        None => &AbsentBlender,
    };
    let report = match run_job(&request, &out_root, blender) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("VPX_BLENDER_INVALID_INPUT: {error:#}");
            return 2;
        }
    };
    let text = match serde_json::to_string_pretty(&report) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("VPX_BLENDER_OUTPUT_ERROR: {error}");
            return 4;
        }
    };
    let receipt = out_root.join("receipt.json");
    if let Err(error) = fs::write(&receipt, format!("{text}\n")) {
        eprintln!(
            "VPX_BLENDER_OUTPUT_ERROR: cannot write {}: {error}",
            receipt.display()
        );
        return 4;
    }
    println!("{text}");
    if report.status == "generated" { 0 } else { 3 }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Closed tetrahedron in OBJ coordinates. The loader reflects z and
    /// reverses winding, so this fixture is written the way the job exporter
    /// writes it and lands in VPX space as (0,0,0) (10,0,0) (0,10,0) (0,0,10)
    /// with outward winding and volume 1000/6.
    const TETRA_OBJ: &str = "o stub\n\
v 0.0000 0.0000 0.0000\n\
v 10.0000 0.0000 0.0000\n\
v 0.0000 10.0000 0.0000\n\
v 0.0000 0.0000 -10.0000\n\
vt 0.0000 0.0000\n\
vt 1.0000 0.0000\n\
vt 0.0000 1.0000\n\
vt 1.0000 1.0000\n\
vn 0.000000 0.000000 1.000000\n\
f 2/2/1 3/3/1 1/1/1\n\
f 4/4/1 2/2/1 1/1/1\n\
f 3/3/1 4/4/1 1/1/1\n\
f 4/4/1 3/3/1 2/2/1\n";

    struct StubBlender {
        mode: &'static str,
        mesh: String,
    }

    impl StubBlender {
        fn mesh(mesh: &str) -> Self {
            Self {
                mode: "mesh",
                mesh: mesh.to_string(),
            }
        }

        fn mode(mode: &'static str) -> Self {
            Self {
                mode,
                mesh: String::new(),
            }
        }
    }

    impl Blender for StubBlender {
        fn executable(&self) -> Option<String> {
            Some("stub-blender".into())
        }

        fn run(
            &self,
            _script: &Path,
            mesh: &Path,
            log: &Path,
            _timeout: Duration,
        ) -> BlenderOutcome {
            match self.mode {
                "timeout" => BlenderOutcome::TimedOut,
                "failed" => BlenderOutcome::Failed("stub exited with status 1".into()),
                "no_marker" => BlenderOutcome::Finished("VPX_BLENDER_VERSION 5.3.1\n".into()),
                "no_output" => BlenderOutcome::Finished(
                    "VPX_BLENDER_VERSION 5.3.1\nVPX_JOB_DONE 4 triangles 4 vertices\n".into(),
                ),
                _ => {
                    fs::write(mesh, &self.mesh).expect("stub mesh");
                    let text = "VPX_BLENDER_VERSION 5.3.1\nVPX_JOB_DONE 4 triangles 4 vertices\n";
                    fs::write(log, text).expect("stub log");
                    BlenderOutcome::Finished(text.into())
                }
            }
        }
    }

    fn plastic_request() -> Request {
        serde_json::from_value(serde_json::json!({
            "schema_version": 1,
            "job_id": "plastic.ramp_left",
            "attribution": "vpx-mcp design compiler",
            "license": "MIT",
            "geometry": {
                "kind": "plastic_extrusion",
                "contour": [[0.0, 0.0], [200.0, 0.0], [200.0, 300.0]],
                "thickness": 6.0
            },
            "max_triangles": 64
        }))
        .expect("request")
    }

    fn plastic_json() -> serde_json::Value {
        serde_json::json!({
            "schema_version": 1,
            "job_id": "plastic.ramp_left",
            "attribution": "vpx-mcp design compiler",
            "license": "MIT",
            "geometry": {
                "kind": "plastic_extrusion",
                "contour": [[0.0, 0.0], [200.0, 0.0], [200.0, 300.0]],
                "thickness": 6.0
            }
        })
    }

    #[test]
    fn a_valid_request_describes_a_deterministic_script() {
        let request = plastic_request();
        let first = generate_script(&request).expect("script");
        let second = generate_script(&request).expect("script");
        assert_eq!(first, second, "the same request yields the same script");
        assert!(!first.contains('\r'), "the script is LF only");
        assert!(first.contains("\"kind\":\"plastic_extrusion\""));
        assert!(first.contains("extrude_face_region"));
        assert!(first.contains("VPX_JOB_DONE"));
    }

    #[test]
    fn degenerate_or_oversized_requests_are_invalid_input() {
        let mutations: [fn(&mut serde_json::Value); 11] = [
            |value| value["schema_version"] = 2.into(),
            |value| value["job_id"] = "".into(),
            |value| value["job_id"] = "no spaces allowed".into(),
            |value| value["geometry"]["contour"] = serde_json::json!([[0.0, 0.0], [1.0, 1.0]]),
            |value| {
                value["geometry"]["contour"] =
                    serde_json::json!([[0.0, 0.0], [5.0, 0.0], [10.0, 0.0]])
            },
            |value| value["geometry"]["thickness"] = 0.0.into(),
            |value| value["geometry"]["thickness"] = 500.0.into(),
            |value| value["geometry"]["uv_scale"] = (-1.0).into(),
            |value| value["max_triangles"] = 0.into(),
            |value| value["timeout_seconds"] = 0.into(),
            |value| value["expect"] = serde_json::json!({"size": [-1.0, 2.0, 3.0]}),
        ];
        for mutate in mutations {
            let mut value = plastic_json();
            mutate(&mut value);
            let request: Request = serde_json::from_value(value.clone()).expect("parse");
            assert!(validate(&request).is_err(), "expected refusal for {value}");
        }
        for geometry in [
            serde_json::json!({"kind": "wire_sweep", "centerline": [[0.0, 0.0, 0.0]], "radius": 3.0}),
            serde_json::json!({"kind": "wire_sweep", "centerline": [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]], "radius": 3.0, "sides": 64}),
            serde_json::json!({"kind": "wire_sweep", "centerline": [[0.0, 0.0, 0.0], [0.1, 0.0, 0.0]], "radius": 3.0}),
            serde_json::json!({"kind": "wire_sweep", "centerline": [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]], "radius": 90.0}),
        ] {
            let request: Request = serde_json::from_value(serde_json::json!({
                "schema_version": 1,
                "job_id": "wire",
                "geometry": geometry
            }))
            .expect("parse");
            assert!(
                validate(&request).is_err(),
                "expected refusal for {geometry}"
            );
        }
    }

    #[test]
    fn a_generated_mesh_is_validated_and_reported() {
        let dir = tempfile::tempdir().expect("dir");
        let out = dir.path().join("run");
        let report = run_job(&plastic_request(), &out, &StubBlender::mesh(TETRA_OBJ)).expect("job");
        assert_eq!(
            report.status,
            "generated",
            "{:?}",
            report.issues.first().map(|issue| &issue.message)
        );
        assert!(report.issues.is_empty());
        let output = report.output.expect("output");
        assert_eq!(output.triangles, 4);
        assert_eq!(output.vertices, 4);
        assert_eq!(output.vpx_min, [0.0, 0.0, 0.0]);
        assert_eq!(output.vpx_max, [10.0, 10.0, 10.0]);
        assert_eq!(output.winding, "outward");
        assert!(
            (output.signed_volume - 1000.0 / 6.0).abs() < 0.01,
            "{}",
            output.signed_volume
        );
        assert_eq!(report.blender.version.as_deref(), Some("5.3.1"));
        assert!(report.collision_unchanged);
        assert!(out.join(SCRIPT_FILE).is_file());
    }

    #[test]
    fn a_wrong_envelope_and_an_inverted_mesh_are_reported() {
        let dir = tempfile::tempdir().expect("dir");
        // The stub writes a 10 VPU tetrahedron; ask for 40 VPU from x = 5.
        let mut value = plastic_json();
        value["expect"] =
            serde_json::json!({"size": [40.0, 40.0, 40.0], "origin": [5.0, 0.0, 0.0]});
        let request: Request = serde_json::from_value(value).expect("request");
        let report = run_job(
            &request,
            &dir.path().join("run"),
            &StubBlender::mesh(TETRA_OBJ),
        )
        .expect("job");
        assert_eq!(report.status, "blocked");
        for code in ["bounds_mismatch", "origin_mismatch"] {
            assert!(
                report.issues.iter().any(|issue| issue.code == code),
                "{code}"
            );
        }

        // Reversing every face turns the solid inside out.
        let inverted: String = TETRA_OBJ
            .lines()
            .map(|line| match line.strip_prefix("f ") {
                Some(rest) => {
                    let mut corners: Vec<&str> = rest.split_whitespace().collect();
                    corners.reverse();
                    format!("f {}\n", corners.join(" "))
                }
                None => format!("{line}\n"),
            })
            .collect();
        let report = run_job(
            &plastic_request(),
            &dir.path().join("run2"),
            &StubBlender::mesh(&inverted),
        )
        .expect("job");
        assert_eq!(report.status, "blocked");
        assert!(
            report
                .issues
                .iter()
                .any(|issue| issue.code == "inverted_winding"),
            "{:?}",
            report
                .issues
                .iter()
                .map(|issue| issue.code)
                .collect::<Vec<_>>()
        );
        let output = report.output.expect("output");
        assert_eq!(output.winding, "inverted");
        assert!(output.signed_volume < 0.0);
    }

    #[test]
    fn a_mesh_above_the_budget_or_not_a_mesh_is_reported() {
        let dir = tempfile::tempdir().expect("dir");
        let mut value = plastic_json();
        value["max_triangles"] = 2.into();
        let request: Request = serde_json::from_value(value).expect("request");
        let report = run_job(
            &request,
            &dir.path().join("run"),
            &StubBlender::mesh(TETRA_OBJ),
        )
        .expect("job");
        assert_eq!(report.status, "blocked");
        assert!(
            report
                .issues
                .iter()
                .any(|issue| issue.code == "oversized_mesh")
        );

        let report = run_job(
            &plastic_request(),
            &dir.path().join("run2"),
            &StubBlender::mesh("not an obj file at all\n"),
        )
        .expect("job");
        assert_eq!(report.status, "blocked");
        assert!(
            report
                .issues
                .iter()
                .any(|issue| issue.code == "invalid_mesh")
        );
        assert!(report.output.is_none());
    }

    #[test]
    fn missing_output_timeout_and_script_failures_are_named() {
        let cases = [
            (StubBlender::mode("no_output"), "missing_output"),
            (StubBlender::mode("timeout"), "blender_timeout"),
            (StubBlender::mode("failed"), "script_failed"),
            (StubBlender::mode("no_marker"), "script_failed"),
        ];
        for (index, (blender, code)) in cases.into_iter().enumerate() {
            let dir = tempfile::tempdir().expect("dir");
            let out = dir.path().join(format!("run{index}"));
            let report = run_job(&plastic_request(), &out, &blender).expect("job");
            assert_eq!(report.status, "blocked");
            assert!(
                report.issues.iter().any(|issue| issue.code == code),
                "expected {code}, got {:?}",
                report
                    .issues
                    .iter()
                    .map(|issue| issue.code)
                    .collect::<Vec<_>>()
            );
            assert!(report.output.is_none());
        }
    }

    #[test]
    fn the_missing_tool_and_missing_credit_are_reported() {
        let dir = tempfile::tempdir().expect("dir");
        let report =
            run_job(&plastic_request(), &dir.path().join("run"), &AbsentBlender).expect("job");
        assert_eq!(report.status, "blocked");
        assert!(
            report
                .issues
                .iter()
                .any(|issue| issue.code == "missing_blender")
        );

        let mut value = plastic_json();
        value["attribution"] = serde_json::Value::Null;
        value["license"] = serde_json::Value::Null;
        let request: Request = serde_json::from_value(value).expect("request");
        let report = run_job(
            &request,
            &dir.path().join("run2"),
            &StubBlender::mesh(TETRA_OBJ),
        )
        .expect("job");
        assert_eq!(report.status, "blocked");
        for code in ["missing_attribution", "missing_license"] {
            assert!(
                report.issues.iter().any(|issue| issue.code == code),
                "{code}"
            );
        }
    }

    #[test]
    fn a_neutral_proxy_and_its_uv_report_are_produced() {
        let dir = tempfile::tempdir().expect("dir");
        let request: Request = serde_json::from_value(serde_json::json!({
            "schema_version": 1,
            "job_id": "proxy.flasher_cap",
            "attribution": "vpx-mcp design compiler",
            "license": "MIT",
            "geometry": {"kind": "neutral_proxy", "size": [40.0, 30.0, 20.0], "origin": [100.0, 200.0, 10.0]},
            "expect": {"size": [40.0, 30.0, 20.0], "origin": [100.0, 200.0, 10.0]}
        }))
        .expect("request");
        let report = run_job(
            &request,
            &dir.path().join("run"),
            &StubBlender::mesh(TETRA_OBJ),
        )
        .expect("job");
        assert_eq!(report.kind, "neutral_proxy");
        // The stub writes the tetrahedron, so the envelope cannot match.
        assert!(
            report
                .issues
                .iter()
                .any(|issue| issue.code == "bounds_mismatch")
        );
        let output = report.output.expect("output");
        assert_eq!(output.uv.seam_edges, 0, "one UV per position has no seam");
        assert_eq!(output.uv.degenerate_triangles, 0);
        let script = generate_script(&request).expect("script");
        assert!(script.contains("neutral_proxy"));
        assert!(script.contains("create_cube"));
        // A proxy size of zero is refused before anything runs.
        let mut value = serde_json::to_value(&request).expect("json");
        value["geometry"]["size"] = serde_json::json!([0.0, 30.0, 20.0]);
        let bad: Request = serde_json::from_value(value).expect("parse");
        assert!(validate(&bad).is_err());
        assert_eq!(report.status, "blocked");
    }

    #[test]
    fn collapsed_texture_coordinates_are_reported() {
        let dir = tempfile::tempdir().expect("dir");
        let flat = TETRA_OBJ
            .replace("vt 1.0000 0.0000", "vt 0.0000 0.0000")
            .replace("vt 0.0000 1.0000", "vt 0.0000 0.0000")
            .replace("vt 1.0000 1.0000", "vt 0.0000 0.0000");
        let report = run_job(
            &plastic_request(),
            &dir.path().join("run"),
            &StubBlender::mesh(&flat),
        )
        .expect("job");
        assert_eq!(report.status, "blocked");
        assert!(
            report
                .issues
                .iter()
                .any(|issue| issue.code == "degenerate_uv"),
            "{:?}",
            report
                .issues
                .iter()
                .map(|issue| issue.code)
                .collect::<Vec<_>>()
        );
        let output = report.output.expect("output");
        assert_eq!(output.uv.degenerate_triangles, 4);
    }

    #[test]
    fn an_occupied_output_root_is_refused() {
        let dir = tempfile::tempdir().expect("dir");
        let out = dir.path().join("run");
        fs::create_dir_all(&out).expect("dir");
        fs::write(out.join("keep.txt"), "existing").expect("write");
        let error = run_job(&plastic_request(), &out, &StubBlender::mesh(TETRA_OBJ))
            .expect_err("must refuse");
        assert!(error.to_string().contains("not empty"), "{error}");
    }
}
