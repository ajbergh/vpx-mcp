//! Bounded, self-contained triangle OBJ and static glTF/GLB ingestion. No material libraries,
//! external paths, executable directives, or implicit triangulation.
use crate::{
    asset_plan,
    change_plan::{self, Fingerprint},
};
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::Read,
    path::Path,
};

const MAX_BYTES: u64 = 8 * 1024 * 1024;
const MAX_VERTICES: usize = 65535;
const MAX_FACES: usize = 100000;
const MAX_COORD: f32 = 10000.0;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Summary {
    pub path: String,
    pub fingerprint: Fingerprint,
    pub positions: usize,
    pub texture_coordinates: usize,
    pub normals: usize,
    pub vertices: usize,
    pub triangles: usize,
    pub vpx_min: [f32; 3],
    pub vpx_max: [f32; 3],
    pub vertex_bytes_sha256: String,
    pub index_bytes_sha256: String,
    pub coordinate_policy: String,
}
pub(crate) struct Mesh {
    pub summary: Summary,
    pub vertex_bytes: Vec<u8>,
    pub index_bytes: Vec<u8>,
}
fn extension(p: &Path) -> bool {
    p.extension().and_then(|s| s.to_str()).is_some_and(|s| {
        ["obj", "glb", "gltf"]
            .iter()
            .any(|ext| s.eq_ignore_ascii_case(ext))
    })
}
pub(crate) fn resolve(root: &Path, relative: &str) -> Result<std::path::PathBuf> {
    let path = asset_plan::resolve_file(root, relative)?;
    if !extension(Path::new(relative)) || !extension(&path) {
        bail!("Only rooted OBJ, GLB or glTF files supported");
    }
    Ok(path)
}
fn values<const N: usize>(fields: &[&str]) -> Result<[f32; N]> {
    if fields.len() != N {
        bail!("Unexpected OBJ component count");
    }
    let mut result = [0.0; N];
    for (i, s) in fields.iter().enumerate() {
        let v = s.parse::<f32>().context("Invalid OBJ number")?;
        if !v.is_finite() || v.abs() > MAX_COORD {
            bail!("OBJ component outside finite bounds");
        }
        result[i] = v;
    }
    Ok(result)
}
fn index(s: &str, len: usize) -> Result<usize> {
    // Require positive absolute references to already-declared data.
    let i = s
        .parse::<usize>()
        .context("Expected positive absolute OBJ index")?;
    if i == 0 || i > len {
        bail!("OBJ index out of range");
    }
    Ok(i - 1)
}
fn corner(s: &str, p: usize, t: usize, n: usize) -> Result<(usize, usize, usize)> {
    let fields: Vec<_> = s.split('/').collect();
    if fields.len() != 3 {
        bail!("Each OBJ corner must use v/vt/vn");
    }
    Ok((
        index(fields[0], p)?,
        index(fields[1], t)?,
        index(fields[2], n)?,
    ))
}
fn validate_triangle(a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> Result<()> {
    let u = std::array::from_fn::<_, 3, _>(|i| b[i] as f64 - a[i] as f64);
    let v = std::array::from_fn::<_, 3, _>(|i| c[i] as f64 - a[i] as f64);
    let cross = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    if cross.iter().map(|v| v * v).sum::<f64>() <= 1e-16 {
        bail!("Degenerate OBJ triangle");
    }
    Ok(())
}
fn parse(relative: &str, fp: Fingerprint, bytes: &[u8]) -> Result<Mesh> {
    parse_with_uv_policy(relative, fp, bytes, true)
}
fn parse_with_uv_policy(
    relative: &str,
    fp: Fingerprint,
    bytes: &[u8],
    flip_v: bool,
) -> Result<Mesh> {
    let text = std::str::from_utf8(bytes).context("OBJ must be UTF-8")?;
    let mut positions = Vec::<[f32; 3]>::new();
    let mut uv = Vec::<[f32; 2]>::new();
    let mut normals = Vec::<[f32; 3]>::new();
    let mut unique = BTreeMap::<(usize, usize, usize), u16>::new();
    let mut faces = BTreeSet::new();
    let mut vertex_bytes = Vec::new();
    let mut index_bytes = Vec::new();
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for (line_no, line) in text.lines().enumerate() {
        if line.len() > 4096 {
            bail!("OBJ line {} exceeds policy", line_no + 1);
        }
        let code = line.split('#').next().unwrap_or("");
        let mut fields = code.split_ascii_whitespace();
        let Some(kind) = fields.next() else {
            continue;
        };
        let args: Vec<_> = fields.collect();
        match kind {
            "v" => {
                if positions.len() >= MAX_VERTICES {
                    bail!("Too many positions");
                }
                positions.push(values(&args)?);
            }
            "vt" => {
                if uv.len() >= MAX_VERTICES {
                    bail!("Too many UV coordinates");
                }
                uv.push(values(&args)?);
            }
            "vn" => {
                if normals.len() >= MAX_VERTICES {
                    bail!("Too many normals");
                }
                let n: [f32; 3] = values(&args)?;
                let norm = n.iter().map(|v| (*v as f64).powi(2)).sum::<f64>().sqrt();
                if !(0.999..=1.001).contains(&norm) {
                    bail!("OBJ normals must already be unit length");
                }
                normals.push(n);
            }
            "o" | "g" | "s" => {
                if args.is_empty() {
                    bail!("Empty OBJ metadata directive");
                }
            }
            "f" => {
                if args.len() != 3 || faces.len() >= MAX_FACES {
                    bail!("Only bounded pre-triangulated OBJ faces supported");
                }
                let corners = [
                    corner(args[0], positions.len(), uv.len(), normals.len())?,
                    corner(args[1], positions.len(), uv.len(), normals.len())?,
                    corner(args[2], positions.len(), uv.len(), normals.len())?,
                ];
                validate_triangle(
                    positions[corners[0].0],
                    positions[corners[1].0],
                    positions[corners[2].0],
                )?;
                let mut key = [corners[0].0, corners[1].0, corners[2].0];
                key.sort_unstable();
                if !faces.insert(key) {
                    bail!("Duplicate geometric face");
                }
                // Match VPin OBJ convention: reflect Z, flip V and reverse
                // triangle winding. Deduplicate complete position/UV/normal tuples.
                for c in corners.into_iter().rev() {
                    let id = if let Some(id) = unique.get(&c) {
                        *id
                    } else {
                        if unique.len() >= MAX_VERTICES {
                            bail!("Too many expanded mesh vertices");
                        }
                        let id = u16::try_from(unique.len())?;
                        unique.insert(c, id);
                        let [x, y, z] = positions[c.0];
                        let [nx, ny, nz] = normals[c.2];
                        let [u, v] = uv[c.1];
                        let p = [x, y, -z];
                        for i in 0..3 {
                            min[i] = min[i].min(p[i]);
                            max[i] = max[i].max(p[i]);
                        }
                        for f in [x, y, -z, nx, ny, -nz, u, if flip_v { 1.0 - v } else { v }] {
                            vertex_bytes.extend(f.to_le_bytes());
                        }
                        id
                    };
                    index_bytes.extend(id.to_le_bytes());
                }
            }
            _ => bail!(
                "Unsupported OBJ directive at line {}: {}",
                line_no + 1,
                kind
            ),
        }
    }
    if faces.is_empty() || unique.len() < 3 {
        bail!("OBJ has no supported triangles");
    }
    let summary = Summary {
        path: relative.into(),
        fingerprint: fp,
        positions: positions.len(),
        texture_coordinates: uv.len(),
        normals: normals.len(),
        vertices: unique.len(),
        triangles: faces.len(),
        vpx_min: min,
        vpx_max: max,
        vertex_bytes_sha256: change_plan::sha(&vertex_bytes),
        index_bytes_sha256: change_plan::sha(&index_bytes),
        coordinate_policy: "obj_to_vpx_reflect_z_flip_v_reverse_winding".into(),
    };
    Ok(Mesh {
        summary,
        vertex_bytes,
        index_bytes,
    })
}

fn integer(v: &serde_json::Value) -> Result<usize> {
    Ok(usize::try_from(
        v.as_u64().context("Expected unsigned glTF integer")?,
    )?)
}
fn array<'a>(v: &'a serde_json::Value, key: &str) -> Result<&'a Vec<serde_json::Value>> {
    v[key].as_array().context("Missing glTF array")
}
fn only(v: &serde_json::Value, keys: &[&str]) -> Result<()> {
    if v.as_object()
        .context("Expected glTF object")?
        .keys()
        .any(|k| !keys.contains(&k.as_str()))
    {
        bail!("Unsupported glTF property");
    }
    Ok(())
}
fn u32_at(b: &[u8], i: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        b.get(i..i + 4)
            .context("Truncated GLB header")?
            .try_into()?,
    ))
}
fn base64(s: &str) -> Result<Vec<u8>> {
    let s = s
        .strip_prefix("data:application/octet-stream;base64,")
        .or_else(|| s.strip_prefix("data:application/gltf-buffer;base64,"))
        .context("Only embedded base64 buffers supported")?;
    if s.len() % 4 != 0 {
        bail!("Invalid base64 length");
    }
    let digit = |b: u8| -> Result<u8> {
        Ok(match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => bail!("Invalid base64 digit"),
        })
    };
    let mut out = Vec::new();
    for (i, c) in s.as_bytes().chunks_exact(4).enumerate() {
        let a = digit(c[0])?;
        let b = digit(c[1])?;
        out.push((a << 2) | (b >> 4));
        if c[2] == b'=' {
            if c[3] != b'=' || i + 1 != s.len() / 4 || b & 15 != 0 {
                bail!("Invalid base64 padding");
            }
        } else {
            let d = digit(c[2])?;
            out.push((b << 4) | (d >> 2));
            if c[3] == b'=' {
                if i + 1 != s.len() / 4 || d & 3 != 0 {
                    bail!("Invalid base64 padding");
                }
            } else {
                out.push((d << 6) | digit(c[3])?);
            }
        }
    }
    Ok(out)
}
fn accessor<'a>(
    doc: &serde_json::Value,
    bin: &'a [u8],
    id: usize,
    kind: &str,
    component: usize,
    width: usize,
    max: usize,
) -> Result<(&'a [u8], usize)> {
    let a = array(doc, "accessors")?
        .get(id)
        .context("Missing accessor")?;
    only(
        a,
        &[
            "bufferView",
            "byteOffset",
            "componentType",
            "count",
            "type",
            "min",
            "max",
            "name",
        ],
    )?;
    if a["type"].as_str() != Some(kind) || integer(&a["componentType"])? != component {
        bail!("Unsupported accessor type");
    }
    let n = integer(&a["count"])?;
    if n == 0 || n > max {
        bail!("Accessor count outside policy");
    }
    let view = array(doc, "bufferViews")?
        .get(integer(&a["bufferView"])?)
        .context("Missing buffer view")?;
    only(
        view,
        &[
            "buffer",
            "byteOffset",
            "byteLength",
            "target",
            "name",
            "byteStride",
        ],
    )?;
    if integer(&view["buffer"])? != 0 || view.get("byteStride").is_some() {
        bail!("Only packed single-buffer accessors supported");
    }
    let off = |v: &serde_json::Value| -> Result<usize> {
        if v.get("byteOffset").is_some() {
            integer(&v["byteOffset"])
        } else {
            Ok(0)
        }
    };
    let start = off(view)?;
    let length = integer(&view["byteLength"])?;
    let end = start.checked_add(length).context("Buffer view overflow")?;
    let data = bin.get(start..end).context("Buffer view outside buffer")?;
    let aoff = off(a)?;
    let size = n.checked_mul(width).context("Accessor overflow")?;
    let alignment = if component == 5123 { 2 } else { 4 };
    if start % alignment != 0 || aoff % alignment != 0 {
        bail!("Unaligned accessor");
    }
    Ok((
        data.get(aoff..aoff.checked_add(size).context("Accessor overflow")?)
            .context("Accessor outside view")?,
        n,
    ))
}
fn parse_gltf(relative: &str, fp: Fingerprint, bytes: &[u8]) -> Result<Mesh> {
    use std::fmt::Write as _;
    let glb = Path::new(relative)
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("glb"));
    let (json, embedded) = if glb {
        if bytes.get(..4) != Some(b"glTF".as_slice())
            || u32_at(bytes, 4)? != 2
            || u32_at(bytes, 8)? as usize != bytes.len()
        {
            bail!("Invalid GLB 2 header");
        }
        let n = u32_at(bytes, 12)? as usize;
        if n % 4 != 0 || u32_at(bytes, 16)? != 0x4e4f534a {
            bail!("Invalid GLB JSON chunk");
        }
        let end = 20usize.checked_add(n).context("GLB chunk overflow")?;
        let json = bytes.get(20..end).context("Truncated GLB JSON")?;
        let size = u32_at(bytes, end)? as usize;
        if size % 4 != 0
            || u32_at(bytes, end + 4)? != 0x004e4942
            || end.checked_add(8).and_then(|v| v.checked_add(size)) != Some(bytes.len())
        {
            bail!("Expected exactly one GLB BIN chunk");
        }
        (json, Some(&bytes[end + 8..]))
    } else {
        (bytes, None)
    };
    let doc: serde_json::Value = serde_json::from_slice(json)?;
    only(
        &doc,
        &[
            "asset",
            "buffers",
            "bufferViews",
            "accessors",
            "meshes",
            "nodes",
            "scenes",
            "scene",
        ],
    )?;
    only(
        &doc["asset"],
        &["version", "generator", "copyright", "minVersion"],
    )?;
    if doc["asset"]["version"].as_str() != Some("2.0")
        || doc["asset"]
            .get("minVersion")
            .is_some_and(|v| v.as_str() != Some("2.0"))
    {
        bail!("Only glTF 2.0 supported");
    }
    let buffers = array(&doc, "buffers")?;
    if buffers.len() != 1 {
        bail!("Exactly one buffer required");
    }
    let b = &buffers[0];
    only(b, &["byteLength", "uri", "name"])?;
    let decoded;
    let bin = if let Some(raw) = embedded {
        if b.get("uri").is_some() {
            bail!("GLB buffer URI forbidden");
        }
        raw
    } else {
        decoded = base64(b["uri"].as_str().context("Embedded buffer URI required")?)?;
        &decoded
    };
    let len = integer(&b["byteLength"])?;
    if len > bin.len()
        || bin.len() - len > if glb { 3 } else { 0 }
        || bin[len..].iter().any(|v| *v != 0)
    {
        bail!("Buffer length or padding mismatch");
    }
    let bin = &bin[..len];
    let meshes = array(&doc, "meshes")?;
    if meshes.len() != 1 {
        bail!("Exactly one mesh required");
    }
    let nodes = array(&doc, "nodes")?;
    let scenes = array(&doc, "scenes")?;
    if nodes.len() != 1
        || scenes.len() != 1
        || doc.get("scene").is_some_and(|v| v.as_u64() != Some(0))
    {
        bail!("Exactly one identity node and scene required");
    }
    only(&nodes[0], &["mesh", "name"])?;
    only(&scenes[0], &["nodes", "name"])?;
    if integer(&nodes[0]["mesh"])? != 0
        || array(&scenes[0], "nodes")?.len() != 1
        || integer(&scenes[0]["nodes"][0])? != 0
    {
        bail!("Invalid mesh scene binding");
    }
    only(&meshes[0], &["primitives", "name"])?;
    let primitives = array(&meshes[0], "primitives")?;
    if primitives.len() != 1 {
        bail!("Exactly one primitive required");
    }
    let p = &primitives[0];
    only(p, &["attributes", "indices", "mode"])?;
    if p.get("mode").is_some_and(|v| v.as_u64() != Some(4)) {
        bail!("Only indexed triangles supported");
    }
    let attrs = &p["attributes"];
    only(attrs, &["POSITION", "NORMAL", "TEXCOORD_0"])?;
    let (positions, n) = accessor(
        &doc,
        bin,
        integer(&attrs["POSITION"])?,
        "VEC3",
        5126,
        12,
        MAX_VERTICES,
    )?;
    let (normals, nn) = accessor(
        &doc,
        bin,
        integer(&attrs["NORMAL"])?,
        "VEC3",
        5126,
        12,
        MAX_VERTICES,
    )?;
    let (uv, nt) = accessor(
        &doc,
        bin,
        integer(&attrs["TEXCOORD_0"])?,
        "VEC2",
        5126,
        8,
        MAX_VERTICES,
    )?;
    if n != nn || n != nt {
        bail!("Attribute counts differ");
    }
    let id = integer(&p["indices"])?;
    let a = array(&doc, "accessors")?
        .get(id)
        .context("Missing index accessor")?;
    let component = integer(&a["componentType"])?;
    let stride = match component {
        5123 => 2,
        5125 => 4,
        _ => bail!("Unsupported index component"),
    };
    let (indices, count) = accessor(&doc, bin, id, "SCALAR", component, stride, MAX_FACES * 3)?;
    if count % 3 != 0 {
        bail!("Incomplete triangle");
    }
    // Normalize to the existing strictly validated OBJ corner pipeline.
    // glTF UV origin is top-left; bypass the OBJ V flip to preserve exact f32 bits.
    let mut obj = String::new();
    for (data, width, tag) in [(positions, 12, "v"), (uv, 8, "vt"), (normals, 12, "vn")] {
        for row in data.chunks_exact(width) {
            write!(&mut obj, "{tag}")?;
            for b in row.chunks_exact(4) {
                let f = f32::from_le_bytes(b.try_into()?);
                if !f.is_finite() || f.abs() > MAX_COORD {
                    bail!("Invalid glTF float");
                }
                write!(&mut obj, " {f}")?;
            }
            obj.push('\n');
        }
    }
    for face in indices.chunks_exact(stride * 3) {
        obj.push('f');
        for b in face.chunks_exact(stride) {
            let i = if stride == 2 {
                u16::from_le_bytes(b.try_into()?) as usize
            } else {
                u32::from_le_bytes(b.try_into()?) as usize
            };
            if i >= n {
                bail!("glTF index out of range");
            }
            let i = i + 1;
            write!(&mut obj, " {i}/{i}/{i}")?;
        }
        obj.push('\n');
    }
    let mut mesh = parse_with_uv_policy(relative, fp, obj.as_bytes(), false)?;
    mesh.summary.coordinate_policy =
        "gltf_local_units_reflect_z_keep_top_left_uv_reverse_winding".into();
    Ok(mesh)
}

