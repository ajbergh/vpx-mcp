//! One-shot native parser subprocess. A process boundary is not an OS sandbox.
use crate::{
    asset_create, asset_plan,
    assets::{self, AssetQuery},
    backup, batch_plan,
    catalog::{self, ItemQuery},
    change_plan::{self, Edit, Plan},
    coverage_diff, editor_review, field_diff, item_create, item_remove, material_create,
    modern_material, named_diff, native, object_properties, property_plan, reference_edit,
    references::{self, ReferenceQuery, UnifiedQuery},
    script_analysis::{self, ScanQuery},
    script_sources::{self, PreviousScripts, Profile, ScriptRoots},
    semantic_diff, source_write,
    structured_audit::{self, AuditQuery},
    table_create, table_plan, table_reference, typed_property,
    workspace::Workspace,
};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    env,
    io::{Read, Write},
    path::PathBuf,
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::Semaphore,
    time::timeout,
};

const MAX_REQUEST: usize = 64 * 1024;
const MAX_RESPONSE: usize = 4 * 1024 * 1024;
const MAX_STDERR: usize = 16 * 1024;
const DEADLINE: Duration = Duration::from_secs(120);
const SLOT_WAIT: Duration = Duration::from_secs(30);

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "operation", content = "arguments", rename_all = "snake_case")]
pub enum NativeOp {
    Summary,
    StructuredVerify,
    StructuredTableInfo,
    DescribeController,
    ConversionAudit {
        profile: Option<String>,
        profile_file: Option<String>,
        inventory: Option<String>,
        device_map: Option<String>,
    },
    AuditScriptDialect {
        excluded: Vec<String>,
        severity_overrides: std::collections::BTreeMap<String, String>,
        /// Baseline report path relative to VPX_ASSETS_ROOT.
        baseline: Option<String>,
        new_only: bool,
    },
    AuditTableConventions,
    ScriptSymbols {
        profile: String,
        offset: usize,
        limit: usize,
    },
    ObjectIndex {
        types: Vec<String>,
        include_points: bool,
        offset: usize,
        limit: usize,
    },
    ExportImage {
        name: String,
        /// File name below `VPX_OUTPUT_ROOT`.
        out: String,
    },
    Fingerprint,
    ListStreams,
    PlanScriptEdit(Edit),
    PlanFullScript(change_plan::FullEdit),
    PlanScriptReplace(change_plan::FileEdit),
    PlanScriptRenumber {
        map: String,
        /// Fresh output script file relative to `VPX_OUTPUT_ROOT`.
        script_file: String,
    },
    PlanDeviceMap {
        inventory: String,
        hints: std::collections::BTreeMap<String, String>,
        samples: std::collections::BTreeMap<String, String>,
        transform: Option<[f32; 4]>,
        screen: Option<String>,
        max_distance: Option<f32>,
        ambiguity_margin: Option<f32>,
    },
    AuditDeviceMap {
        map: String,
        profile: Option<String>,
        profile_file: Option<String>,
        inventory: Option<String>,
        #[serde(default)]
        expect_converted: bool,
    },
    ValidateChangePlan(Plan),
    PlanPropertyEdit(property_plan::Edit),
    ValidatePropertyPlan(property_plan::Plan),
    InspectReplacement,
    InspectMesh,
    PlanMeshEdit(crate::mesh_edit::Edit),
    ValidateMeshEdit(crate::mesh_edit::Plan),
    PlanAsset {
        kind: asset_plan::Kind,
        edit: asset_plan::Edit,
    },
    ValidateAssetPlan(asset_plan::Plan),
    PlanTableProperty(table_plan::Edit),
    ValidateTableProperty(table_plan::Plan),
    PlanBatch(Vec<batch_plan::Operation>),
    ValidateBatch(batch_plan::Plan),
    CreateChangeSet {
        description: String,
        plan: batch_plan::Plan,
    },
    ValidateChangeSet(crate::changeset::ChangeSet),
    ReverseChangeSet(crate::changeset::ChangeSet),
    AnalyzeMerge {
        left: crate::changeset::ChangeSet,
        right: crate::changeset::ChangeSet,
    },
    CreateMergePlan {
        left: crate::changeset::ChangeSet,
        right: crate::changeset::ChangeSet,
        description: String,
    },
    ValidateMergePlan(crate::merge_analysis::MergePlan),
    ValidateMergeCandidate {
        output_root: PathBuf,
        candidate_path: String,
        plan: crate::merge_analysis::MergePlan,
    },
    PlanSequence(crate::sequence_plan::Edit),
    PlanGroupTransform(crate::group_transform::Edit),
    ValidateSequence(crate::sequence_plan::Plan),
    ApplySource(source_write::Request),
    ListBackups(backup::Query),
    CreateBackup {
        label: String,
    },
    InspectBackup {
        backup_directory: String,
    },
    RestoreBackup(backup::RestoreRequest),
    CompareNative {
        modified: String,
        query: semantic_diff::Query,
    },
    CompareProjectPreservation {
        modified_project_path: String,
        repeat_project_path: Option<String>,
        vpxtool_version: String,
    },
    CompareCoverage {
        modified: String,
        name: Option<String>,
        query: coverage_diff::Query,
    },
    ReviewEditorSave {
        edited: String,
        scope: Vec<editor_review::ExpectedChange>,
        query: editor_review::Query,
    },
    CompareNamed {
        modified: String,
        assets: bool,
        query: named_diff::Query,
    },
    CompareFields {
        modified: String,
        name: String,
        query: field_diff::Query,
    },
    PlanItemAppend(item_create::Edit),
    PlanGeometryAppend(crate::geometry::Edit),
    PlanItemDuplicate(item_create::DuplicateEdit),
    PlanReference(reference_edit::Edit),
    ValidateReference(reference_edit::Plan),
    PlanTypedProperty(typed_property::Edit),
    ValidateTypedProperty(typed_property::Plan),
    PlanModernMaterial(modern_material::Edit),
    ValidateModernMaterial(modern_material::Plan),
    PlanTableReference(table_reference::Edit),
    ValidateTableReference(table_reference::Plan),
    PlanCollection(crate::collection_edit::Edit),
    ValidateCollection(crate::collection_edit::Plan),
    PlanCatalogRemove(crate::catalog_remove::Edit),
    ValidateCatalogRemove(crate::catalog_remove::Plan),
    PlanItemRename(crate::item_rename::Edit),
    ValidateItemRename(crate::item_rename::Plan),
    PlanAssetRemove(crate::asset_remove::Edit),
    ValidateAssetRemove(crate::asset_remove::Plan),
    PlanGeometryEdit(crate::geometry_edit::Edit),
    PlanGeometryTopology(crate::geometry_edit::TopologyEdit),
    ValidateGeometryEdit(crate::geometry_edit::Plan),
    PlanMaterialAppend(material_create::Edit),
    ValidateMaterialAppend(material_create::Plan),
    ValidateItemAppend(item_create::Plan),
    PlanItemRemove(item_remove::Edit),
    ValidateItemRemove(item_remove::Plan),
    CreateTable(table_create::Request),
    PlanAssetAppend(asset_create::Edit),
    ValidateAssetAppend(asset_create::Plan),
    Script {
        start: usize,
        limit: usize,
        query: Option<String>,
        effective_profile: Option<Profile>,
    },
    ScriptChunk {
        offset: usize,
        limit: usize,
    },
    ExportScript {
        /// File name below VPX_OUTPUT_ROOT.
        out: String,
    },
    Compatibility(crate::compatibility::Request),
    ScriptSources {
        profile: Profile,
        previous: Option<PreviousScripts>,
    },
    FindItems(ItemQuery),
    GetItem {
        index: usize,
    },
    ObjectProperties {
        index: usize,
    },
    ControlPoints {
        index: usize,
        start: usize,
        limit: usize,
    },
    InspectPrimitiveMesh(crate::mesh_inspect::Query),
    AuditMeshes(crate::mesh_inspect::AuditQuery),
    Consistency(crate::consistency::Query),
    MeshOptimizationPreview(crate::mesh_inspect::Query),
    PerformanceAudit(crate::performance::Query),
    CabinetAudit(Option<Profile>),
    AssetAudit,
    LightingAnalysis,
    PhysicsAnalysis,
    TimerAudit(crate::timer_audit::Query),
    PrimitiveObjPage(crate::mesh_inspect::Query),
    EditableFields {
        index: usize,
    },
    StructuredAudit(AuditQuery),
    Collections {
        start: usize,
        limit: usize,
    },
    Members {
        index: usize,
        start: usize,
        limit: usize,
    },
    Images(AssetQuery),
    Sounds(AssetQuery),
    Materials(AssetQuery),
    PhysicsMaterials(AssetQuery),
    Settings,
    Graph(ReferenceQuery),
    UnifiedGraph(UnifiedQuery),
    ScriptReferences(UnifiedQuery),
    Reverse(ReferenceQuery),
    Missing(ReferenceQuery),
    Procedures(ScanQuery),
    Events(ScanQuery),
    Dependencies {
        query: ScanQuery,
        effective_profile: Option<Profile>,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    path: String,
    op: NativeOp,
}

#[derive(Clone)]
pub struct Worker {
    exe: PathBuf,
    slots: Arc<Semaphore>,
}

impl Worker {
    pub fn new() -> Result<Self> {
        let exe = dunce::canonicalize(env::current_exe()?)?;
        Ok(Self {
            exe,
            slots: Arc::new(Semaphore::new(2)),
        })
    }

