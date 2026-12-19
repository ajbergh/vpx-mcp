//! Dependency-aware reviewed simulation. Every step is planned against the
//! actual preceding private VPX state. No user table is mutated by preview.
use crate::{
    apply_asset, apply_plan, asset_create, asset_plan, asset_remove,
    change_plan::{self, Fingerprint, PlanValidation},
    collection_edit, geometry, geometry_edit, item_create, item_remove, material_create,
    modern_material, property_plan, reference_edit, table_plan, table_reference,
    transaction::{self, ReviewedPlan},
    typed_property,
    workspace::Workspace,
};
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

pub(crate) const MAX_STEPS: usize = 16;
const MAX_MANIFEST: usize = 48 * 1024;
const MAX_TABLE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_CUMULATIVE_TABLE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_MEDIA_BYTES: u64 = 32 * 1024 * 1024;
const STAGE: &str = "stage.vpx";

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(
    tag = "kind",
    content = "edit",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum Step {
    ItemAppend(item_create::Edit),
    GeometryAppend(geometry::Edit),
    ItemDuplicate(item_create::DuplicateEdit),
    ItemRemove(item_remove::Edit),
    AssetAppend(asset_create::Edit),
    ImageReplacement(asset_plan::Edit),
    SoundReplacement(asset_plan::Edit),
    AssetRemove(asset_remove::Edit),
    MaterialAppend(material_create::Edit),
    ModernMaterial(modern_material::Edit),
    Collection(collection_edit::Edit),
    CatalogRemove(crate::catalog_remove::Edit),
    ItemRename(crate::item_rename::Edit),
    ObjectProperty(property_plan::Edit),
    TypedProperty(typed_property::Edit),
    ObjectReference(reference_edit::Edit),
    TableProperty(table_plan::Edit),
    TableReference(table_reference::Edit),
    ControlPoints(geometry_edit::Edit),
    PointTopology(geometry_edit::TopologyEdit),
    PrimitiveMesh(crate::mesh_edit::Edit),
    FullScript(change_plan::FullEdit),
    ScriptFragment(change_plan::Edit),
}
impl Step {
    fn needs_assets(&self) -> bool {
        matches!(
            self,
            Self::AssetAppend(_)
                | Self::ImageReplacement(_)
                | Self::SoundReplacement(_)
                | Self::PrimitiveMesh(_)
        )
    }
    fn prepare(
        &self,
        path: &Path,
        original: &str,
        hash: &str,
        assets: Option<&Path>,
    ) -> Result<ReviewedPlan> {
        // All requests identify the one original revision, not an unpublished
        // temporary file. Only the internal planner receives the actual
        // intermediate file fingerprint. Expected old values remain intact.
        macro_rules! prepare {
            ($e:expr,$variant:ident,$planner:path) => {{
                let mut e = $e.clone();
                if e.expected_source_sha256 != original {
                    bail!("Every step must bind the original source SHA-256");
                }
                e.expected_source_sha256 = hash.into();
                ReviewedPlan::$variant($planner(path, STAGE, &e)?)
            }};
        }
        Ok(match self {
            Self::ItemAppend(e) => prepare!(e, ItemAppend, item_create::plan),
            Self::GeometryAppend(e) => prepare!(e, ItemAppend, item_create::plan_geometry),
            Self::ItemDuplicate(e) => prepare!(e, ItemAppend, item_create::plan_duplicate),
            Self::ItemRemove(e) => prepare!(e, ItemRemove, item_remove::plan),
            Self::AssetAppend(e) => {
                let mut e = e.clone();
                if e.expected_source_sha256 != original {
                    bail!("Asset step source mismatch");
                }
                e.expected_source_sha256 = hash.into();
                ReviewedPlan::AssetAppend(asset_create::plan_at(
                    path,
                    STAGE,
                    assets.context("Asset root required")?,
                    &e,
                )?)
            }
            Self::ImageReplacement(e) | Self::SoundReplacement(e) => {
                let mut e = e.clone();
                if e.expected_source_sha256 != original {
                    bail!("Asset replacement source mismatch");
                }
                e.expected_source_sha256 = hash.into();
                let kind = if matches!(self, Self::ImageReplacement(_)) {
                    asset_plan::Kind::Image
                } else {
                    asset_plan::Kind::Sound
                };
                ReviewedPlan::Asset(asset_plan::plan_at(
                    path,
                    STAGE,
                    assets.context("Asset root required")?,
                    kind,
                    &e,
                )?)
            }
            Self::PrimitiveMesh(e) => {
                let mut e = e.clone();
                if e.expected_source_sha256 != original {
                    bail!("Mesh step source mismatch");
                }
                e.expected_source_sha256 = hash.into();
                ReviewedPlan::MeshEdit(crate::mesh_edit::plan_at(
                    path,
                    STAGE,
                    assets.context("Asset root required")?,
                    &e,
                )?)
            }
            Self::AssetRemove(e) => prepare!(e, AssetRemove, asset_remove::plan),
            Self::MaterialAppend(e) => prepare!(e, MaterialAppend, material_create::plan),
            Self::ModernMaterial(e) => prepare!(e, ModernMaterial, modern_material::plan),
            Self::Collection(e) => prepare!(e, Collection, collection_edit::plan),
            Self::CatalogRemove(e) => prepare!(e, CatalogRemove, crate::catalog_remove::plan),
            Self::ItemRename(e) => prepare!(e, ItemRename, crate::item_rename::plan),
            Self::ObjectProperty(e) => prepare!(e, Property, property_plan::plan),
            Self::TypedProperty(e) => prepare!(e, TypedProperty, typed_property::plan),
            Self::ObjectReference(e) => prepare!(e, Reference, reference_edit::plan),
            Self::TableProperty(e) => prepare!(e, Table, table_plan::plan),
            Self::TableReference(e) => prepare!(e, TableReference, table_reference::plan),
            Self::ControlPoints(e) => prepare!(e, GeometryEdit, geometry_edit::plan),
            Self::PointTopology(e) => prepare!(e, GeometryEdit, geometry_edit::plan_topology),
            Self::FullScript(e) => prepare!(e, Script, change_plan::plan_full),
            Self::ScriptFragment(e) => prepare!(e, Script, change_plan::plan),
        })
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub expected_source_sha256: String,
    pub steps: Vec<Step>,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub before_state_sha256: String,
    pub after_state_sha256: String,
    /// Original typed plan, excluding only private-file identity and derived
    /// plan ID. Contains the resolved indices, expected values and hashes.
    pub reviewed_intent: Value,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub schema_version: u32,
    pub operation: String,
    pub plan_id: String,
    pub source_path: String,
    pub source: Fingerprint,
    pub edit: Edit,
    pub evidence: Vec<Evidence>,
    pub final_state_sha256: String,
    pub apply_enabled: bool,
}
impl Plan {
    pub(crate) fn needs_assets(&self) -> bool {
        self.edit.steps.iter().any(Step::needs_assets)
    }
}
fn configured(edit: &Edit) -> Result<Option<PathBuf>> {
    if edit.steps.iter().any(Step::needs_assets) {
        Ok(Some(asset_plan::configured_root()?))
    } else {
        Ok(None)
    }
}
/// Bind logical stream content, not CFB allocation or temporary file
/// metadata. Verify MAC independently. Include all streams except MAC,
/// including Version, GameData, scripts, media and unrelated unknown data.
pub(crate) fn state(path: &Path) -> Result<String> {
    apply_plan::require_mac(path)?;
    let (data, streams) = apply_plan::snapshot(path)?;
    let mut normalized = BTreeMap::new();
    for (p, v) in streams {
        let key = p
            .to_str()
            .context("Non-UTF8 compound stream path")?
            .replace('\\', "/");
        if normalized.insert(key, v).is_some() {
            bail!("Ambiguous normalized stream path");
        }
    }
    let mut bytes = b"vpx-mcp-sequence-state-v1\0".to_vec();
    bytes.extend(serde_json::to_vec(&(
        change_plan::sha(&data),
        data.len(),
        normalized,
    ))?);
    Ok(change_plan::sha(&bytes))
}
fn intent(plan: &ReviewedPlan) -> Result<Value> {
    let mut v = serde_json::to_value(plan)?;
    let o = v.as_object_mut().context("Expected typed plan object")?;
    for k in ["source", "source_path", "plan_id"] {
        o.remove(k);
    }
    if let Some(e) = o.get_mut("edit").and_then(Value::as_object_mut) {
        e.remove("expected_source_sha256");
    }
    Ok(v)
}
fn check_media(root: &Path, relative: &str, expected: &str) -> Result<()> {
    let path = asset_plan::resolve(root, relative)?;
    let len = fs::metadata(&path)?.len();
    if len == 0 || len > MAX_MEDIA_BYTES {
        bail!("Reviewed media size outside sequence policy");
    }
    let fp = change_plan::fingerprint(&path)?;
    if fp.bytes != len || fp.sha256 != expected {
        bail!("Reviewed asset changed");
    }
    Ok(())
}
fn check_inputs(edit: &Edit, assets: Option<&Path>) -> Result<()> {
    for step in &edit.steps {
        match step {
            Step::PrimitiveMesh(e) => {
                let m =
                    crate::mesh_asset::load(assets.context("Asset root required")?, &e.mesh_path)?;
                if m.summary.fingerprint.sha256 != e.expected_mesh_sha256 {
                    bail!("Reviewed mesh changed");
                }
            }
            Step::AssetAppend(e) => check_media(
                assets.context("Asset root required")?,
                &e.asset_path,
                &e.expected_asset_sha256,
            )?,
            Step::ImageReplacement(e) | Step::SoundReplacement(e) => check_media(
                assets.context("Asset root required")?,
                &e.replacement_path,
                &e.expected_replacement_sha256,
            )?,
            _ => {}
        }
    }
    Ok(())
}
fn table_fingerprint(path: &Path) -> Result<Fingerprint> {
    let len = fs::metadata(path)?.len();
    if len == 0 || len > MAX_TABLE_BYTES {
        bail!("Table size outside sequence policy");
    }
    let fp = change_plan::fingerprint(path)?;
    if fp.bytes != len {
        bail!("Table changed during fingerprinting");
    }
    Ok(fp)
}
fn plan_id(p: &Plan) -> Result<String> {
    let mut unsigned = p.clone();
    unsigned.plan_id.clear();
    let mut bytes = b"vpx-mcp-sequence-v1\0".to_vec();
    bytes.extend(serde_json::to_vec(&unsigned)?);
    Ok(change_plan::sha(&bytes))
}
fn hash_shape(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
/// Cheap rejection of malformed, inconsistent or stale manifests before
/// allocating a simulation directory or hashing private intermediates.
fn validate_header(path: &Path, relative: &str, p: &Plan) -> Result<()> {
    if p.schema_version != 1
        || p.operation != "preview_sequential_authoring"
        || p.apply_enabled
        || p.source_path != relative
        || p.source.schema_version != 1
        || p.source.sha256 != p.edit.expected_source_sha256
        || !(2..=MAX_STEPS).contains(&p.edit.steps.len())
        || p.evidence.len() != p.edit.steps.len()
        || serde_json::to_vec(p)?.len() > MAX_MANIFEST
    {
        bail!("Unsupported or oversized sequence manifest");
    }
    if !hash_shape(&p.source.sha256)
        || !hash_shape(&p.final_state_sha256)
        || !hash_shape(&p.plan_id)
        || p.evidence.iter().any(|e| {
            !hash_shape(&e.before_state_sha256)
                || !hash_shape(&e.after_state_sha256)
                || !e.reviewed_intent.is_object()
        })
        || p.evidence
            .windows(2)
            .any(|w| w[0].after_state_sha256 != w[1].before_state_sha256)
        || p.evidence
            .last()
            .is_none_or(|e| e.after_state_sha256 != p.final_state_sha256)
        || plan_id(p)? != p.plan_id
    {
        bail!("Malformed or inconsistent sequence evidence");
    }
    if table_fingerprint(path)? != p.source {
        bail!("Reviewed sequence source changed");
    }
    Ok(())
}
struct Simulation {
    plan: Plan,
    _scratch: tempfile::TempDir,
    final_path: PathBuf,
    in_place_steps: usize,
}
fn simulate(
    source: &Path,
    relative: &str,
    edit: &Edit,
    assets: Option<&Path>,
    scratch: tempfile::TempDir,
) -> Result<Simulation> {
    simulate_with_mode(source, relative, edit, assets, scratch, true)
}
fn simulate_with_mode(
    source: &Path,
    relative: &str,
    edit: &Edit,
    assets: Option<&Path>,
    scratch: tempfile::TempDir,
    optimize: bool,
) -> Result<Simulation> {
    if !(2..=MAX_STEPS).contains(&edit.steps.len()) {
        bail!("Sequence must contain 2–16 steps");
    }
    if serde_json::to_vec(edit)?.len() > MAX_MANIFEST {
        bail!("Sequence exceeds manifest policy");
    }
    // Script is deliberately last: structural steps retain their existing
    // script/dependency gates, and no runtime execution is performed.
    if edit.steps.iter().enumerate().any(|(i, s)| {
        matches!(s, Step::FullScript(_) | Step::ScriptFragment(_)) && i + 1 != edit.steps.len()
    }) {
        bail!("Script edits must be the last step");
    }
    let source_fp = table_fingerprint(source)?;
    if source_fp.sha256 != edit.expected_source_sha256 {
        bail!("Source revision or size outside sequence policy");
    }
    let original_state = state(source)?;
    check_inputs(edit, assets)?;
    let mut current = scratch.path().join("a");
    let mut next = scratch.path().join("b");
    fs::create_dir(&current)?;
    fs::create_dir(&next)?;
    {
        let mut input = File::open(source)?;
        let mut output = File::create(current.join(STAGE))?;
        io::copy(&mut input, &mut output)?;
        output.sync_all()?;
    }
    if change_plan::fingerprint(&current.join(STAGE))? != source_fp {
        bail!("Private source copy mismatch");
    }
    let mut before = original_state;
    let mut evidence = Vec::new();
    let mut cumulative = source_fp.bytes;
    let mut in_place_steps = 0;
    for (i, step) in edit.steps.iter().enumerate() {
        let path = current.join(STAGE);
        let fp = table_fingerprint(&path)?;
        if state(&path)? != before {
            bail!("Intermediate state mismatch");
        }
        let plan = step
            .prepare(&path, &source_fp.sha256, &fp.sha256, assets)
            .with_context(|| format!("Sequence step {} planning failed", i + 1))?;
        let reviewed_intent = intent(&plan)?;
        // Reuse each existing operation's exact byte, dependency, typed
        // readback and parser gates. Only private outputs are published here.
        let in_place = optimize
            && crate::sequence_stage::apply(&path, &plan, assets).with_context(|| {
                format!("Sequence step {} private-stage verification failed", i + 1)
            })?;
        let after_path = if in_place {
            in_place_steps += 1;
            path.clone()
        } else {
            transaction::apply_reviewed(&plan, &current, &next, assets, STAGE, |_| Ok(()))
                .with_context(|| format!("Sequence step {} verification failed", i + 1))?;
            next.join(STAGE)
        };
        cumulative = cumulative
            .checked_add(table_fingerprint(&after_path)?.bytes)
            .context("Sequence size overflow")?;
        if cumulative > MAX_CUMULATIVE_TABLE_BYTES {
            bail!("Cumulative intermediate table sizes exceed sequence policy");
        }
        let after = state(&after_path)?;
        evidence.push(Evidence {
            before_state_sha256: before,
            after_state_sha256: after.clone(),
            reviewed_intent,
        });
        if serde_json::to_vec(&evidence)?.len() > MAX_MANIFEST {
            bail!("Intermediate evidence exceeds sequence manifest policy");
        }
        before = after;
        if !in_place {
            fs::remove_file(path)?;
            std::mem::swap(&mut current, &mut next);
        }
    }
    if change_plan::fingerprint(source)? != source_fp {
        bail!("Source changed during simulation");
    }
    check_inputs(edit, assets)?;
    let mut plan = Plan {
        schema_version: 1,
        operation: "preview_sequential_authoring".into(),
        plan_id: String::new(),
        source_path: relative.into(),
        source: source_fp,
        edit: edit.clone(),
        evidence,
        final_state_sha256: before,
        apply_enabled: false,
    };
    plan.plan_id = plan_id(&plan)?;
    if serde_json::to_vec(&plan)?.len() > MAX_MANIFEST {
        bail!("Reviewed sequence exceeds 48 KiB manifest policy");
    }
    Ok(Simulation {
        plan,
        _scratch: scratch,
        final_path: current.join(STAGE),
        in_place_steps,
    })
}
fn compare(expected: &Plan, actual: &Plan) -> Result<()> {
    if serde_json::to_vec(expected)? != serde_json::to_vec(actual)? {
        bail!("Sequence differs from recomputed ordered evidence");
    }
    Ok(())
}
pub(crate) fn plan_at(
    path: &Path,
    relative: &str,
    edit: &Edit,
    assets: Option<&Path>,
) -> Result<Plan> {
    Ok(simulate(path, relative, edit, assets, tempfile::tempdir()?)?.plan)
}
pub fn plan(path: &Path, relative: &str, edit: &Edit) -> Result<Plan> {
    plan_at(path, relative, edit, configured(edit)?.as_deref())
}
pub(crate) fn validate_at(
    path: &Path,
    relative: &str,
    p: &Plan,
    assets: Option<&Path>,
) -> Result<PlanValidation> {
    validate_header(path, relative, p)?;
    let rebuilt = plan_at(path, relative, &p.edit, assets)?;
    compare(p, &rebuilt)?;
    Ok(PlanValidation {
        schema_version: 1,
        plan_id: rebuilt.plan_id,
        source: rebuilt.source,
        status: "matches_current_source_and_ordered_preview".into(),
        apply_enabled: false,
    })
}
pub fn validate_plan(path: &Path, relative: &str, p: &Plan) -> Result<PlanValidation> {
    validate_at(path, relative, p, configured(&p.edit)?.as_deref())
}
pub(crate) fn matches_plan(path: &Path, p: &Plan) -> Result<bool> {
    Ok(state(path)? == p.final_state_sha256)
}
pub(crate) fn apply(
    source_root: &Path,
    output_root: &Path,
    assets: Option<&Path>,
    name: &str,
    p: &Plan,
    before_publish: impl FnOnce(&Fingerprint) -> Result<()>,
) -> Result<Value> {
    let source = Workspace::new(source_root)?.resolve(&p.source_path)?;
    validate_header(&source, &p.source_path, p)?;
    let root = apply_plan::output_directory(source_root, output_root)?;
    let target = apply_plan::output_path(&root, name)?;
    let assets = if p.needs_assets() {
        Some(apply_asset::asset_root(
            source_root,
            output_root,
            assets.context("Asset root required")?,
        )?)
    } else {
        None
    };
    let simulation = simulate(
        &source,
        &p.source_path,
        &p.edit,
        assets.as_deref(),
        tempfile::tempdir_in(&root)?,
    )?;
    compare(p, &simulation.plan)?;
    // The simulation directory was created inside the output root.
    // Publish its verified final stage directly, without another file copy.
    let stage = tempfile::TempPath::try_from_path(simulation.final_path.clone())?;
    if !matches_plan(&stage, p)? {
        bail!("Final sequence state mismatch");
    }
    std::fs::OpenOptions::new()
        .write(true)
        .open(&stage)?
        .sync_all()?;
    let output = change_plan::fingerprint(&stage)?;
    if change_plan::fingerprint(&source)? != p.source {
        bail!("Source changed before publication");
    }
    check_inputs(&p.edit, assets.as_deref())?;
    before_publish(&output)?;
    stage
        .persist_noclobber(&target)
        .map_err(|e| e.error)
        .context("Cannot publish sequence without overwrite")?;
    Ok(
        serde_json::json!({"schema_version":1,"operation":"sequential_authoring","plan_id":p.plan_id,
        "source":p.source,"output":output,"output_name":name,"steps":p.evidence,"final_state_sha256":p.final_state_sha256,
        "execution_strategy":if simulation.in_place_steps==p.edit.steps.len(){"reviewed_sequential_single_stage"}else if simulation.in_place_steps==0{"reviewed_sequential_private_copies"}else{"reviewed_sequential_hybrid"},
        "in_place_steps":simulation.in_place_steps,"private_copy_steps":p.edit.steps.len()-simulation.in_place_steps,
        "all_steps_verified":true,"mac_verified":true,
        "source_unchanged":true,"runtime_tested":false}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use vpin::vpx;
    /// Explicitly opt in: no real table, runtime, network or user files.
    #[test]
    #[ignore = "generated performance measurement"]
    fn benchmark_single_stage_vs_copy_sequence() -> Result<()> {
        use std::time::Instant;
        let src = tempfile::tempdir()?;
        let assets = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut noise = image::RgbImage::new(1024, 1024);
        let mut rng = 0x12345678u32;
        for p in noise.pixels_mut() {
            rng ^= rng << 13;
            rng ^= rng >> 17;
            rng ^= rng << 5;
            *p = image::Rgb([rng as u8, (rng >> 8) as u8, (rng >> 16) as u8]);
        }
        let asset = assets.path().join("generated.png");
        noise.save(&asset)?;
        let before = change_plan::fingerprint(&path)?;
        let mut steps = vec![Step::AssetAppend(asset_create::Edit {
            expected_source_sha256: before.sha256.clone(),
            asset_name: "BenchImage".into(),
            asset_path: "generated.png".into(),
            expected_asset_sha256: change_plan::fingerprint(&asset)?.sha256,
        })];
        for i in 0..6 {
            steps.push(Step::ItemAppend(item_create::Edit {
                expected_source_sha256: before.sha256.clone(),
                kind: item_create::Kind::Kicker,
                name: format!("BenchKicker{i}"),
                x: 100.0 + 50.0 * i as f32,
                y: 200.0,
            }));
        }
        steps.push(Step::FullScript(change_plan::FullEdit {
            expected_source_sha256: before.sha256.clone(),
            expected_script_sha256: change_plan::sha(b""),
            new_text: "Option Explicit\r\nConst BenchValue = 1\r\n".into(),
        }));
        let edit = Edit {
            expected_source_sha256: before.sha256.clone(),
            steps,
        };
        for trial in 0..3 {
            let measure = |optimize| -> Result<(Simulation, u128)> {
                let now = Instant::now();
                let result = simulate_with_mode(
                    &path,
                    "source.vpx",
                    &edit,
                    Some(assets.path()),
                    tempfile::tempdir()?,
                    optimize,
                )?;
                Ok((result, now.elapsed().as_millis()))
            };
            let ((fast, fast_ms), (slow, slow_ms)) = if trial % 2 == 0 {
                let fast = measure(true)?;
                let slow = measure(false)?;
                (fast, slow)
            } else {
                let slow = measure(false)?;
                let fast = measure(true)?;
                (fast, slow)
            };
            compare(&fast.plan, &slow.plan)?;
            assert_eq!(fast.in_place_steps, 8);
            assert_eq!(slow.in_place_steps, 0);
            let name = format!("bench-{trial}.vpx");
            let start = Instant::now();
            let receipt = apply(
                src.path(),
                out.path(),
                Some(assets.path()),
                &name,
                &fast.plan,
                |_| Ok(()),
            )?;
            let apply_ms = start.elapsed().as_millis();
            let output = out.path().join(&name);
            assert!(matches_plan(&output, &fast.plan)?);
            assert_eq!(change_plan::fingerprint(&path)?, before);
            println!(
                "{}",
                serde_json::json!({"trial":trial+1,"os":std::env::consts::OS,"arch":std::env::consts::ARCH,
                "source_bytes":before.bytes,"asset_bytes":fs::metadata(&asset)?.len(),
                "fast_output_bytes":fs::metadata(&fast.final_path)?.len(),"copy_output_bytes":fs::metadata(&slow.final_path)?.len(),
                "single_stage_preview_ms":fast_ms,"copy_preview_ms":slow_ms,"reviewed_apply_ms":apply_ms,
                "in_place_steps":receipt["in_place_steps"],"logical_state_equal":true,"runtime_tested":false})
            );
        }
        Ok(())
    }
    #[test]
    fn sequence_creates_primitive_and_installs_mesh_before_collection() -> Result<()> {
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let assets = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let obj = assets.path().join("triangle.obj");
        fs::write(&obj, crate::mesh_asset::tests::TRIANGLE)?;
        let before = change_plan::fingerprint(&path)?;
        let hash = before.sha256.clone();
        let edit = Edit {
            expected_source_sha256: hash.clone(),
            steps: vec![
                Step::ItemAppend(item_create::Edit {
                    expected_source_sha256: hash.clone(),
                    kind: item_create::Kind::Primitive,
                    name: "CustomModel".into(),
                    x: 100.0,
                    y: 200.0,
                }),
                Step::PrimitiveMesh(crate::mesh_edit::Edit {
                    expected_source_sha256: hash.clone(),
                    index: 0,
                    expected_name: "CustomModel".into(),
                    expected_use_3d_mesh: false,
                    mesh_path: "triangle.obj".into(),
                    expected_mesh_sha256: change_plan::fingerprint(&obj)?.sha256,
                }),
                Step::Collection(collection_edit::Edit {
                    expected_source_sha256: hash.clone(),
                    expected_collection: None,
                    collection: collection_edit::Spec {
                        name: "Models".into(),
                        items: vec!["CustomModel".into()],
                        fire_events: false,
                        stop_single_events: false,
                        group_elements: false,
                    },
                }),
            ],
        };
        let fast = simulate_with_mode(
            &path,
            "source.vpx",
            &edit,
            Some(assets.path()),
            tempfile::tempdir()?,
            true,
        )?;
        let slow = simulate_with_mode(
            &path,
            "source.vpx",
            &edit,
            Some(assets.path()),
            tempfile::tempdir()?,
            false,
        )?;
        assert_eq!(fast.in_place_steps, edit.steps.len());
        assert_eq!(slow.in_place_steps, 0);
        compare(&fast.plan, &slow.plan)?;
        let p = plan_at(&path, "source.vpx", &edit, Some(assets.path()))?;
        assert_eq!(
            validate_at(&path, "source.vpx", &p, Some(assets.path()))?.plan_id,
            p.plan_id
        );
        apply(
            src.path(),
            out.path(),
            Some(assets.path()),
            "result.vpx",
            &p,
            |_| Ok(()),
        )?;
        let result = out.path().join("result.vpx");
        assert!(matches_plan(&result, &p)?);
        let mut file = vpx::open(&result)?;
        let items = file.read_gameitems()?;
        let vpx::gameitem::GameItemEnum::Primitive(v) = &items[0] else {
            bail!("Unexpected item");
        };
        assert!(v.use_3d_mesh);
        assert_eq!(v.num_vertices, Some(3));
        assert_eq!(v.num_indices, Some(3));
        assert_eq!(file.read_collections()?[0].items, vec!["CustomModel"]);
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }
    #[test]
    fn sequence_replaces_new_image_and_removes_multiple_tail_items() -> Result<()> {
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let assets = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut t = vpx::read(&path)?;
        for name in ["Keep", "RemoveA", "RemoveB"] {
            let mut k = vpx::gameitem::kicker::Kicker::default();
            k.name = name.into();
            k.center.x = 100.0;
            k.center.y = 200.0;
            t.add_game_item(vpx::gameitem::GameItemEnum::Kicker(k));
        }
        vpx::write(&path, &t)?;
        let a = assets.path().join("a.png");
        let b = assets.path().join("b.png");
        image::RgbImage::from_pixel(2, 2, image::Rgb([1, 2, 3])).save(&a)?;
        image::RgbImage::from_pixel(2, 2, image::Rgb([4, 5, 6])).save(&b)?;
        let before = change_plan::fingerprint(&path)?;
        let hash = before.sha256.clone();
        let edit = Edit {
            expected_source_sha256: hash.clone(),
            steps: vec![
                Step::AssetAppend(asset_create::Edit {
                    expected_source_sha256: hash.clone(),
                    asset_name: "NewImage".into(),
                    asset_path: "a.png".into(),
                    expected_asset_sha256: change_plan::fingerprint(&a)?.sha256,
                }),
                Step::ImageReplacement(asset_plan::Edit {
                    expected_source_sha256: hash.clone(),
                    index: 0,
                    expected_name: "NewImage".into(),
                    replacement_path: "b.png".into(),
                    expected_replacement_sha256: change_plan::fingerprint(&b)?.sha256,
                }),
                Step::ItemRemove(item_remove::Edit {
                    expected_source_sha256: hash.clone(),
                    index: 2,
                    expected_name: "RemoveB".into(),
                }),
                Step::ItemRemove(item_remove::Edit {
                    expected_source_sha256: hash.clone(),
                    index: 1,
                    expected_name: "RemoveA".into(),
                }),
            ],
        };
        let fast = simulate_with_mode(
            &path,
            "source.vpx",
            &edit,
            Some(assets.path()),
            tempfile::tempdir()?,
            true,
        )?;
        let slow = simulate_with_mode(
            &path,
            "source.vpx",
            &edit,
            Some(assets.path()),
            tempfile::tempdir()?,
            false,
        )?;
        assert_eq!(fast.in_place_steps, edit.steps.len());
        assert_eq!(slow.in_place_steps, 0);
        compare(&fast.plan, &slow.plan)?;
        let p = plan_at(&path, "source.vpx", &edit, Some(assets.path()))?;
        let mut wrong = edit.clone();
        wrong.steps.swap(2, 3);
        assert!(plan_at(&path, "source.vpx", &wrong, Some(assets.path())).is_err());
        apply(
            src.path(),
            out.path(),
            Some(assets.path()),
            "result.vpx",
            &p,
            |_| Ok(()),
        )?;
        let target = out.path().join("result.vpx");
        assert!(matches_plan(&target, &p)?);
        let mut f = vpx::open(&target)?;
        let items = f.read_gameitems()?;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name(), "Keep");
        let images = f.read_images()?;
        assert_eq!(images.len(), 1);
        assert_eq!(
            images[0]
                .jpeg
                .as_ref()
                .context("Missing encoded payload")?
                .data,
            fs::read(&b)?
        );
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }
    #[test]
    fn sequence_media_material_geometry_and_collection_with_final_script() -> Result<()> {
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let assets = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let png = assets.path().join("texture.png");
        image::RgbImage::from_pixel(2, 2, image::Rgb([10, 30, 50])).save(&png)?;
        let media = change_plan::fingerprint(&png)?;
        let original = change_plan::fingerprint(&path)?;
        let hash = original.sha256.clone();
        let edit = Edit {
            expected_source_sha256: hash.clone(),
            steps: vec![
                Step::AssetAppend(asset_create::Edit {
                    expected_source_sha256: hash.clone(),
                    asset_name: "LaneTexture".into(),
                    asset_path: "texture.png".into(),
                    expected_asset_sha256: media.sha256.clone(),
                }),
                Step::MaterialAppend(material_create::Edit {
                    expected_source_sha256: hash.clone(),
                    material: material_create::MaterialSpec {
                        name: "LaneMaterial".into(),
                        base_rgb: 0x123456,
                        is_metal: false,
                        shininess: 0.4,
                        friction: 0.3,
                        elasticity: 0.5,
                    },
                }),
                Step::GeometryAppend(geometry::Edit {
                    expected_source_sha256: hash.clone(),
                    name: "LaneWall".into(),
                    geometry: geometry::Shape::Wall {
                        points: vec![
                            geometry::Point { x: 100.0, y: 100.0 },
                            geometry::Point { x: 200.0, y: 100.0 },
                            geometry::Point { x: 200.0, y: 200.0 },
                        ],
                        height_bottom: 0.0,
                        height_top: 50.0,
                        collidable: true,
                    },
                }),
                Step::ObjectReference(reference_edit::Edit {
                    expected_source_sha256: hash.clone(),
                    index: 0,
                    expected_name: "LaneWall".into(),
                    field: reference_edit::Field::WallTopImage,
                    expected_value: "".into(),
                    new_value: "LaneTexture".into(),
                }),
                Step::ObjectReference(reference_edit::Edit {
                    expected_source_sha256: hash.clone(),
                    index: 0,
                    expected_name: "LaneWall".into(),
                    field: reference_edit::Field::WallTopMaterial,
                    expected_value: "".into(),
                    new_value: "LaneMaterial".into(),
                }),
                Step::Collection(collection_edit::Edit {
                    expected_source_sha256: hash.clone(),
                    expected_collection: None,
                    collection: collection_edit::Spec {
                        name: "LaneParts".into(),
                        items: vec!["LaneWall".into()],
                        fire_events: false,
                        stop_single_events: false,
                        group_elements: false,
                    },
                }),
                Step::FullScript(change_plan::FullEdit {
                    expected_source_sha256: hash.clone(),
                    expected_script_sha256: change_plan::sha(b""),
                    new_text: "Option Explicit\r\nConst LaneValue = 1\r\n".into(),
                }),
            ],
        };
        let fast = simulate_with_mode(
            &path,
            "source.vpx",
            &edit,
            Some(assets.path()),
            tempfile::tempdir()?,
            true,
        )?;
        let slow = simulate_with_mode(
            &path,
            "source.vpx",
            &edit,
            Some(assets.path()),
            tempfile::tempdir()?,
            false,
        )?;
        assert_eq!(fast.in_place_steps, edit.steps.len());
        assert_eq!(slow.in_place_steps, 0);
        compare(&fast.plan, &slow.plan)?;
        let p = plan_at(&path, "source.vpx", &edit, Some(assets.path()))?;
        assert_eq!(p.evidence.len(), 7);
        assert_eq!(
            validate_at(&path, "source.vpx", &p, Some(assets.path()))?.plan_id,
            p.plan_id
        );
        let mut reordered = edit.clone();
        reordered.steps.swap(0, 3);
        assert!(plan_at(&path, "source.vpx", &reordered, Some(assets.path())).is_err());
        let mut early_script = edit.clone();
        early_script.steps.swap(0, 6);
        assert!(plan_at(&path, "source.vpx", &early_script, Some(assets.path())).is_err());
        let original_media = fs::read(&png)?;
        fs::write(&png, b"changed")?;
        assert!(
            apply(
                src.path(),
                out.path(),
                Some(assets.path()),
                "stale.vpx",
                &p,
                |_| Ok(())
            )
            .is_err()
        );
        assert_eq!(fs::read_dir(out.path())?.count(), 0);
        fs::write(&png, original_media)?;
        apply(
            src.path(),
            out.path(),
            Some(assets.path()),
            "result.vpx",
            &p,
            |_| Ok(()),
        )?;
        let result = out.path().join("result.vpx");
        assert!(matches_plan(&result, &p)?);
        let mut f = vpx::open(&result)?;
        let items = f.read_gameitems()?;
        let vpx::gameitem::GameItemEnum::Wall(w) = &items[0] else {
            bail!("Wrong item type");
        };
        assert_eq!(w.image, "LaneTexture");
        assert_eq!(w.top_material, "LaneMaterial");
        assert_eq!(f.read_images()?[0].name, "LaneTexture");
        assert_eq!(f.read_collections()?[0].items, vec!["LaneWall"]);
        assert_eq!(f.read_gamedata()?.materials_old[0].name, "LaneMaterial");
        assert_eq!(
            f.read_gamedata()?.code.string,
            "Option Explicit\r\nConst LaneValue = 1\r\n"
        );
        assert_eq!(change_plan::fingerprint(&path)?, original);
        assert_eq!(change_plan::fingerprint(&png)?, media);
        Ok(())
    }
    #[test]
    fn sequence_creates_edits_collects_and_removes_in_order() -> Result<()> {
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let before = change_plan::fingerprint(&path)?;
        let hash = before.sha256.clone();
        let mut edit = Edit {
            expected_source_sha256: hash.clone(),
            steps: vec![
                Step::ItemAppend(item_create::Edit {
                    expected_source_sha256: hash.clone(),
                    kind: item_create::Kind::Flipper,
                    name: "NewFlipper".into(),
                    x: 100.0,
                    y: 200.0,
                }),
                Step::ItemAppend(item_create::Edit {
                    expected_source_sha256: hash.clone(),
                    kind: item_create::Kind::Kicker,
                    name: "Temporary".into(),
                    x: 200.0,
                    y: 200.0,
                }),
                Step::ItemRemove(item_remove::Edit {
                    expected_source_sha256: hash.clone(),
                    index: 1,
                    expected_name: "Temporary".into(),
                }),
                Step::Collection(collection_edit::Edit {
                    expected_source_sha256: hash.clone(),
                    expected_collection: None,
                    collection: collection_edit::Spec {
                        name: "Flippers".into(),
                        items: vec!["NewFlipper".into()],
                        fire_events: false,
                        stop_single_events: false,
                        group_elements: false,
                    },
                }),
            ],
        };
        let fast =
            simulate_with_mode(&path, "source.vpx", &edit, None, tempfile::tempdir()?, true)?;
        let slow = simulate_with_mode(
            &path,
            "source.vpx",
            &edit,
            None,
            tempfile::tempdir()?,
            false,
        )?;
        assert_eq!(fast.in_place_steps, 4);
        assert_eq!(slow.in_place_steps, 0);
        compare(&fast.plan, &slow.plan)?;
        let p = fast.plan.clone();
        assert_eq!(p.evidence.len(), 4);
        assert_eq!(
            p.evidence[0].after_state_sha256,
            p.evidence[1].before_state_sha256
        );
        assert_eq!(
            validate_at(&path, "source.vpx", &p, None)?.plan_id,
            p.plan_id
        );
        let mut broken = p.clone();
        broken.evidence[1].before_state_sha256 = "0".repeat(64);
        broken.plan_id = plan_id(&broken)?;
        assert!(validate_header(&path, "source.vpx", &broken).is_err());
        assert!(validate_header(&path, "wrong.vpx", &p).is_err());
        edit.steps.swap(0, 3);
        assert!(plan_at(&path, "source.vpx", &edit, None).is_err());
        let mut tampered = p.clone();
        tampered.evidence[0].after_state_sha256.clear();
        assert!(
            apply(
                src.path(),
                out.path(),
                None,
                "tampered.vpx",
                &tampered,
                |_| Ok(())
            )
            .is_err()
        );
        assert!(
            apply(
                src.path(),
                out.path(),
                None,
                "cancelled.vpx",
                &p,
                |_| bail!("Cancelled")
            )
            .is_err()
        );
        assert_eq!(fs::read_dir(out.path())?.count(), 0);
        apply(src.path(), out.path(), None, "result.vpx", &p, |_| Ok(()))?;
        let final_path = out.path().join("result.vpx");
        assert!(matches_plan(&final_path, &p)?);
        let mut f = vpx::open(&final_path)?;
        let items = f.read_gameitems()?;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name(), "NewFlipper");
        assert_eq!(f.read_collections()?[0].items, vec!["NewFlipper"]);
        assert_eq!(change_plan::fingerprint(&path)?, before);
        assert!(apply(src.path(), out.path(), None, "result.vpx", &p, |_| Ok(())).is_err());
        Ok(())
    }
}
