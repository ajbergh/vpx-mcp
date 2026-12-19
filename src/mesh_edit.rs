//! Reviewed static primitive mesh installation. Only explicit mesh records
//! and the use-mesh flag change; transforms, rendering and physics survive.
use crate::{
    apply_asset, apply_plan, apply_property,
    change_plan::{self, Fingerprint, PlanValidation},
    item_create, item_patch, mesh_asset,
    structured_audit::{self, AuditQuery, ScriptParseStatus},
    workspace::Workspace,
};
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Read, Write},
    path::Path,
};
use vpin::vpx::{
    self,
    gameitem::{GameItemEnum, primitive::Primitive},
};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub expected_source_sha256: String,
    pub index: usize,
    pub expected_name: String,
    pub expected_use_3d_mesh: bool,
    pub mesh_path: String,
    pub expected_mesh_sha256: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub schema_version: u32,
    pub plan_id: String,
    pub operation: String,
    pub source_path: String,
    pub source: Fingerprint,
    pub index: usize,
    pub item_name: String,
    pub expected_use_3d_mesh: bool,
    pub version: u32,
    pub mesh: mesh_asset::Summary,
    pub original_stream_sha256: String,
    pub proposed_stream_sha256: String,
    pub proposed_stream_bytes: usize,
    pub apply_enabled: bool,
}
const MESH_TAGS: [[u8; 4]; 9] = [
    *b"M3DN", *b"M3VN", *b"M3CY", *b"M3CX", *b"M3DX", *b"M3FN", *b"M3CJ", *b"M3CI", *b"M3DI",
];
fn compress(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(bytes)?;
    Ok(encoder.finish()?)
}
pub(crate) fn decoded(path: &Path, index: usize) -> Result<Primitive> {
    let GameItemEnum::Primitive(p) =
        vpx::gameitem::read(&apply_property::read_item_at(path, index)?)?
    else {
        bail!("Target is not a primitive");
    };
    Ok(*p)
}
fn native_matches(p: &Primitive, m: &mesh_asset::Summary) -> Result<bool> {
    if !p.use_3d_mesh
        || p.num_vertices != Some(u32::try_from(m.vertices)?)
        || p.num_indices
            != Some(u32::try_from(
                m.triangles.checked_mul(3).context("Index overflow")?,
            )?)
        || p.compressed_animation_vertices_data.is_some()
        || p.compressed_animation_vertices_len.is_some()
        || p.vertices_data.is_some()
        || p.indices_data.is_some()
    {
        return Ok(false);
    }
    let Some(vertices) = &p.compressed_vertices_data else {
        return Ok(false);
    };
    let Some(indices) = &p.compressed_indices_data else {
        return Ok(false);
    };
    if p.compressed_vertices_len != Some(u32::try_from(vertices.len())?)
        || p.compressed_indices_len != Some(u32::try_from(indices.len())?)
    {
        return Ok(false);
    }
    // Bound inflation before invoking upstream typed mesh decoding.
    for (compressed, expected, hash) in [
        (vertices, m.vertices * 32, &m.vertex_bytes_sha256),
        (indices, m.triangles * 6, &m.index_bytes_sha256),
    ] {
        let mut bytes = Vec::new();
        flate2::read::ZlibDecoder::new(compressed.as_slice())
            .take(expected as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() != expected || change_plan::sha(&bytes) != *hash {
            return Ok(false);
        }
    }
    let Some(mesh) = p.read_mesh()? else {
        return Ok(false);
    };
    if mesh.vertices.len() != m.vertices || mesh.indices.len() != m.triangles {
        return Ok(false);
    }
    let v: Vec<u8> = mesh
        .vertices
        .iter()
        .flat_map(|v| v.vpx_encoded_vertex)
        .collect();
    let mut i = Vec::new();
    for f in mesh.indices {
        for k in [f.i0, f.i1, f.i2] {
            if k < 0 || k as usize >= m.vertices {
                return Ok(false);
            }
            i.extend(u16::try_from(k)?.to_le_bytes());
        }
    }
    Ok(change_plan::sha(&v) == m.vertex_bytes_sha256
        && change_plan::sha(&i) == m.index_bytes_sha256)
}
fn template(mesh: &mesh_asset::Mesh, version: u32) -> Result<Vec<u8>> {
    let d = tempfile::tempdir()?;
    let path = d.path().join("template.vpx");
    vpx::new_minimal_vpx(&path)?;
    let mut t = vpx::read(&path)?;
    t.version = vpx::version::Version::new(version);
    let mut p = Primitive::default();
    p.name = "MeshTemplate".into();
    p.use_3d_mesh = true;
    p.mesh_file_name = Some("ImportedMesh.obj".into());
    p.num_vertices = Some(u32::try_from(mesh.summary.vertices)?);
    p.num_indices = Some(u32::try_from(mesh.summary.triangles * 3)?);
    let vertices = compress(&mesh.vertex_bytes)?;
    let indices = compress(&mesh.index_bytes)?;
    p.compressed_vertices_len = Some(u32::try_from(vertices.len())?);
    p.compressed_indices_len = Some(u32::try_from(indices.len())?);
    p.compressed_vertices_data = Some(vertices);
    p.compressed_indices_data = Some(indices);
    t.add_game_item(GameItemEnum::Primitive(Box::new(p)));
    vpx::write(&path, &t)?;
    let raw = apply_property::read_item_at(&path, 0)?;
    if !native_matches(&decoded(&path, 0)?, &mesh.summary)? {
        bail!("Generated native mesh readback mismatch");
    }
    let mut records = Vec::new();
    item_patch::walk(&raw, |tag, r| {
        if MESH_TAGS.contains(&tag) {
            records.extend_from_slice(&raw[r]);
        }
        Ok(())
    })?;
    Ok(records)
}
pub(crate) fn patch(
    raw: &[u8],
    p: &Primitive,
    mesh: &mesh_asset::Mesh,
    version: u32,
) -> Result<Vec<u8>> {
    if p.is_locked
        || p.is_playfield()
        || p.compressed_animation_vertices_data.is_some()
        || p.compressed_animation_vertices_len.is_some()
        || p.min_aa_bound.is_some()
        || p.max_aa_bound.is_some()
    {
        bail!("Locked/playfield/animated or explicitly bounded primitive is outside mesh policy");
    }
    let mut tags = BTreeMap::new();
    item_patch::walk(raw, |tag, r| {
        if &tag == b"M3AY" || &tag == b"M3AX" || (&tag[..2] == b"M3" && !MESH_TAGS.contains(&tag)) {
            bail!("Unknown or animated mesh record");
        }
        if MESH_TAGS.contains(&tag) || &tag == b"U3DM" {
            if tags.insert(tag, r).is_some() {
                bail!("Duplicate mesh record");
            }
        }
        Ok(())
    })?;
    let flag = tags.get(b"U3DM").context("Missing explicit mesh flag")?;
    if &raw[flag.start + 8..flag.end] != u32::from(p.use_3d_mesh).to_le_bytes().as_slice() {
        bail!("Noncanonical mesh flag");
    }
    // Only a built-in shape with no mesh records, or a complete static
    // compressed/uncompressed mesh, is eligible. Never silently discard
    // partial or mixed mesh representations.
    let has = |tag: &[u8; 4]| tags.contains_key(tag);
    let compressed = has(b"M3VN")
        && has(b"M3FN")
        && has(b"M3CY")
        && has(b"M3CX")
        && has(b"M3CJ")
        && has(b"M3CI")
        && !has(b"M3DX")
        && !has(b"M3DI");
    let plain = has(b"M3VN")
        && has(b"M3FN")
        && has(b"M3DX")
        && has(b"M3DI")
        && !has(b"M3CY")
        && !has(b"M3CX")
        && !has(b"M3CJ")
        && !has(b"M3CI");
    if (p.use_3d_mesh && !(compressed || plain)) || (!p.use_3d_mesh && tags.len() != 1) {
        bail!("Unsupported original mesh representation");
    }
    if p.use_3d_mesh {
        let n = p.num_vertices.context("Missing original vertex count")? as usize;
        let count = p.num_indices.context("Missing original index count")? as usize;
        if n < 3 || n > 65535 || count < 3 || count > 300000 || count % 3 != 0 {
            bail!("Original mesh exceeds policy");
        }
        // Validate old buffers with bounded inflation; do not normalize them.
        if compressed {
            for (data, len, expected) in [
                (
                    &p.compressed_vertices_data,
                    p.compressed_vertices_len,
                    n * 32,
                ),
                (
                    &p.compressed_indices_data,
                    p.compressed_indices_len,
                    count * 2,
                ),
            ] {
                let b = data.as_ref().context("Missing old compressed mesh data")?;
                if len != Some(u32::try_from(b.len())?) {
                    bail!("Old compressed length mismatch");
                }
                let mut out = Vec::new();
                flate2::read::ZlibDecoder::new(b.as_slice())
                    .take(expected as u64 + 1)
                    .read_to_end(&mut out)?;
                if out.len() != expected {
                    bail!("Old mesh decoded length mismatch");
                }
            }
        } else if p.vertices_data.as_ref().map(Vec::len) != Some(n * 32)
            || p.indices_data.as_ref().map(Vec::len) != Some(count * 2)
        {
            bail!("Old uncompressed mesh length mismatch");
        }
    }
    let records = template(mesh, version)?;
    let mut out = raw[..4].to_vec();
    let mut inserted = false;
    item_patch::walk(raw, |tag, r| {
        if MESH_TAGS.contains(&tag) {
            if !inserted {
                out.extend_from_slice(&records);
                inserted = true;
            }
        } else if &tag == b"U3DM" {
            out.extend_from_slice(&raw[r.start..r.start + 8]);
            out.extend(1u32.to_le_bytes());
        } else {
            out.extend_from_slice(&raw[r]);
        }
        Ok(())
    })?;
    if !inserted {
        out.extend(records);
    }
    out.extend_from_slice(&raw[raw.len() - 8..]);
    let GameItemEnum::Primitive(after) = vpx::gameitem::read(&out)? else {
        bail!("Unexpected mesh item type");
    };
    if after.name != p.name || !native_matches(&after, &mesh.summary)? {
        bail!("Mesh patch typed readback mismatch");
    }
    Ok(out)
}
pub(crate) fn plan_at(path: &Path, relative: &str, assets: &Path, e: &Edit) -> Result<Plan> {
    let source = change_plan::fingerprint(path)?;
    if source.sha256 != e.expected_source_sha256 {
        bail!("Source revision mismatch");
    }
    let mut f = vpx::open(path)?;
    let version = f.read_version()?.u32();
    if !matches!(version, 1072 | 1080) || f.read_gamedata()?.locked.unwrap_or(0) & 1 != 0 {
        bail!("Unsupported format or locked table");
    }
    let items = f.read_gameitems()?;
    if items
        .get(e.index)
        .is_none_or(|v| v.name() != e.expected_name)
        || items
            .iter()
            .filter(|v| v.name().eq_ignore_ascii_case(&e.expected_name))
            .count()
            != 1
    {
        bail!("Ambiguous primitive identity");
    }
    let raw = apply_property::read_item_at(path, e.index)?;
    let GameItemEnum::Primitive(p) = vpx::gameitem::read(&raw)? else {
        bail!("Target is not a primitive");
    };
    if p.name != e.expected_name || p.use_3d_mesh != e.expected_use_3d_mesh {
        bail!("Primitive identity or mesh flag changed");
    }
    let mesh = mesh_asset::load(assets, &e.mesh_path)?;
    if mesh.summary.fingerprint.sha256 != e.expected_mesh_sha256 {
        bail!("Mesh input fingerprint mismatch");
    }
    let proposed = patch(&raw, &p, &mesh, version)?;
    if proposed == raw {
        bail!("Mesh replacement is unchanged");
    }
    let mut plan = Plan {
        schema_version: 1,
        plan_id: String::new(),
        operation: "preview_primitive_mesh".into(),
        source_path: relative.into(),
        source,
        index: e.index,
        item_name: e.expected_name.clone(),
        expected_use_3d_mesh: e.expected_use_3d_mesh,
        version,
        mesh: mesh.summary,
        original_stream_sha256: change_plan::sha(&raw),
        proposed_stream_sha256: change_plan::sha(&proposed),
        proposed_stream_bytes: proposed.len(),
        apply_enabled: false,
    };
    let mut bytes = b"vpx-mcp-primitive-mesh-v1\0".to_vec();
    bytes.extend(serde_json::to_vec(&plan)?);
    plan.plan_id = change_plan::sha(&bytes);
    if change_plan::fingerprint(path)? != plan.source {
        bail!("Source changed during planning");
    }
    Ok(plan)
}
pub fn plan(path: &Path, relative: &str, e: &Edit) -> Result<Plan> {
    plan_at(path, relative, &crate::asset_plan::configured_root()?, e)
}
pub(crate) fn validate_at(
    path: &Path,
    relative: &str,
    assets: &Path,
    p: &Plan,
) -> Result<PlanValidation> {
    let q = plan_at(
        path,
        relative,
        assets,
        &Edit {
            expected_source_sha256: p.source.sha256.clone(),
            index: p.index,
            expected_name: p.item_name.clone(),
            expected_use_3d_mesh: p.expected_use_3d_mesh,
            mesh_path: p.mesh.path.clone(),
            expected_mesh_sha256: p.mesh.fingerprint.sha256.clone(),
        },
    )?;
    if serde_json::to_vec(&q)? != serde_json::to_vec(p)? {
        bail!("Mesh manifest differs from recomputed preview");
    }
    Ok(PlanValidation {
        schema_version: 1,
        plan_id: q.plan_id,
        source: q.source,
        status: "matches_current_source_preview_only".into(),
        apply_enabled: false,
    })
}
pub fn validate_plan(path: &Path, relative: &str, p: &Plan) -> Result<PlanValidation> {
    validate_at(path, relative, &crate::asset_plan::configured_root()?, p)
}
pub(crate) fn matches_plan(path: &Path, p: &Plan) -> Result<bool> {
    let raw = apply_property::read_item_at(path, p.index)?;
    if raw.len() != p.proposed_stream_bytes || change_plan::sha(&raw) != p.proposed_stream_sha256 {
        return Ok(false);
    }
    let GameItemEnum::Primitive(v) = vpx::gameitem::read(&raw)? else {
        return Ok(false);
    };
    Ok(v.name == p.item_name && native_matches(&v, &p.mesh)?)
}
pub(crate) fn apply(
    source_root: &Path,
    output_root: &Path,
    assets: &Path,
    name: &str,
    p: &Plan,
    before_publish: impl FnOnce(&Fingerprint) -> Result<()>,
) -> Result<serde_json::Value> {
    let source = Workspace::new(source_root)?.resolve(&p.source_path)?;
    let root = apply_plan::output_directory(source_root, output_root)?;
    let assets = apply_asset::asset_root(source_root, output_root, assets)?;
    let target = apply_plan::output_path(&root, name)?;
    validate_at(&source, &p.source_path, &assets, p)?;
    apply_plan::require_mac(&source)?;
    let mesh = mesh_asset::load(&assets, &p.mesh.path)?;
    if mesh.summary != p.mesh {
        bail!("Reviewed mesh changed");
    }
    let mut stage = tempfile::Builder::new()
        .prefix(".vpx-mcp-stage-")
        .suffix(".vpx")
        .tempfile_in(&root)?;
    {
        let mut input = File::open(&source)?;
        io::copy(&mut input, stage.as_file_mut())?;
        stage.as_file_mut().flush()?;
    }
    if change_plan::fingerprint(stage.path())? != p.source {
        bail!("Staging source mismatch");
    }
    let (data, mut streams) = apply_plan::snapshot(stage.path())?;
    let slot = item_create::item_path(p.index);
    let raw = apply_property::read_item_at(stage.path(), p.index)?;
    if streams.remove(&slot) != Some((raw.len() as u64, p.original_stream_sha256.clone())) {
        bail!("Original mesh stream mismatch");
    }
    let expected = patch(&raw, &decoded(stage.path(), p.index)?, &mesh, p.version)?;
    if expected.len() != p.proposed_stream_bytes
        || change_plan::sha(&expected) != p.proposed_stream_sha256
    {
        bail!("Mesh patch differs from review");
    }
    {
        let mut c = cfb::open_rw(stage.path())?;
        c.create_stream(&slot)?.write_all(&expected)?;
        c.flush()?;
    }
    let mac = vpx::open(stage.path())?.compute_mac()?;
    {
        let mut c = cfb::open_rw(stage.path())?;
        c.create_stream("/GameStg/MAC")?.write_all(&mac)?;
        c.flush()?;
    }
    apply_plan::require_mac(stage.path())?;
    let (after, mut after_streams) = apply_plan::snapshot(stage.path())?;
    if after_streams.remove(&slot)
        != Some((expected.len() as u64, p.proposed_stream_sha256.clone()))
        || after != data
        || after_streams != streams
        || !matches_plan(stage.path(), p)?
    {
        bail!("Unexpected mesh edit side effects");
    }
    let audit = structured_audit::audit(
        stage.path(),
        &AuditQuery {
            limit: Some(1),
            ..Default::default()
        },
    )?;
    if audit.script_parse_status == ScriptParseStatus::ParserErrorReported {
        bail!("Staged script parser error");
    }
    stage.as_file().sync_all()?;
    let output = change_plan::fingerprint(stage.path())?;
    if change_plan::fingerprint(&source)? != p.source
        || mesh_asset::load(&assets, &p.mesh.path)?.summary != p.mesh
    {
        bail!("Source or mesh changed before publication");
    }
    before_publish(&output)?;
    stage
        .persist_noclobber(&target)
        .map_err(|e| e.error)
        .context("Cannot publish mesh without overwrite")?;
    Ok(
        serde_json::json!({"schema_version":1,"operation":"primitive_mesh","plan_id":p.plan_id,"output_name":name,
        "source":p.source,"output":output,"index":p.index,"item_name":p.item_name,"mesh":p.mesh,
        "gamedata_unchanged":true,"unchanged_other_streams":streams.len(),"mac_verified":true,"source_unchanged":true,"runtime_tested":false}),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn install_glb_preserves_source_and_nonmesh_state() -> Result<()> {
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let assets = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut t = vpx::read(&path)?;
        let mut p = Primitive::default();
        p.name = "Model".into();
        p.position.x = 123.0;
        p.friction = 0.7;
        t.add_game_item(GameItemEnum::Primitive(Box::new(p)));
        vpx::write(&path, &t)?;
        let asset = assets.path().join("triangle.glb");
        std::fs::write(&asset, crate::mesh_asset::tests::glb_fixture())?;
        let before = change_plan::fingerprint(&path)?;
        let e = Edit {
            expected_source_sha256: before.sha256.clone(),
            index: 0,
            expected_name: "Model".into(),
            expected_use_3d_mesh: false,
            mesh_path: "triangle.glb".into(),
            expected_mesh_sha256: change_plan::fingerprint(&asset)?.sha256,
        };
        let p = plan_at(&path, "source.vpx", assets.path(), &e)?;
        apply(
            src.path(),
            out.path(),
            assets.path(),
            "edited.vpx",
            &p,
            |_| Ok(()),
        )?;
        let target = out.path().join("edited.vpx");
        assert!(matches_plan(&target, &p)?);
        let after = decoded(&target, 0)?;
        assert_eq!(after.position.x, 123.0);
        assert_eq!(after.friction, 0.7);
        let nonmesh = |raw: &[u8]| -> Result<Vec<u8>> {
            let mut bytes = Vec::new();
            item_patch::walk(raw, |tag, r| {
                if !MESH_TAGS.contains(&tag) && &tag != b"U3DM" {
                    bytes.extend_from_slice(&raw[r]);
                }
                Ok(())
            })?;
            Ok(bytes)
        };
        assert_eq!(
            nonmesh(&apply_property::read_item_at(&path, 0)?)?,
            nonmesh(&apply_property::read_item_at(&target, 0)?)?
        );
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }
    #[test]
    fn install_and_replace_static_mesh_preserves_nonmesh_records() -> Result<()> {
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let next = tempfile::tempdir()?;
        let assets = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut t = vpx::read(&path)?;
        let mut p = Primitive::default();
        p.name = "Target".into();
        p.position.x = 123.0;
        p.friction = 0.7;
        t.add_game_item(GameItemEnum::Primitive(Box::new(p)));
        vpx::write(&path, &t)?;
        let mesh_path = assets.path().join("triangle.obj");
        std::fs::write(&mesh_path, crate::mesh_asset::tests::TRIANGLE)?;
        let before = change_plan::fingerprint(&path)?;
        let mut e = Edit {
            expected_source_sha256: before.sha256.clone(),
            index: 0,
            expected_name: "Target".into(),
            expected_use_3d_mesh: false,
            mesh_path: "triangle.obj".into(),
            expected_mesh_sha256: change_plan::fingerprint(&mesh_path)?.sha256,
        };
        let plan = plan_at(&path, "source.vpx", assets.path(), &e)?;
        let old = apply_property::read_item_at(&path, 0)?;
        apply(
            src.path(),
            out.path(),
            assets.path(),
            "first.vpx",
            &plan,
            |_| Ok(()),
        )?;
        let first = out.path().join("first.vpx");
        assert!(matches_plan(&first, &plan)?);
        let other_records = |raw: &[u8]| -> Result<Vec<u8>> {
            let mut out = Vec::new();
            item_patch::walk(raw, |tag, r| {
                if !MESH_TAGS.contains(&tag) && &tag != b"U3DM" {
                    out.extend_from_slice(&raw[r]);
                }
                Ok(())
            })?;
            Ok(out)
        };
        assert_eq!(
            other_records(&old)?,
            other_records(&apply_property::read_item_at(&first, 0)?)?
        );
        std::fs::write(
            &mesh_path,
            crate::mesh_asset::tests::TRIANGLE.replace("v 1 0 1", "v 2 0 1"),
        )?;
        assert!(
            apply(
                src.path(),
                out.path(),
                assets.path(),
                "stale.vpx",
                &plan,
                |_| Ok(())
            )
            .is_err()
        );
        e.expected_source_sha256 = change_plan::fingerprint(&first)?.sha256;
        e.expected_use_3d_mesh = true;
        e.expected_mesh_sha256 = change_plan::fingerprint(&mesh_path)?.sha256;
        let q = plan_at(&first, "first.vpx", assets.path(), &e)?;
        apply(
            out.path(),
            next.path(),
            assets.path(),
            "second.vpx",
            &q,
            |_| Ok(()),
        )?;
        let second = next.path().join("second.vpx");
        assert!(matches_plan(&second, &q)?);
        assert_eq!(
            other_records(&old)?,
            other_records(&apply_property::read_item_at(&second, 0)?)?
        );
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }
}
