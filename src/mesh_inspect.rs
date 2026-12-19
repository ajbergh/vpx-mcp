//! Bounded read-only inspection of native primitive base meshes.
use crate::{
    apply_property,
    change_plan::{self, Fingerprint},
};
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    path::Path,
};
use vpin::vpx::{self, gameitem::GameItemEnum};
const MAX_VERTICES: usize = 131072;
const MAX_TRIANGLES: usize = 100000;
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    Vertices,
    Triangles,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Query {
    pub index: usize,
    pub expected_name: String,
    pub expected_source_sha256: Option<String>,
    pub part: Option<Part>,
    pub start: Option<usize>,
    pub limit: Option<usize>,
}
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Vertex {
    pub index: usize,
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
}
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Triangle {
    pub index: usize,
    pub vertices: [u32; 3],
}
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Summary {
    pub vertices: usize,
    pub triangles: usize,
    pub index_bytes_per_element: usize,
    pub storage: String,
    pub animation_frames: usize,
    pub vertex_bytes_sha256: String,
    pub index_bytes_sha256: String,
    pub vpx_min: [f32; 3],
    pub vpx_max: [f32; 3],
    pub unused_vertices: usize,
    pub degenerate_triangles: usize,
    pub duplicate_index_triangles: usize,
    pub boundary_index_edges: usize,
    pub nonmanifold_index_edges: usize,
    pub nonunit_normals: usize,
    pub topology_policy: String,
}
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Page {
    pub schema_version: u32,
    pub source: Fingerprint,
    pub index: usize,
    pub item_name: String,
    pub use_3d_mesh: bool,
    pub summary: Option<Summary>,
    pub part: Option<Part>,
    pub start: usize,
    pub next_start: Option<usize>,
    pub vertices: Vec<Vertex>,
    pub triangles: Vec<Triangle>,
}
fn inflate(data: &[u8], declared: Option<u32>, expected: usize) -> Result<Vec<u8>> {
    if declared != Some(u32::try_from(data.len())?) {
        bail!("Compressed buffer length mismatch");
    }
    let mut decoder = flate2::read::ZlibDecoder::new(data);
    let mut bytes = Vec::new();
    decoder
        .by_ref()
        .take(expected as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() != expected || decoder.total_in() != data.len() as u64 {
        bail!("Mesh inflation length or trailing bytes mismatch");
    }
    Ok(bytes)
}
fn vertex(bytes: &[u8], index: usize) -> Result<Vertex> {
    let raw = bytes
        .get(index * 32..index * 32 + 32)
        .context("Vertex outside buffer")?;
    let mut f = [0f32; 8];
    for (i, b) in raw.chunks_exact(4).enumerate() {
        f[i] = f32::from_le_bytes(b.try_into()?);
    }
    if f.iter().any(|x| !x.is_finite()) {
        bail!("Nonfinite stored mesh vertex");
    }
    Ok(Vertex {
        index,
        position: [f[0], f[1], f[2]],
        normal: [f[3], f[4], f[5]],
        uv: [f[6], f[7]],
    })
}
fn triangle(bytes: &[u8], stride: usize, index: usize, n: usize) -> Result<Triangle> {
    let raw = bytes
        .get(index * 3 * stride..(index + 1) * 3 * stride)
        .context("Triangle outside buffer")?;
    let mut v = [0u32; 3];
    for (i, b) in raw.chunks_exact(stride).enumerate() {
        v[i] = if stride == 2 {
            u16::from_le_bytes(b.try_into()?) as u32
        } else {
            u32::from_le_bytes(b.try_into()?)
        };
        if v[i] as usize >= n {
            bail!("Stored mesh index outside vertex buffer");
        }
    }
    Ok(Triangle { index, vertices: v })
}
fn area2(a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> f64 {
    let u = std::array::from_fn::<_, 3, _>(|i| b[i] as f64 - a[i] as f64);
    let v = std::array::from_fn::<_, 3, _>(|i| c[i] as f64 - a[i] as f64);
    let cross = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    cross.iter().map(|x| x * x).sum()
}
pub fn inspect(path: &Path, q: &Query) -> Result<Page> {
    let limit = q.limit.unwrap_or(64);
    let start = q.start.unwrap_or(0);
    if !(1..=256).contains(&limit)
        || q.expected_name.is_empty()
        || q.expected_name.len() > 256
        || (q.part.is_none() && start != 0)
    {
        bail!("Invalid mesh inspection query");
    }
    let source = change_plan::fingerprint(path)?;
    if q.expected_source_sha256
        .as_ref()
        .is_some_and(|h| h != &source.sha256)
    {
        bail!("Source revision mismatch");
    }
    if q.index >= vpx::open(path)?.read_gamedata()?.gameitems_size as usize {
        bail!("Item index out of range");
    }
    let raw = apply_property::read_item_at(path, q.index)?;
    let GameItemEnum::Primitive(p) = vpx::gameitem::read(&raw)? else {
        bail!("Target is not a primitive");
    };
    let page = inspect_decoded(&p, q, source, limit, start)?;
    if change_plan::fingerprint(path)? != page.source {
        bail!("Source changed during inspection");
    }
    Ok(page)
}
struct NativeBuffers {
    vbytes: Vec<u8>,
    ibytes: Vec<u8>,
    n: usize,
    i: usize,
    stride: usize,
    storage: &'static str,
    frames: usize,
}
fn native_buffers(p: &vpx::gameitem::primitive::Primitive) -> Result<Option<NativeBuffers>> {
    let storage = match (
        &p.compressed_vertices_data,
        &p.compressed_indices_data,
        &p.vertices_data,
        &p.indices_data,
    ) {
        (None, None, None, None)
            if !p.use_3d_mesh
                && p.num_vertices.is_none()
                && p.num_indices.is_none()
                && p.compressed_vertices_len.is_none()
                && p.compressed_indices_len.is_none() =>
        {
            return Ok(None);
        }
        (Some(_), Some(_), None, None) => "zlib",
        (None, None, Some(_), Some(_))
            if p.compressed_vertices_len.is_none() && p.compressed_indices_len.is_none() =>
        {
            "uncompressed"
        }
        _ => bail!("Incomplete or mixed native mesh storage"),
    };
    let n = p.num_vertices.context("Missing vertex count")? as usize;
    let i = p.num_indices.context("Missing index count")? as usize;
    if !(3..=MAX_VERTICES).contains(&n) || i < 3 || i % 3 != 0 || i / 3 > MAX_TRIANGLES {
        bail!("Native mesh count outside inspection policy");
    }
    let stride = if n > 65535 { 4 } else { 2 };
    let (vbytes, ibytes) = if storage == "zlib" {
        (
            inflate(
                p.compressed_vertices_data
                    .as_ref()
                    .context("Missing vertices")?,
                p.compressed_vertices_len,
                n * 32,
            )?,
            inflate(
                p.compressed_indices_data
                    .as_ref()
                    .context("Missing indices")?,
                p.compressed_indices_len,
                i * stride,
            )?,
        )
    } else {
        let v = p.vertices_data.as_ref().context("Missing vertices")?;
        let b = p.indices_data.as_ref().context("Missing indices")?;
        if v.len() != n * 32 || b.len() != i * stride {
            bail!("Uncompressed mesh length mismatch");
        }
        (v.clone(), b.clone())
    };
    let frames = match (
        &p.compressed_animation_vertices_data,
        &p.compressed_animation_vertices_len,
    ) {
        (None, None) => 0,
        (Some(a), Some(b)) if a.len() == b.len() => a.len(),
        _ => bail!("Incomplete animation frame metadata"),
    };
    Ok(Some(NativeBuffers {
        vbytes,
        ibytes,
        n,
        i,
        stride,
        storage,
        frames,
    }))
}
fn inspect_decoded(
    p: &vpx::gameitem::primitive::Primitive,
    q: &Query,
    source: Fingerprint,
    limit: usize,
    start: usize,
) -> Result<Page> {
    if p.name != q.expected_name {
        bail!("Primitive name mismatch");
    }
    let mut page = Page {
        schema_version: 1,
        source,
        index: q.index,
        item_name: p.name.clone(),
        use_3d_mesh: p.use_3d_mesh,
        summary: None,
        part: q.part,
        start,
        next_start: None,
        vertices: vec![],
        triangles: vec![],
    };
    let Some(buffers) = native_buffers(p)? else {
        if start != 0 {
            bail!("Built-in primitive has no embedded mesh");
        }
        return Ok(page);
    };
    let NativeBuffers {
        vbytes,
        ibytes,
        n,
        i,
        stride,
        storage,
        frames,
    } = buffers;
    let mut verts = Vec::with_capacity(n);
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    let mut nonunit = 0;
    for k in 0..n {
        let v = vertex(&vbytes, k)?;
        for d in 0..3 {
            min[d] = min[d].min(v.position[d]);
            max[d] = max[d].max(v.position[d]);
        }
        let norm = v
            .normal
            .iter()
            .map(|x| (*x as f64).powi(2))
            .sum::<f64>()
            .sqrt();
        if !(0.999..=1.001).contains(&norm) {
            nonunit += 1;
        }
        verts.push(v);
    }
    let mut used = vec![false; n];
    let mut faces = BTreeSet::new();
    let mut edges = BTreeMap::<(u32, u32), usize>::new();
    let mut degenerate = 0;
    let mut duplicates = 0;
    for k in 0..i / 3 {
        let t = triangle(&ibytes, stride, k, n)?;
        let [a, b, c] = t.vertices;
        if area2(
            verts[a as usize].position,
            verts[b as usize].position,
            verts[c as usize].position,
        ) <= 1e-16
        {
            degenerate += 1;
        }
        let mut key = t.vertices;
        key.sort_unstable();
        if !faces.insert(key) {
            duplicates += 1;
        }
        for v in t.vertices {
            used[v as usize] = true;
        }
        for (a, b) in [(a, b), (b, c), (c, a)] {
            if a != b {
                *edges.entry((a.min(b), a.max(b))).or_default() += 1;
            }
        }
    }
    page.summary = Some(Summary {
        vertices: n,
        triangles: i / 3,
        index_bytes_per_element: stride,
        storage: storage.into(),
        animation_frames: frames,
        vertex_bytes_sha256: change_plan::sha(&vbytes),
        index_bytes_sha256: change_plan::sha(&ibytes),
        vpx_min: min,
        vpx_max: max,
        unused_vertices: used.iter().filter(|v| !**v).count(),
        degenerate_triangles: degenerate,
        duplicate_index_triangles: duplicates,
        boundary_index_edges: edges.values().filter(|v| **v == 1).count(),
        nonmanifold_index_edges: edges.values().filter(|v| **v > 2).count(),
        nonunit_normals: nonunit,
        topology_policy: "index_topology_not_welded_uv_seams_or_runtime_collision".into(),
    });
    if let Some(part) = q.part {
        let count = match part {
            Part::Vertices => n,
            Part::Triangles => i / 3,
        };
        if start > count {
            bail!("Mesh page start out of range");
        }
        let end = start.saturating_add(limit).min(count);
        match part {
            Part::Vertices => {
                page.vertices = verts.into_iter().skip(start).take(end - start).collect()
            }
            Part::Triangles => {
                for k in start..end {
                    page.triangles.push(triangle(&ibytes, stride, k, n)?);
                }
            }
        }
        page.next_start = (end < count).then_some(end);
    }
    Ok(page)
}
/// Read-only candidate analysis. Merge only identical full native vertex
/// records, discard only unreferenced vertices, keep all triangle corners
/// in order. This is not a reviewed edit or a collision-equivalence claim.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct OptimizationPreview {
    pub schema_version: u32,
    pub source: Fingerprint,
    pub index: usize,
    pub item_name: String,
    pub original_vertices: usize,
    pub candidate_vertices: usize,
    pub triangles: usize,
    pub unused_vertices_removed: usize,
    pub identical_referenced_vertices_merged: usize,
    pub original_index_bytes_per_element: usize,
    pub candidate_index_bytes_per_element: usize,
    pub original_decoded_bytes: usize,
    pub candidate_decoded_bytes: usize,
    pub potential_decoded_bytes_saved: usize,
    pub original_vertex_bytes_sha256: String,
    pub original_index_bytes_sha256: String,
    pub candidate_vertex_bytes_sha256: String,
    pub candidate_index_bytes_sha256: String,
    pub candidate_collapsed_index_triangles: usize,
    pub candidate_duplicate_index_triangles: usize,
    pub policy: String,
    pub apply_enabled: bool,
}
pub fn optimize_preview(path: &Path, q: &Query) -> Result<OptimizationPreview> {
    if q.part.is_some()
        || q.start.is_some()
        || q.limit.is_some()
        || q.expected_name.is_empty()
        || q.expected_name.len() > 256
    {
        bail!("Optimization preview requires an exact primitive identity without paging");
    }
    let source = change_plan::fingerprint(path)?;
    if q.expected_source_sha256.as_deref() != Some(&source.sha256) {
        bail!("Optimization preview requires exact source SHA-256");
    }
    if q.index >= vpx::open(path)?.read_gamedata()?.gameitems_size as usize {
        bail!("Item index out of range");
    }
    let raw = apply_property::read_item_at(path, q.index)?;
    let GameItemEnum::Primitive(p) = vpx::gameitem::read(&raw)? else {
        bail!("Target is not a primitive");
    };
    if p.name != q.expected_name || !p.use_3d_mesh {
        bail!("Expected active custom mesh and exact name");
    }
    let b = native_buffers(&p)?.context("Missing embedded mesh")?;
    if b.frames != 0 {
        bail!("Animated mesh optimization preview unsupported");
    }
    let mut used = vec![false; b.n];
    let mut old_triangles = Vec::with_capacity(b.i / 3);
    for k in 0..b.n {
        vertex(&b.vbytes, k)?;
    }
    for k in 0..b.i / 3 {
        let t = triangle(&b.ibytes, b.stride, k, b.n)?;
        for i in t.vertices {
            used[i as usize] = true;
        }
        old_triangles.push(t.vertices);
    }
    let mut unique = BTreeMap::<[u8; 32], u32>::new();
    let mut remap = vec![None; b.n];
    let mut new_v = Vec::new();
    let mut unused = 0;
    let mut merged = 0;
    for (k, chunk) in b.vbytes.chunks_exact(32).enumerate() {
        if !used[k] {
            unused += 1;
            continue;
        }
        let key: [u8; 32] = chunk.try_into()?;
        let id = if let Some(id) = unique.get(&key) {
            merged += 1;
            *id
        } else {
            let id = u32::try_from(unique.len())?;
            unique.insert(key, id);
            new_v.extend_from_slice(chunk);
            id
        };
        remap[k] = Some(id);
    }
    let n = unique.len();
    let stride = if n > 65535 { 4 } else { 2 };
    let mut new_i = Vec::with_capacity(b.i * stride);
    let mut collapsed = 0;
    let mut duplicates = 0;
    let mut faces = BTreeSet::new();
    for old in old_triangles {
        let mut mapped = [0u32; 3];
        for (corner, i) in old.into_iter().enumerate() {
            let j = remap[i as usize].context("Referenced vertex missing from remap")?;
            // Exact per-corner attribute equality preserves positions, UVs,
            // normals and reserved bytes; no face removal or winding change.
            if b.vbytes[i as usize * 32..i as usize * 32 + 32]
                != new_v[j as usize * 32..j as usize * 32 + 32]
            {
                bail!("Optimization candidate changes vertex attributes");
            }
            mapped[corner] = j;
            if stride == 2 {
                new_i.extend(u16::try_from(j)?.to_le_bytes());
            } else {
                new_i.extend(j.to_le_bytes());
            }
        }
        if mapped[0] == mapped[1] || mapped[1] == mapped[2] || mapped[0] == mapped[2] {
            collapsed += 1;
        }
        mapped.sort_unstable();
        if !faces.insert(mapped) {
            duplicates += 1;
        }
    }
    let original_bytes = b.vbytes.len() + b.ibytes.len();
    let candidate_bytes = new_v.len() + new_i.len();
    if candidate_bytes > original_bytes || change_plan::fingerprint(path)? != source {
        bail!("Candidate size or source mismatch");
    }
    Ok(OptimizationPreview{schema_version:1,source,index:q.index,item_name:p.name.clone(),
        original_vertices:b.n,candidate_vertices:n,triangles:b.i/3,unused_vertices_removed:unused,
        identical_referenced_vertices_merged:merged,original_index_bytes_per_element:b.stride,candidate_index_bytes_per_element:stride,
        original_decoded_bytes:original_bytes,candidate_decoded_bytes:candidate_bytes,potential_decoded_bytes_saved:original_bytes-candidate_bytes,
        original_vertex_bytes_sha256:change_plan::sha(&b.vbytes),original_index_bytes_sha256:change_plan::sha(&b.ibytes),
        candidate_vertex_bytes_sha256:change_plan::sha(&new_v),candidate_index_bytes_sha256:change_plan::sha(&new_i),
        candidate_collapsed_index_triangles:collapsed,candidate_duplicate_index_triangles:duplicates,
        policy:"exact_full_vertex_bytes_only_preserve_corner_order_no_face_removal_not_collision_equivalence".into(),apply_enabled:false})
}
/// Bounded audit across stored item slots. Totals describe this page only,
/// so clients may aggregate without double counting or implying full coverage.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AuditQuery {
    pub expected_source_sha256: Option<String>,
    pub start_index: Option<usize>,
    pub limit: Option<usize>,
}
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct AuditRow {
    pub index: usize,
    pub name: Option<String>,
    pub status: String,
    pub stream_bytes: Option<usize>,
    pub use_3d_mesh: Option<bool>,
    pub summary: Option<Summary>,
    pub diagnostics: Vec<String>,
}
#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct AuditTotals {
    pub scanned_slots: usize,
    pub non_primitive_slots: usize,
    pub primitive_slots: usize,
    pub built_in_primitives: usize,
    pub inspected_meshes: usize,
    pub unreadable_slots: usize,
    pub unsupported_meshes: usize,
    pub mesh_vertices: usize,
    pub mesh_triangles: usize,
    pub decoded_mesh_bytes: usize,
    pub primitive_stream_bytes: usize,
    pub unused_vertices: usize,
    pub degenerate_triangles: usize,
    pub duplicate_index_triangles: usize,
    pub nonmanifold_index_edges: usize,
    pub nonunit_normals: usize,
    pub animation_frames: usize,
}
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct AuditPage {
    pub schema_version: u32,
    pub source: Fingerprint,
    pub stored_item_count: usize,
    pub start_index: usize,
    pub next_index: Option<usize>,
    pub page_totals: AuditTotals,
    pub entries: Vec<AuditRow>,
    pub diagnostic_policy: String,
}
pub fn audit(path: &Path, q: &AuditQuery) -> Result<AuditPage> {
    let source = change_plan::fingerprint(path)?;
    if q.expected_source_sha256
        .as_ref()
        .is_some_and(|h| h != &source.sha256)
    {
        bail!("Source revision mismatch");
    }
    let count = vpx::open(path)?.read_gamedata()?.gameitems_size as usize;
    let start = q.start_index.unwrap_or(0);
    let limit = q.limit.unwrap_or(8);
    if count > 10000 || start > count || !(1..=16).contains(&limit) {
        bail!("Mesh audit count or page outside policy");
    }
    let mut totals = AuditTotals::default();
    let mut entries = Vec::new();
    let mut index = start;
    let mut raw_bytes = 0usize;
    while index < count && index - start < limit {
        let raw = match apply_property::read_item_at(path, index) {
            Ok(raw) => raw,
            Err(_) => {
                entries.push(AuditRow {
                    index,
                    name: None,
                    status: "unreadable_slot".into(),
                    stream_bytes: None,
                    use_3d_mesh: None,
                    summary: None,
                    diagnostics: vec!["slot_missing_unreadable_or_over_limit".into()],
                });
                totals.unreadable_slots += 1;
                totals.scanned_slots += 1;
                index += 1;
                continue;
            }
        };
        if raw_bytes + raw.len() > 128 * 1024 * 1024 {
            break;
        }
        raw_bytes += raw.len();
        totals.scanned_slots += 1;
        let item = match vpx::gameitem::read(&raw) {
            Ok(item) => item,
            Err(_) => {
                entries.push(AuditRow {
                    index,
                    name: None,
                    status: "unreadable_slot".into(),
                    stream_bytes: Some(raw.len()),
                    use_3d_mesh: None,
                    summary: None,
                    diagnostics: vec!["item_parse_failed".into()],
                });
                totals.unreadable_slots += 1;
                index += 1;
                continue;
            }
        };
        let GameItemEnum::Primitive(p) = item else {
            totals.non_primitive_slots += 1;
            index += 1;
            continue;
        };
        totals.primitive_slots += 1;
        totals.primitive_stream_bytes += raw.len();
        let mut name = p.name.clone();
        let mut end = name.len().min(256);
        while !name.is_char_boundary(end) {
            end -= 1;
        }
        name.truncate(end);
        let query = Query {
            index,
            expected_name: p.name.clone(),
            expected_source_sha256: Some(source.sha256.clone()),
            part: None,
            start: None,
            limit: None,
        };
        let mut row = AuditRow {
            index,
            name: Some(name),
            status: "unsupported_mesh".into(),
            stream_bytes: Some(raw.len()),
            use_3d_mesh: Some(p.use_3d_mesh),
            summary: None,
            diagnostics: vec![],
        };
        match inspect_decoded(&p, &query, source.clone(), 64, 0) {
            Ok(page) => {
                if let Some(s) = page.summary {
                    row.status = "inspected_mesh".into();
                    totals.inspected_meshes += 1;
                    totals.mesh_vertices += s.vertices;
                    totals.mesh_triangles += s.triangles;
                    totals.decoded_mesh_bytes +=
                        s.vertices * 32 + s.triangles * 3 * s.index_bytes_per_element;
                    totals.unused_vertices += s.unused_vertices;
                    totals.degenerate_triangles += s.degenerate_triangles;
                    totals.duplicate_index_triangles += s.duplicate_index_triangles;
                    totals.nonmanifold_index_edges += s.nonmanifold_index_edges;
                    totals.nonunit_normals += s.nonunit_normals;
                    totals.animation_frames += s.animation_frames;
                    if s.degenerate_triangles > 0 {
                        row.diagnostics.push("degenerate_triangles".into());
                    }
                    if s.duplicate_index_triangles > 0 {
                        row.diagnostics.push("duplicate_index_triangles".into());
                    }
                    if s.unused_vertices > 0 {
                        row.diagnostics.push("unused_vertices".into());
                    }
                    if s.nonmanifold_index_edges > 0 {
                        row.diagnostics.push("nonmanifold_index_edges".into());
                    }
                    if s.nonunit_normals > 0 {
                        row.diagnostics.push("nonunit_normals".into());
                    }
                    if s.animation_frames > 0 {
                        row.diagnostics.push("animation_not_decoded".into());
                    }
                    row.summary = Some(s);
                } else {
                    row.status = "built_in_primitive".into();
                    totals.built_in_primitives += 1;
                }
            }
            Err(_) => {
                totals.unsupported_meshes += 1;
                row.diagnostics
                    .push("mesh_incomplete_malformed_or_over_limit".into());
            }
        }
        entries.push(row);
        index += 1;
    }
    if change_plan::fingerprint(path)? != source {
        bail!("Source changed during mesh audit");
    }
    Ok(AuditPage {
        schema_version: 1,
        source,
        stored_item_count: count,
        start_index: start,
        next_index: (index < count).then_some(index),
        page_totals: totals,
        entries,
        diagnostic_policy: "base_mesh_index_topology_only_page_totals_not_runtime_cost".into(),
    })
}
/// Read-only OBJ text pages. Caller concatenates all vertex pages first,
/// followed by all triangle pages, binding every request to one source.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct ObjPage {
    pub schema_version: u32,
    pub source: Fingerprint,
    pub index: usize,
    pub item_name: String,
    pub part: Part,
    pub start: usize,
    pub next_start: Option<usize>,
    pub total: usize,
    pub obj_text: String,
    pub vertex_bytes_sha256: String,
    pub index_bytes_sha256: String,
    pub animation_frames: usize,
    pub coordinate_policy: String,
}
pub fn obj_page(path: &Path, q: &Query) -> Result<ObjPage> {
    use std::fmt::Write as _;
    if q.expected_source_sha256.is_none() {
        bail!("OBJ export requires exact source SHA-256");
    }
    let part = q
        .part
        .context("Choose vertices or triangles for OBJ export")?;
    let p = inspect(path, q)?;
    let summary = p.summary.context("Primitive has no embedded mesh")?;
    let mut text = String::new();
    let total = match part {
        Part::Vertices => {
            if p.start == 0 {
                text.push_str("# VPX MCP static base mesh; native coordinates converted to OBJ\n");
            }
            for v in p.vertices {
                let [x, y, z] = v.position;
                let [nx, ny, nz] = v.normal;
                let [u, tv] = v.uv;
                // f32 display round-trips finite components. Compute the V
                // flip in f64 to avoid unnecessary second f32 rounding.
                writeln!(&mut text, "v {x} {y} {}", -z)?;
                writeln!(&mut text, "vt {u} {}", 1.0 - f64::from(tv))?;
                writeln!(&mut text, "vn {nx} {ny} {}", -nz)?;
            }
            summary.vertices
        }
        Part::Triangles => {
            for t in p.triangles {
                let [a, b, c] = t.vertices.map(|i| i + 1);
                writeln!(&mut text, "f {c}/{c}/{c} {b}/{b}/{b} {a}/{a}/{a}")?;
            }
            summary.triangles
        }
    };
    Ok(ObjPage {
        schema_version: 1,
        source: p.source,
        index: p.index,
        item_name: p.item_name,
        part,
        start: p.start,
        next_start: p.next_start,
        total,
        obj_text: text,
        vertex_bytes_sha256: summary.vertex_bytes_sha256,
        index_bytes_sha256: summary.index_bytes_sha256,
        animation_frames: summary.animation_frames,
        coordinate_policy: "vpx_to_obj_reflect_z_flip_v_reverse_winding_base_mesh_only".into(),
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn optimization_preview_preserves_corner_attributes_and_distinct_uvs() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut t = vpx::read(&path)?;
        let mut p = vpx::gameitem::primitive::Primitive::default();
        p.name = "Mesh".into();
        p.use_3d_mesh = true;
        p.num_vertices = Some(7);
        p.num_indices = Some(9);
        let mut bytes = Vec::new();
        for (x, y, u) in [
            (0f32, 0f32, 0f32),
            (1., 0., 0.),
            (0., 1., 0.),
            (0., 0., 0.),
            (1., 1., 0.),
            (2., 2., 0.),
            (0., 0., 1.),
        ] {
            for f in [x, y, 0., 0., 0., 1., u, 0.] {
                bytes.extend(f.to_le_bytes());
            }
        }
        p.vertices_data = Some(bytes);
        p.indices_data = Some(
            [0u16, 1, 2, 3, 2, 4, 6, 1, 4]
                .into_iter()
                .flat_map(u16::to_le_bytes)
                .collect(),
        );
        t.add_game_item(GameItemEnum::Primitive(Box::new(p)));
        vpx::write(&path, &t)?;
        let before = change_plan::fingerprint(&path)?;
        let mut q = Query {
            index: 0,
            expected_name: "Mesh".into(),
            expected_source_sha256: Some(before.sha256.clone()),
            part: None,
            start: None,
            limit: None,
        };
        let plan = optimize_preview(&path, &q)?;
        assert_eq!(plan.original_vertices, 7);
        assert_eq!(plan.candidate_vertices, 5);
        assert_eq!(plan.unused_vertices_removed, 1);
        assert_eq!(plan.identical_referenced_vertices_merged, 1);
        assert_eq!(plan.potential_decoded_bytes_saved, 64);
        assert_eq!(plan.triangles, 3);
        assert!(!plan.apply_enabled);
        assert_eq!(
            optimize_preview(&path, &q)?.candidate_index_bytes_sha256,
            plan.candidate_index_bytes_sha256
        );
        q.expected_source_sha256 = None;
        assert!(optimize_preview(&path, &q).is_err());
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }
    #[test]
    fn native_mesh_summary_and_pages_are_bounded_and_source_bound() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut t = vpx::read(&path)?;
        let mut p = vpx::gameitem::primitive::Primitive::default();
        p.name = "Mesh".into();
        p.use_3d_mesh = true;
        p.num_vertices = Some(4);
        p.num_indices = Some(3);
        let mut v = Vec::new();
        for (x, y) in [(0f32, 0f32), (1., 0.), (0., 1.), (2., 2.)] {
            for f in [x, y, 0., 0., 0., 1., 0., 0.] {
                v.extend(f.to_le_bytes());
            }
        }
        p.vertices_data = Some(v);
        p.indices_data = Some(vec![0, 0, 1, 0, 2, 0]);
        t.add_game_item(GameItemEnum::Primitive(Box::new(p)));
        vpx::write(&path, &t)?;
        let before = change_plan::fingerprint(&path)?;
        let mut q = Query {
            index: 0,
            expected_name: "Mesh".into(),
            expected_source_sha256: Some(before.sha256.clone()),
            part: Some(Part::Vertices),
            start: Some(1),
            limit: Some(2),
        };
        let page = inspect(&path, &q)?;
        let summary = page.summary.context("Missing summary")?;
        assert_eq!(summary.vertices, 4);
        assert_eq!(summary.unused_vertices, 1);
        assert_eq!(summary.boundary_index_edges, 3);
        assert_eq!(summary.degenerate_triangles, 0);
        assert_eq!(page.next_start, Some(3));
        assert_eq!(page.vertices[0].position, [1., 0., 0.]);
        q.part = Some(Part::Triangles);
        q.start = Some(0);
        assert_eq!(inspect(&path, &q)?.triangles[0].vertices, [0, 1, 2]);
        let face = obj_page(&path, &q)?;
        assert_eq!(face.obj_text, "f 3/3/3 2/2/2 1/1/1\n");
        q.part = Some(Part::Vertices);
        q.limit = Some(2);
        let first = obj_page(&path, &q)?;
        assert_eq!(first.next_start, Some(2));
        assert!(first.obj_text.contains("v 0 0 -0\nvt 0 1\nvn 0 0 -1\n"));
        q.start = Some(2);
        let second = obj_page(&path, &q)?;
        assert_eq!(second.next_start, None);
        let obj = dir.path().join("export.obj");
        std::fs::write(
            &obj,
            format!("{}{}{}", first.obj_text, second.obj_text, face.obj_text),
        )?;
        let imported = crate::mesh_asset::load(dir.path(), "export.obj")?;
        assert_eq!(imported.summary.triangles, 1);
        assert_eq!(imported.summary.vertices, 3); // unused vertex is discarded by importer
        q.expected_source_sha256 = None;
        assert!(obj_page(&path, &q).is_err());
        q.limit = Some(257);
        assert!(inspect(&path, &q).is_err());
        let audit_page = audit(
            &path,
            &AuditQuery {
                expected_source_sha256: Some(before.sha256.clone()),
                start_index: Some(0),
                limit: Some(1),
            },
        )?;
        assert_eq!(audit_page.page_totals.inspected_meshes, 1);
        assert_eq!(audit_page.page_totals.mesh_vertices, 4);
        assert_eq!(audit_page.page_totals.unused_vertices, 1);
        assert_eq!(audit_page.next_index, None);
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }
}