    pub async fn run<T: DeserializeOwned>(&self, path: String, op: NativeOp) -> Result<T> {
        let writing = matches!(
            &op,
            NativeOp::ApplySource(_)
                | NativeOp::RestoreBackup(_)
                | NativeOp::CreateTable(_)
                | NativeOp::CreateBackup { .. }
        );
        let request = serde_json::to_vec(&Request { path, op })?;
        if request.len() > MAX_REQUEST {
            bail!("Native worker request exceeds limit");
        }
        let _permit = match timeout(SLOT_WAIT, self.slots.acquire()).await {
            Ok(Ok(permit)) => permit,
            Ok(Err(_)) => bail!("Native worker slots are unavailable"),
            Err(_) => bail!(
                "Native inspection busy after waiting {}s for an active operation to finish; retry later",
                SLOT_WAIT.as_secs()
            ),
        };
        let mut command = Command::new(&self.exe);
        command.arg("--native-worker");
        let deadline = if writing {
            Duration::from_secs(600)
        } else {
            DEADLINE
        };
        let output = run_child(command, request, deadline).await.map_err(|e| {
            if writing { e.context("Source-write outcome may be unknown after interruption; inspect source and retained backups before any retry") } else { e }
        })?;
        serde_json::from_slice(&output).context("Invalid native worker response")
    }
}

async fn run_child(mut command: Command, request: Vec<u8>, deadline: Duration) -> Result<Vec<u8>> {
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = command.spawn().context("Cannot start native worker")?;
    let mut input = child.stdin.take().context("Missing worker stdin")?;
    let stdout = child.stdout.take().context("Missing worker stdout")?;
    let stderr = child.stderr.take().context("Missing worker stderr")?;
    // Drain pipes concurrently, including after reaching the capture limit, to avoid deadlock.
    let exchange = timeout(deadline, async {
        tokio::try_join!(
            async move {
                input.write_all(&request).await?;
                input.shutdown().await
            },
            child.wait(),
            read_bounded(stdout, MAX_RESPONSE),
            read_bounded(stderr, MAX_STDERR)
        )
    })
    .await;
    let (_, status, (out, out_cut), (err, err_cut)) = match exchange {
        Ok(Ok(result)) => result,
        other => {
            // Also kill on pipe errors, not just deadline expiry.
            let _ = child.start_kill();
            let _ = timeout(Duration::from_secs(2), child.wait()).await;
            match other {
                Err(_) => bail!("Native worker timed out"),
                Ok(Err(e)) => return Err(e).context("Native worker I/O failed"),
                Ok(Ok(_)) => unreachable!(),
            }
        }
    };
    if !status.success() {
        let diagnostic = String::from_utf8_lossy(&err);
        bail!(
            "Native worker failed ({status}): {diagnostic}{}",
            if err_cut { " [truncated]" } else { "" }
        );
    }
    if out_cut {
        bail!("Native worker response exceeds limit");
    }
    Ok(out)
}

async fn read_bounded(
    mut reader: impl AsyncRead + Unpin,
    limit: usize,
) -> std::io::Result<(Vec<u8>, bool)> {
    let mut output = Vec::new();
    let mut buffer = [0u8; 8192];
    let mut cut = false;
    loop {
        let n = reader.read(&mut buffer).await?;
        if n == 0 {
            break;
        }
        let keep = n.min(limit.saturating_sub(output.len()));
        output.extend_from_slice(&buffer[..keep]);
        cut |= keep < n;
    }
    Ok((output, cut))
}

fn execute(request: Request) -> Result<Value> {
    if matches!(&request.op, NativeOp::InspectReplacement) {
        return Ok(serde_json::to_value(asset_plan::inspect(&request.path)?)?);
    }
    if matches!(&request.op, NativeOp::InspectMesh) {
        return Ok(serde_json::to_value(crate::mesh_asset::inspect(
            &request.path,
        )?)?);
    }
    // Revalidate in the worker; never trust a caller-supplied absolute path.
    let root = PathBuf::from(env::var_os("VPX_TABLES_ROOT").context("Set VPX_TABLES_ROOT")?);
    if let NativeOp::CreateTable(ref req) = request.op {
        return Ok(serde_json::to_value(table_create::create(
            &root,
            &request.path,
            req,
        )?)?);
    }
    let workspace = Workspace::new(&root)?;
    let path = workspace.resolve(&request.path)?;
    // A table whose GameData `CODE` length is a few bytes short still opens in
    // Visual Pinball. Read-only operations read a repaired temporary copy;
    // operations that record or change the table identity use the file itself.
    let repaired = if crate::gamedata_resilience::tolerates_code_length_residual(&request.op) {
        crate::gamedata_resilience::readable_table(&path)
            .ok()
            .filter(|table| table.repaired())
    } else {
        None
    };
    let path = match &repaired {
        Some(table) => table.path().to_path_buf(),
        None => path,
    };
    let resolve_scripts = |profile: Profile| {
        let table = dunce::canonicalize(&root)?.join(&request.path);
        script_sources::resolve(&table, &request.path, profile, &ScriptRoots::from_env()?)
    };
    let value = match request.op {
        NativeOp::Summary => serde_json::to_value(native::summary(&path)?)?,
        NativeOp::StructuredVerify => {
            serde_json::to_value(crate::structured_table::verify(&path, &request.path)?)?
        }
        NativeOp::StructuredTableInfo => {
            serde_json::to_value(crate::structured_table::info(&path, &request.path)?)?
        }
        NativeOp::DescribeController => {
            serde_json::to_value(crate::controller_description::describe_table(&path)?)?
        }
        NativeOp::ConversionAudit {
            profile,
            profile_file,
            inventory,
            device_map,
        } => {
            let assets = if profile_file.is_some() || inventory.is_some() || device_map.is_some() {
                Some(crate::asset_plan::configured_root()?)
            } else {
                None
            };
            let profile = match (profile, profile_file) {
                (_, Some(relative)) => {
                    let assets = assets.as_ref().context("Asset root required")?;
                    let profile_path = crate::asset_plan::resolve_file(assets, &relative)?;
                    Some(crate::controller_profiles::load_file(&profile_path)?)
                }
                (Some(id), None) => Some(crate::controller_profiles::find(&id)?),
                (None, None) => None,
            };
            let inventory = match inventory {
                Some(relative) => {
                    let assets = assets.as_ref().context("Asset root required")?;
                    Some(crate::device_map::read_inventory(assets, &relative)?.0)
                }
                None => None,
            };
            let device_map = match device_map {
                Some(relative) => {
                    let assets = assets.as_ref().context("Asset root required")?;
                    Some(crate::device_map::read_map(assets, &relative)?)
                }
                None => None,
            };
            serde_json::to_value(crate::conversion_audit::audit_with(
                &path,
                profile.as_ref(),
                inventory.as_ref(),
                device_map.as_ref(),
            )?)?
        }
        NativeOp::AuditScriptDialect {
            excluded,
            severity_overrides,
            baseline,
            new_only,
        } => {
            let baseline = match baseline {
                Some(relative) => {
                    let assets = crate::asset_plan::configured_root()?;
                    let baseline_path = crate::asset_plan::resolve_file(&assets, &relative)?;
                    let metadata = std::fs::metadata(&baseline_path)?;
                    if metadata.len() > 8 * 1024 * 1024 {
                        bail!("Baseline exceeds the 8 MiB limit");
                    }
                    Some(crate::script_dialect::parse_baseline(&std::fs::read(
                        &baseline_path,
                    )?)?)
                }
                None => None,
            };
            let options = crate::script_dialect::LintOptions {
                excluded: excluded.into_iter().collect(),
                severity_overrides,
                baseline,
                new_only,
            };
            serde_json::to_value(crate::script_dialect::audit_with(&path, &options)?)?
        }
        NativeOp::ScriptChunk { offset, limit } => {
            serde_json::to_value(crate::native::script_chunk(&path, offset, limit)?)?
        }
        NativeOp::ExportScript { out } => {
            let root = crate::source_write::output_root(&root)?;
            let out = crate::workspace::output_file(&root, &out)?;
            serde_json::to_value(crate::native::export_script(&path, &out)?)?
        }
        NativeOp::AuditTableConventions => {
            serde_json::to_value(crate::table_conventions::audit(&path)?)?
        }
        NativeOp::ScriptSymbols {
            profile,
            offset,
            limit,
        } => serde_json::to_value(crate::script_symbols::extract_table(
            &path, &profile, offset, limit,
        )?)?,
        NativeOp::ObjectIndex {
            types,
            include_points,
            offset,
            limit,
        } => serde_json::to_value(crate::object_index::index(
            &path,
            &crate::object_index::Query {
                types,
                include_points,
                offset,
                limit,
            },
        )?)?,
        NativeOp::ExportImage { name, out } => {
            let root = crate::source_write::output_root(&root)?;
            let out = crate::workspace::output_file(&root, &out)?;
            serde_json::to_value(crate::image_export::export(&path, &name, &out)?)?
        }
        NativeOp::Fingerprint => serde_json::to_value(change_plan::fingerprint(&path)?)?,
        NativeOp::ListStreams => serde_json::to_value(crate::streams::list(&path)?)?,
        NativeOp::PlanScriptEdit(edit) => {
            serde_json::to_value(change_plan::plan(&path, &request.path, &edit)?)?
        }
        NativeOp::PlanFullScript(edit) => {
            serde_json::to_value(change_plan::plan_full(&path, &request.path, &edit)?)?
        }
        NativeOp::PlanScriptReplace(edit) => serde_json::to_value(
            change_plan::plan_script_replace(&path, &request.path, &edit)?,
        )?,
        NativeOp::PlanScriptRenumber { map, script_file } => {
            let assets = crate::asset_plan::configured_root()?;
            let parsed = crate::device_map::read_map(&assets, &map)?;
            let output_root = crate::source_write::output_root(&root)?;
            let output = crate::workspace::output_file(&output_root, &script_file)?;
            serde_json::to_value(crate::script_renumber::plan(
                &path,
                &request.path,
                &parsed,
                &output,
                &script_file,
            )?)?
        }
        NativeOp::PlanDeviceMap {
            inventory,
            hints,
            samples,
            transform,
            screen,
            max_distance,
            ambiguity_margin,
        } => {
            let assets = crate::asset_plan::configured_root()?;
            let (parsed, sha) = crate::device_map::read_inventory(&assets, &inventory)?;
            let mut options = crate::device_map::PlanOptions {
                hints,
                samples,
                ..Default::default()
            };
            if let Some(values) = transform {
                options.transform = Some((values[0], values[1], values[2], values[3]));
            }
            if let Some(screen) = screen {
                options.screen = screen;
            }
            if let Some(limit) = max_distance {
                options.max_distance = limit;
            }
            if let Some(margin) = ambiguity_margin {
                options.ambiguity_margin = margin;
            }
            serde_json::to_value(crate::device_map::plan(&path, &parsed, &sha, &options)?)?
        }
        NativeOp::AuditDeviceMap {
            map,
            profile,
            profile_file,
            inventory,
            expect_converted,
        } => {
            let assets = crate::asset_plan::configured_root()?;
            let parsed_map = crate::device_map::read_map(&assets, &map)?;
            let profile = if let Some(relative) = profile_file {
                let profile_path = crate::asset_plan::resolve_file(&assets, &relative)?;
                Some(crate::controller_profiles::load_file(&profile_path)?)
            } else {
                match profile {
                    Some(id) => Some(crate::controller_profiles::find(&id)?),
                    // Without an explicit profile the map's ROM is matched against
                    // configured profiles; a map whose ROM matches none stays
                    // unchecked and the audit says so.
                    None => match parsed_map.rom.as_deref() {
                        Some(rom) => crate::controller_profiles::for_rom(rom)?,
                        None => None,
                    },
                }
            };
            let inventory = match inventory {
                Some(relative) => Some(crate::device_map::read_inventory(&assets, &relative)?.0),
                None => None,
            };
            serde_json::to_value(crate::device_map::audit(
                &path,
                &parsed_map,
                profile.as_ref(),
                inventory.as_ref(),
                expect_converted,
            )?)?
        }
        NativeOp::ValidateChangePlan(plan) => {
            serde_json::to_value(change_plan::validate_plan(&path, &request.path, &plan)?)?
        }
        NativeOp::PlanPropertyEdit(edit) => {
            serde_json::to_value(property_plan::plan(&path, &request.path, &edit)?)?
        }
        NativeOp::ValidatePropertyPlan(plan) => {
            serde_json::to_value(property_plan::validate_plan(&path, &request.path, &plan)?)?
        }
        NativeOp::InspectReplacement | NativeOp::InspectMesh | NativeOp::CreateTable(_) => {
            unreachable!()
        }
        NativeOp::PlanAsset { kind, edit } => {
            serde_json::to_value(asset_plan::plan(&path, &request.path, kind, &edit)?)?
        }
        NativeOp::ValidateAssetPlan(plan) => {
            serde_json::to_value(asset_plan::validate_plan(&path, &request.path, &plan)?)?
        }
        NativeOp::PlanTableProperty(edit) => {
            serde_json::to_value(table_plan::plan(&path, &request.path, &edit)?)?
        }
        NativeOp::ValidateTableProperty(plan) => {
            serde_json::to_value(table_plan::validate_plan(&path, &request.path, &plan)?)?
        }
        NativeOp::PlanBatch(ops) => {
            serde_json::to_value(batch_plan::plan(&path, &request.path, &ops)?)?
        }
        NativeOp::ValidateBatch(plan) => {
            serde_json::to_value(batch_plan::validate_plan(&path, &request.path, &plan)?)?
        }
        NativeOp::CreateChangeSet { description, plan } => serde_json::to_value(
            crate::changeset::create(&path, &request.path, description, plan)?,
        )?,
        NativeOp::ValidateChangeSet(changeset) => serde_json::to_value(
            crate::changeset::validate(&path, &request.path, &changeset)?,
        )?,
        NativeOp::ReverseChangeSet(changeset) => {
            serde_json::to_value(crate::changeset::reverse(&path, &request.path, &changeset)?)?
        }
        NativeOp::AnalyzeMerge { left, right } => serde_json::to_value(
            crate::merge_analysis::analyze(&path, &request.path, &left, &right)?,
        )?,
        NativeOp::CreateMergePlan {
            left,
            right,
            description,
        } => serde_json::to_value(crate::merge_analysis::create_merge_plan(
            &path,
            &request.path,
            &left,
            &right,
            description,
        )?)?,
        NativeOp::ValidateMergePlan(plan) => serde_json::to_value(
            crate::merge_analysis::validate_merge_plan(&path, &request.path, &plan)?,
        )?,
        NativeOp::ValidateMergeCandidate {
            output_root,
            candidate_path,
            plan,
        } => serde_json::to_value(crate::merge_analysis::validate_candidate(
            &root,
            &request.path,
            &output_root,
            &candidate_path,
            &plan,
        )?)?,
        NativeOp::PlanSequence(edit) => {
            serde_json::to_value(crate::sequence_plan::plan(&path, &request.path, &edit)?)?
        }
        NativeOp::PlanGroupTransform(edit) => {
            serde_json::to_value(crate::group_transform::plan(&path, &request.path, &edit)?)?
        }
        NativeOp::ValidateSequence(plan) => serde_json::to_value(
            crate::sequence_plan::validate_plan(&path, &request.path, &plan)?,
        )?,
        NativeOp::ApplySource(req) => {
            serde_json::to_value(source_write::apply_from_env(&root, &request.path, &req)?)?
        }
        NativeOp::ListBackups(q) => serde_json::to_value(backup::list(&root, &request.path, &q)?)?,
        NativeOp::CreateBackup { label } => serde_json::to_value(crate::labelled_backup::create(
            &root,
            &request.path,
            &label,
        )?)?,
        NativeOp::InspectBackup { backup_directory } => {
            serde_json::to_value(backup::inspect(&root, &request.path, &backup_directory)?)?
        }
        NativeOp::RestoreBackup(req) => {
            serde_json::to_value(backup::restore(&root, &request.path, &req)?)?
        }
        NativeOp::CompareNative { modified, query } => serde_json::to_value(
            semantic_diff::compare(&path, &workspace.resolve(&modified)?, &query)?,
        )?,
        NativeOp::CompareProjectPreservation {
            modified_project_path,
            repeat_project_path,
            vpxtool_version,
        } => {
            let projects = crate::project::ProjectWorkspace::from_env(&root)?;
            let modified = projects.resolve_file(&modified_project_path)?;
            let compare = |a, b| crate::project_preservation::compare(a, b, &vpxtool_version);
            let base_to_candidate = compare(&path, &modified)?;
            let repeated_candidates = repeat_project_path
                .as_deref()
                .map(|path| {
                    let repeat = projects.resolve_file(path)?;
                    crate::project_preservation::compare(&modified, &repeat, &vpxtool_version)
                })
                .transpose()?;
            serde_json::to_value(crate::project_preservation::RoundTripComparisons {
                base_to_candidate,
                repeated_candidates,
            })?
        }
        NativeOp::CompareCoverage {
            modified,
            name,
            query,
        } => serde_json::to_value(coverage_diff::compare(
            &path,
            &workspace.resolve(&modified)?,
            name.as_deref(),
            &query,
        )?)?,
        NativeOp::ReviewEditorSave {
            edited,
            scope,
            query,
        } => serde_json::to_value(editor_review::review(
            &path,
            &workspace.resolve(&edited)?,
            &scope,
            &query,
        )?)?,
        NativeOp::CompareFields {
            modified,
            name,
            query,
        } => serde_json::to_value(field_diff::compare(
            &path,
            &workspace.resolve(&modified)?,
            &name,
            &query,
        )?)?,
        NativeOp::PlanItemAppend(edit) => {
            serde_json::to_value(item_create::plan(&path, &request.path, &edit)?)?
        }
        NativeOp::PlanGeometryAppend(edit) => {
            serde_json::to_value(item_create::plan_geometry(&path, &request.path, &edit)?)?
        }
        NativeOp::PlanItemDuplicate(edit) => {
            serde_json::to_value(item_create::plan_duplicate(&path, &request.path, &edit)?)?
        }
        NativeOp::PlanReference(edit) => {
            serde_json::to_value(reference_edit::plan(&path, &request.path, &edit)?)?
        }
        NativeOp::ValidateReference(plan) => {
            serde_json::to_value(reference_edit::validate_plan(&path, &request.path, &plan)?)?
        }
        NativeOp::PlanTypedProperty(edit) => {
            serde_json::to_value(typed_property::plan(&path, &request.path, &edit)?)?
        }
        NativeOp::ValidateTypedProperty(plan) => {
            serde_json::to_value(typed_property::validate_plan(&path, &request.path, &plan)?)?
        }
        NativeOp::PlanModernMaterial(edit) => {
            serde_json::to_value(modern_material::plan(&path, &request.path, &edit)?)?
        }
        NativeOp::ValidateModernMaterial(plan) => {
            serde_json::to_value(modern_material::validate_plan(&path, &request.path, &plan)?)?
        }
        NativeOp::PlanTableReference(edit) => {
            serde_json::to_value(table_reference::plan(&path, &request.path, &edit)?)?
        }
        NativeOp::ValidateTableReference(plan) => {
            serde_json::to_value(table_reference::validate_plan(&path, &request.path, &plan)?)?
        }
        NativeOp::PlanCollection(edit) => {
            serde_json::to_value(crate::collection_edit::plan(&path, &request.path, &edit)?)?
        }
        NativeOp::ValidateCollection(plan) => serde_json::to_value(
            crate::collection_edit::validate_plan(&path, &request.path, &plan)?,
        )?,
        NativeOp::PlanCatalogRemove(edit) => {
            serde_json::to_value(crate::catalog_remove::plan(&path, &request.path, &edit)?)?
        }
        NativeOp::ValidateCatalogRemove(plan) => serde_json::to_value(
            crate::catalog_remove::validate_plan(&path, &request.path, &plan)?,
        )?,
        NativeOp::PlanItemRename(edit) => {
            serde_json::to_value(crate::item_rename::plan(&path, &request.path, &edit)?)?
        }
        NativeOp::ValidateItemRename(plan) => serde_json::to_value(
            crate::item_rename::validate_plan(&path, &request.path, &plan)?,
        )?,
        NativeOp::PlanAssetRemove(edit) => {
            serde_json::to_value(crate::asset_remove::plan(&path, &request.path, &edit)?)?
        }
        NativeOp::ValidateAssetRemove(plan) => serde_json::to_value(
            crate::asset_remove::validate_plan(&path, &request.path, &plan)?,
        )?,
        NativeOp::PlanMeshEdit(edit) => {
            serde_json::to_value(crate::mesh_edit::plan(&path, &request.path, &edit)?)?
        }
        NativeOp::ValidateMeshEdit(plan) => serde_json::to_value(crate::mesh_edit::validate_plan(
            &path,
            &request.path,
            &plan,
        )?)?,
        NativeOp::PlanGeometryEdit(edit) => {
            serde_json::to_value(crate::geometry_edit::plan(&path, &request.path, &edit)?)?
        }
        NativeOp::PlanGeometryTopology(edit) => serde_json::to_value(
            crate::geometry_edit::plan_topology(&path, &request.path, &edit)?,
        )?,
        NativeOp::ValidateGeometryEdit(plan) => serde_json::to_value(
            crate::geometry_edit::validate_plan(&path, &request.path, &plan)?,
        )?,
        NativeOp::PlanMaterialAppend(edit) => {
            serde_json::to_value(material_create::plan(&path, &request.path, &edit)?)?
        }
        NativeOp::ValidateMaterialAppend(plan) => {
            serde_json::to_value(material_create::validate_plan(&path, &request.path, &plan)?)?
        }
        NativeOp::ValidateItemAppend(plan) => {
            serde_json::to_value(item_create::validate_plan(&path, &request.path, &plan)?)?
        }
        NativeOp::PlanItemRemove(edit) => {
            serde_json::to_value(item_remove::plan(&path, &request.path, &edit)?)?
        }
        NativeOp::ValidateItemRemove(plan) => {
            serde_json::to_value(item_remove::validate_plan(&path, &request.path, &plan)?)?
        }
        NativeOp::PlanAssetAppend(edit) => {
            serde_json::to_value(asset_create::plan(&path, &request.path, &edit)?)?
        }
        NativeOp::ValidateAssetAppend(plan) => {
            serde_json::to_value(asset_create::validate_plan(&path, &request.path, &plan)?)?
        }
        NativeOp::CompareNamed {
            modified,
            assets,
            query,
        } => {
            let kinds: &[named_diff::Kind] = if assets {
                &[named_diff::Kind::Image, named_diff::Kind::Sound]
            } else {
                &[named_diff::Kind::Object]
            };
            serde_json::to_value(named_diff::compare(
                &path,
                &workspace.resolve(&modified)?,
                kinds,
                &query,
            )?)?
        }
        NativeOp::Script {
            start,
            limit,
            query,
            effective_profile,
        } => {
            let page = if let Some(profile) = effective_profile {
                let script = resolve_scripts(profile)?.selected_text()?;
                native::page(&script, start, limit, query.as_deref())?
            } else {
                native::script(&path, start, limit, query.as_deref())?
            };
            serde_json::to_value(page)?
        }
        NativeOp::Compatibility(req) => {
            if req.path != request.path {
                bail!("Conflicting compatibility paths");
            }
            let table = dunce::canonicalize(&root)?.join(&request.path);
            serde_json::to_value(crate::compatibility::analyze(&table, req)?)?
        }
        NativeOp::ScriptSources { profile, previous } => {
            let mut report = resolve_scripts(profile)?.report;
            if let Some(previous) = previous {
                report.compare(previous)?;
            }
            serde_json::to_value(report)?
        }
        NativeOp::FindItems(q) => serde_json::to_value(catalog::find_items(&path, &q)?)?,
        NativeOp::GetItem { index } => serde_json::to_value(catalog::get_item(&path, index)?)?,
        NativeOp::ObjectProperties { index } => {
            serde_json::to_value(object_properties::get(&path, index)?)?
        }
        NativeOp::MeshOptimizationPreview(query) => {
            serde_json::to_value(crate::mesh_inspect::optimize_preview(&path, &query)?)?
        }
        NativeOp::PerformanceAudit(query) => {
            serde_json::to_value(crate::performance::audit(&path, &query)?)?
        }
        NativeOp::CabinetAudit(profile) => {
            let report = if let Some(profile) = profile {
                let resolution = resolve_scripts(profile)?;
                let identity = resolution
                    .report
                    .selected
                    .clone()
                    .context("No effective script was resolved")?;
                let fingerprint = resolution.report.table_fingerprint.clone();
                let script = resolution.selected_text()?;
                crate::cabinet::audit_selected(&path, Some((script, identity, fingerprint)))?
            } else {
                crate::cabinet::audit(&path)?
            };
            serde_json::to_value(report)?
        }
        NativeOp::AssetAudit => serde_json::to_value(crate::asset_audit::audit(&path)?)?,
        NativeOp::LightingAnalysis => {
            serde_json::to_value(crate::lighting_analysis::analyze(&path)?)?
        }
        NativeOp::PhysicsAnalysis => {
            serde_json::to_value(crate::physics_analysis::analyze(&path)?)?
        }
        NativeOp::TimerAudit(query) => {
            serde_json::to_value(crate::timer_audit::audit(&path, &query)?)?
        }
        NativeOp::Consistency(query) => {
            serde_json::to_value(crate::consistency::audit(&path, &query)?)?
        }
        NativeOp::AuditMeshes(query) => {
            serde_json::to_value(crate::mesh_inspect::audit(&path, &query)?)?
        }
        NativeOp::InspectPrimitiveMesh(query) => {
            serde_json::to_value(crate::mesh_inspect::inspect(&path, &query)?)?
        }
        NativeOp::PrimitiveObjPage(query) => {
            serde_json::to_value(crate::mesh_inspect::obj_page(&path, &query)?)?
        }
        NativeOp::ControlPoints {
            index,
            start,
            limit,
        } => serde_json::to_value(crate::geometry::inspect(&path, index, start, limit)?)?,
        NativeOp::EditableFields { index } => {
            serde_json::to_value(property_plan::editable_fields(&path, index)?)?
        }
        NativeOp::StructuredAudit(q) => serde_json::to_value(structured_audit::audit(&path, &q)?)?,
        NativeOp::Collections { start, limit } => {
            serde_json::to_value(catalog::collections(&path, start, limit)?)?
        }
        NativeOp::Members {
            index,
            start,
            limit,
        } => serde_json::to_value(catalog::members(&path, index, start, limit)?)?,
        NativeOp::Images(q) => serde_json::to_value(assets::images(&path, &q)?)?,
        NativeOp::Sounds(q) => serde_json::to_value(assets::sounds(&path, &q)?)?,
        NativeOp::Materials(q) => serde_json::to_value(assets::materials(&path, &q)?)?,
        NativeOp::PhysicsMaterials(q) => {
            serde_json::to_value(assets::physics_materials(&path, &q)?)?
        }
        NativeOp::Settings => serde_json::to_value(assets::settings(&path)?)?,
        NativeOp::Graph(q) => serde_json::to_value(references::graph(&path, &q)?)?,
        NativeOp::UnifiedGraph(q) => serde_json::to_value(references::unified(&path, &q)?)?,
        NativeOp::ScriptReferences(q) => {
            serde_json::to_value(references::script_references(&path, q)?)?
        }
        NativeOp::Reverse(q) => serde_json::to_value(references::reverse(&path, &q)?)?,
        NativeOp::Missing(q) => serde_json::to_value(references::missing(&path, q)?)?,
        NativeOp::Procedures(q) => {
            serde_json::to_value(script_analysis::list_procedures(&path, &q)?)?
        }
        NativeOp::Events(q) => serde_json::to_value(script_analysis::analyze_events(&path, &q)?)?,
        NativeOp::Dependencies {
            query,
            effective_profile,
        } => {
            let page = if let Some(profile) = effective_profile {
                let script = resolve_scripts(profile)?.selected_text()?;
                script_analysis::dependencies(&script, &query)?
            } else {
                script_analysis::analyze_dependencies(&path, &query)?
            };
            serde_json::to_value(page)?
        }
    };
    Ok(value)
}

pub fn entry() -> Result<()> {
    let mut input = Vec::new();
    std::io::stdin()
        .lock()
        .take((MAX_REQUEST + 1) as u64)
        .read_to_end(&mut input)?;
    if input.len() > MAX_REQUEST {
        bail!("Native worker request exceeds limit");
    }
    let request: Request =
        serde_json::from_slice(&input).context("Invalid native worker request")?;
    let value = execute(request)?;
    let output = serde_json::to_vec(&value)?;
    if output.len() > MAX_RESPONSE {
        bail!("Native worker response exceeds limit");
    }
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(&output)?;
    stdout.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_reject_unknown_operations() -> Result<()> {
        let r = Request {
            path: "Table.vpx".into(),
            op: NativeOp::Script {
                start: 1,
                limit: 25,
                query: Some("DOF".into()),
                effective_profile: None,
            },
        };
        let decoded: Request = serde_json::from_slice(&serde_json::to_vec(&r)?)?;
        assert!(matches!(
            decoded.op,
            NativeOp::Script {
                start: 1,
                limit: 25,
                ..
            }
        ));
        assert!(
            serde_json::from_str::<Request>(r#"{"path":"Table.vpx","op":{"operation":"write"}}"#)
                .is_err()
        );
        Ok(())
    }

    #[tokio::test]
    async fn bounded_capture_drains_excess() -> Result<()> {
        let input = vec![7u8; 4097];
        let (out, cut) = read_bounded(input.as_slice(), 4096).await?;
        assert_eq!(out.len(), 4096);
        assert!(cut);
        Ok(())
    }

    #[test]
    #[ignore = "child-only timeout fixture"]
    fn slow_child() {
        std::thread::sleep(Duration::from_secs(30));
    }

    #[tokio::test]
    async fn worker_deadline_terminates_slow_child() -> Result<()> {
        let mut cmd = Command::new(env::current_exe()?);
        cmd.args([
            "--ignored",
            "--exact",
            "worker::tests::slow_child",
            "--nocapture",
        ]);
        let start = std::time::Instant::now();
        let error = run_child(cmd, Vec::new(), Duration::from_millis(500))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("timed out"), "{error}");
        assert!(start.elapsed() < Duration::from_secs(10));
        Ok(())
    }
}