pub(crate) fn load(root: &Path, relative: &str) -> Result<Mesh> {
    let path = resolve(root, relative)?;
    let len = std::fs::metadata(&path)?.len();
    if len == 0 || len > MAX_BYTES {
        bail!("Mesh size outside 8 MiB policy");
    }
    let mut bytes = Vec::new();
    File::open(&path)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 != len {
        bail!("Mesh changed or exceeds size policy");
    }
    let fp = change_plan::fingerprint(&path)?;
    if fp.bytes != len || fp.sha256 != change_plan::sha(&bytes) {
        bail!("Mesh changed during read");
    }
    if Path::new(relative)
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("obj"))
    {
        parse(relative, fp, &bytes)
    } else {
        parse_gltf(relative, fp, &bytes)
    }
}
pub fn inspect(relative: &str) -> Result<Summary> {
    Ok(load(&asset_plan::configured_root()?, relative)?.summary)
}
#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    pub(crate) const TRIANGLE: &str =
        "v 0 0 1\nv 1 0 1\nv 0 1 1\nvt 0 0\nvt 1 0\nvt 0 1\nvn 0 0 1\nf 1/1/1 2/2/1 3/3/1\n";

    pub(crate) fn glb_fixture() -> Vec<u8> {
        let mut bin = Vec::new();
        for f in [
            0f32, 0., 1., 1., 0., 1., 0., 1., 1., 0., 0., 1., 0., 0., 1., 0., 0., 1., 0., 0., 1.,
            0., 0., 1.,
        ] {
            bin.extend(f.to_le_bytes());
        }
        for i in [0u16, 1, 2] {
            bin.extend(i.to_le_bytes());
        }
        let len = bin.len();
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let doc = serde_json::json!({"asset":{"version":"2.0"},"buffers":[{"byteLength":len}],
            "bufferViews":[{"buffer":0,"byteOffset":0,"byteLength":36},{"buffer":0,"byteOffset":36,"byteLength":36},
                {"buffer":0,"byteOffset":72,"byteLength":24},{"buffer":0,"byteOffset":96,"byteLength":6}],
            "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"},
                {"bufferView":1,"componentType":5126,"count":3,"type":"VEC3"},
                {"bufferView":2,"componentType":5126,"count":3,"type":"VEC2"},
                {"bufferView":3,"componentType":5123,"count":3,"type":"SCALAR"}],
            "meshes":[{"primitives":[{"attributes":{"POSITION":0,"NORMAL":1,"TEXCOORD_0":2},"indices":3}]}],
            "nodes":[{"mesh":0}],"scenes":[{"nodes":[0]}],"scene":0});
        let mut json = serde_json::to_vec(&doc).unwrap();
        while json.len() % 4 != 0 {
            json.push(b' ');
        }
        let mut glb = b"glTF".to_vec();
        for i in [
            2u32,
            (28 + json.len() + bin.len()) as u32,
            json.len() as u32,
            0x4e4f534a,
        ] {
            glb.extend(i.to_le_bytes());
        }
        glb.extend(json);
        glb.extend((bin.len() as u32).to_le_bytes());
        glb.extend(0x004e4942u32.to_le_bytes());
        glb.extend(bin);
        glb
    }
    #[test]
    fn glb_import_validates_layout_and_native_uv_policy() -> Result<()> {
        let d = tempfile::tempdir()?;
        let path = d.path().join("triangle.glb");
        let bytes = glb_fixture();
        std::fs::write(&path, &bytes)?;
        let m = load(d.path(), "triangle.glb")?;
        assert_eq!(m.summary.vertices, 3);
        assert_eq!(m.summary.triangles, 1);
        assert_eq!(m.summary.vpx_min, [0., 0., -1.]);
        assert_eq!(m.summary.vpx_max, [1., 1., -1.]);
        let floats: Vec<_> = m.vertex_bytes[..32]
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
            .collect();
        assert_eq!(floats, vec![0., 1., -1., 0., 0., -1., 0., 1.]);
        assert_eq!(
            base64("data:application/octet-stream;base64,AAEC")?,
            vec![0, 1, 2]
        );
        assert!(base64("https://example.invalid/file.bin").is_err());
        assert!(base64("data:application/octet-stream;base64,AB==").is_err());
        let mut malformed = bytes.clone();
        malformed[8] = 0;
        std::fs::write(&path, malformed)?;
        assert!(load(d.path(), "triangle.glb").is_err());
        Ok(())
    }
    #[test]
    fn gltf_embedded_buffer_matches_glb_and_rejects_external_resources() -> Result<()> {
        let d = tempfile::tempdir()?;
        let glb = glb_fixture();
        let end = 20 + u32_at(&glb, 12)? as usize;
        let mut doc: serde_json::Value = serde_json::from_slice(&glb[20..end])?;
        let n = integer(&doc["buffers"][0]["byteLength"])?;
        let bin = &glb[end + 8..end + 8 + n];
        let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut encoded = String::from("data:application/octet-stream;base64,");
        for c in bin.chunks(3) {
            let a = c[0];
            let b = *c.get(1).unwrap_or(&0);
            let z = *c.get(2).unwrap_or(&0);
            encoded.push(alphabet[(a >> 2) as usize] as char);
            encoded.push(alphabet[((a & 3) << 4 | b >> 4) as usize] as char);
            encoded.push(if c.len() > 1 {
                alphabet[((b & 15) << 2 | z >> 6) as usize] as char
            } else {
                '='
            });
            encoded.push(if c.len() > 2 {
                alphabet[(z & 63) as usize] as char
            } else {
                '='
            });
        }
        doc["buffers"][0]["uri"] = encoded.into();
        std::fs::write(d.path().join("mesh.glb"), glb)?;
        let path = d.path().join("mesh.gltf");
        std::fs::write(&path, serde_json::to_vec(&doc)?)?;
        let a = load(d.path(), "mesh.glb")?;
        let b = load(d.path(), "mesh.gltf")?;
        assert_eq!(a.vertex_bytes, b.vertex_bytes);
        assert_eq!(a.index_bytes, b.index_bytes);
        for (key, value) in [
            ("translation", serde_json::json!([1, 0, 0])),
            ("scale", serde_json::json!([2, 2, 2])),
        ] {
            let mut bad = doc.clone();
            bad["nodes"][0][key] = value;
            std::fs::write(&path, serde_json::to_vec(&bad)?)?;
            assert!(load(d.path(), "mesh.gltf").is_err());
        }
        let mut bad = doc.clone();
        bad["accessors"][0]["count"] = serde_json::json!(65536);
        std::fs::write(&path, serde_json::to_vec(&bad)?)?;
        assert!(load(d.path(), "mesh.gltf").is_err());
        doc["buffers"][0]["uri"] = "mesh.bin".into();
        std::fs::write(&path, serde_json::to_vec(&doc)?)?;
        assert!(load(d.path(), "mesh.gltf").is_err());
        Ok(())
    }
    #[test]
    fn strict_obj_ingestion_and_native_encoding() -> Result<()> {
        let d = tempfile::tempdir()?;
        let p = d.path().join("triangle.obj");
        std::fs::write(&p, TRIANGLE)?;
        let m = load(d.path(), "triangle.obj")?;
        assert_eq!(m.summary.vertices, 3);
        assert_eq!(m.summary.triangles, 1);
        assert_eq!(m.summary.vpx_min, [0.0, 0.0, -1.0]);
        assert_eq!(m.summary.vpx_max, [1.0, 1.0, -1.0]);
        assert_eq!(m.vertex_bytes.len(), 96);
        assert_eq!(m.index_bytes, [0, 0, 1, 0, 2, 0]);
        // First native vertex corresponds to the last OBJ corner.
        let floats: Vec<_> = m.vertex_bytes[..32]
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
            .collect();
        assert_eq!(floats, vec![0.0, 1.0, -1.0, 0.0, 0.0, -1.0, 0.0, 0.0]);
        for bad in [
            format!("mtllib other.mtl\n{TRIANGLE}"),
            TRIANGLE.replace("3/3/1", "4/3/1"),
            TRIANGLE.replace("v 0 1 1", "v 2 0 1"),
            TRIANGLE.replace("vn 0 0 1", "vn 0 0 NaN"),
            format!("{TRIANGLE}f 3/3/1 2/2/1 1/1/1\n"),
        ] {
            std::fs::write(&p, bad)?;
            assert!(load(d.path(), "triangle.obj").is_err());
        }
        assert!(load(d.path(), "../triangle.obj").is_err());
        Ok(())
    }
}
