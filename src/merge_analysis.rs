//! Read-only three-way compatibility analysis for two changesets on one base.
use anyhow::{Context, Result, bail};
use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, path::Path};

use crate::{
    apply_plan,
    batch_plan::{self, Operation},
    change_plan::{self, Fingerprint},
    changeset,
    workspace::Workspace,
};

const MAX_MERGE_INPUT_BYTES: usize = 48 * 1024;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct OperationSummary {
    pub plan_id: String,
    pub kind: String,
    pub target: String,
    pub before_sha256: String,
    pub after_sha256: String,
    pub start_byte: Option<usize>,
    pub end_byte: Option<usize>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct PairDecision {
    pub left_plan_id: String,
    pub right_plan_id: String,
    pub decision: String,
    pub reason: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct Report {
    pub schema_version: u32,
    pub base: Fingerprint,
    pub left_changeset_id: String,
    pub right_changeset_id: String,
    pub status: String,
    pub left_operations: Vec<OperationSummary>,
    pub right_operations: Vec<OperationSummary>,
    pub pair_decisions: Vec<PairDecision>,
    pub conflict_count: usize,
    pub manual_review_count: usize,
    pub deduplicated_operations: usize,
    pub combined_plan_id: Option<String>,
    pub blockers: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MergePlan {
    pub schema_version: u32,
    pub merge_id: String,
    pub base: Fingerprint,
    pub left_changeset_id: String,
    pub right_changeset_id: String,
    pub merged_changeset: changeset::ChangeSet,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct MergeValidation {
    pub schema_version: u32,
    pub merge_id: String,
    pub merged_changeset_id: String,
    pub base: Fingerprint,
    pub operation_count: usize,
    pub status: String,
    pub apply_enabled: bool,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct CandidateValidation {
    pub schema_version: u32,
    pub merge_id: String,
    pub candidate: Fingerprint,
    pub rebuilt_candidate: Fingerprint,
    pub matches_rebuilt_candidate: bool,
    pub mac_verified: bool,
    pub status: String,
}

struct Descriptor {
    plan_id: String,
    kind: &'static str,
    target: String,
    key: String,
    before: Vec<u8>,
    after: Vec<u8>,
    start_byte: Option<usize>,
    end_byte: Option<usize>,
    whole_script: bool,
}

fn merge_id(plan: &MergePlan) -> Result<String> {
    let mut unsigned = plan.clone();
    unsigned.merge_id.clear();
    let payload = serde_json::to_vec(&unsigned)?;
    if payload.len() > MAX_MERGE_INPUT_BYTES {
        bail!("Merge plan exceeds the 48 KiB worker portability limit");
    }
    let mut bytes = b"vpx-mcp-merge-plan-v1\0".to_vec();
    bytes.extend(payload);
    Ok(change_plan::sha(&bytes))
}

pub(crate) fn validate_merge_plan_size(plan: &MergePlan) -> Result<()> {
    if serde_json::to_vec(plan)?.len() > MAX_MERGE_INPUT_BYTES {
        bail!("Merge plan exceeds the 48 KiB worker portability limit");
    }
    Ok(())
}

fn validate_merge_envelope(plan: &MergePlan) -> Result<()> {
    if plan.schema_version != 1
        || plan.merge_id.len() != 64
        || !plan
            .merge_id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        || merge_id(plan)? != plan.merge_id
    {
        bail!("Unsupported or tampered merge plan");
    }
    if plan.base != plan.merged_changeset.plan.source {
        bail!("Merge plan base differs from its merged change set");
    }
    Ok(())
}

impl Descriptor {
    fn summary(&self) -> OperationSummary {
        OperationSummary {
            plan_id: self.plan_id.clone(),
            kind: self.kind.into(),
            target: self.target.clone(),
            before_sha256: change_plan::sha(&self.before),
            after_sha256: change_plan::sha(&self.after),
            start_byte: self.start_byte,
            end_byte: self.end_byte,
        }
    }

    fn supported(&self) -> bool {
        matches!(self.kind, "script" | "object_property" | "table_property")
    }
}

fn descriptor(operation: &Operation) -> Result<Descriptor> {
    let output = match operation {
        Operation::Script(plan) => Descriptor {
            plan_id: plan.plan_id.clone(),
            kind: "script",
            target: format!(
                "script bytes {}..{}",
                plan.match_byte_offset,
                plan.match_byte_offset + plan.old_text.len()
            ),
            key: "script".into(),
            before: plan.old_text.as_bytes().to_vec(),
            after: plan.new_text.as_bytes().to_vec(),
            start_byte: Some(plan.match_byte_offset),
            end_byte: Some(plan.match_byte_offset + plan.old_text.len()),
            whole_script: plan.operation == "exact_full_script_replace",
        },
        Operation::ObjectProperty(plan) => {
            let target = format!(
                "object {} ({}) property {:?}",
                plan.index, plan.item_name, plan.property
            );
            Descriptor {
                plan_id: plan.plan_id.clone(),
                kind: "object_property",
                key: format!("object:{}:{:?}", plan.index, plan.property),
                target,
                before: plan.old_value.to_bits().to_be_bytes().to_vec(),
                after: plan.new_value.to_bits().to_be_bytes().to_vec(),
                start_byte: None,
                end_byte: None,
                whole_script: false,
            }
        }
        Operation::TableProperty(plan) => Descriptor {
            plan_id: plan.plan_id.clone(),
            kind: "table_property",
            target: format!("table property {:?}", plan.property),
            key: format!("table:{:?}", plan.property),
            before: plan.old_value.to_bits().to_be_bytes().to_vec(),
            after: plan.new_value.to_bits().to_be_bytes().to_vec(),
            start_byte: None,
            end_byte: None,
            whole_script: false,
        },
        other => Descriptor {
            plan_id: other.id().to_owned(),
            kind: operation_name(other),
            target: operation_name(other).into(),
            key: format!("unsupported:{}", other.id()),
            before: Vec::new(),
            after: Vec::new(),
            start_byte: None,
            end_byte: None,
            whole_script: false,
        },
    };
    Ok(output)
}

fn operation_name(operation: &Operation) -> &'static str {
    match operation {
        Operation::Asset(_) => "asset",
        Operation::AssetAppend(_) => "asset_append",
        Operation::Collection(_) => "collection",
        Operation::MaterialAppend(_) => "material_append",
        Operation::ModernMaterial(_) => "modern_material",
        Operation::TableReference(_) => "table_reference",
        Operation::AssetRemove(_) => "asset_remove",
        Operation::TypedProperty(_) => "typed_property",
        Operation::ObjectReference(_) => "object_reference",
        Operation::ControlPoints(_) => "control_points",
        Operation::ItemAppend(_) => "item_append",
        Operation::ItemRemove(_) => "item_remove",
        Operation::Script(_) | Operation::ObjectProperty(_) | Operation::TableProperty(_) => {
            unreachable!("supported operations have explicit descriptors")
        }
    }
}

pub(crate) fn validate_input_size(
    left: &changeset::ChangeSet,
    right: &changeset::ChangeSet,
) -> Result<()> {
    if serde_json::to_vec(&(left, right))?.len() > MAX_MERGE_INPUT_BYTES {
        bail!("Combined changesets exceed the three-way analysis request limit");
    }
    Ok(())
}

fn decide(left: &Descriptor, right: &Descriptor) -> PairDecision {
    let (decision, reason) = if !left.supported() || !right.supported() {
        (
            "manual_review",
            "At least one operation kind is outside the conservative three-way scalar/script analysis.",
        )
    } else if left.plan_id == right.plan_id {
        (
            "duplicate",
            "Both contributions contain the same content-bound operation; retain it once.",
        )
    } else if left.kind == "script" && right.kind == "script" {
        let left_start = left.start_byte.unwrap_or_default();
        let left_end = left.end_byte.unwrap_or_default();
        let right_start = right.start_byte.unwrap_or_default();
        let right_end = right.end_byte.unwrap_or_default();
        if left.whole_script
            || right.whole_script
            || (left_start < right_end && right_start < left_end)
        {
            (
                "conflict",
                "Script edit byte ranges overlap in the common base.",
            )
        } else {
            (
                "independent_pending_merge",
                "Script edit byte ranges are disjoint; a later merge step must rebase and validate the combined script.",
            )
        }
    } else if left.key == right.key {
        if left.after == right.after {
            (
                "duplicate",
                "Both contributions produce the same value for the same target.",
            )
        } else {
            (
                "conflict",
                "Both contributions change the same target to different values.",
            )
        }
    } else {
        (
            "independent_pending_validation",
            "Targets differ; combined dependency and coupled-value validation is still required.",
        )
    };
    PairDecision {
        left_plan_id: left.plan_id.clone(),
        right_plan_id: right.plan_id.clone(),
        decision: decision.into(),
        reason: reason.into(),
    }
}

pub fn analyze(
    base: &Path,
    relative: &str,
    left: &changeset::ChangeSet,
    right: &changeset::ChangeSet,
) -> Result<Report> {
    validate_input_size(left, right)?;
    let base_before = change_plan::fingerprint(base)?;
    changeset::validate(base, relative, left)?;
    changeset::validate(base, relative, right)?;
    if left.plan.source != right.plan.source || left.plan.source_path != right.plan.source_path {
        bail!("Both changesets must bind the same exact base fingerprint and table path");
    }

    let left_descriptors = left
        .plan
        .operations
        .iter()
        .map(descriptor)
        .collect::<Result<Vec<_>>>()?;
    let right_descriptors = right
        .plan
        .operations
        .iter()
        .map(descriptor)
        .collect::<Result<Vec<_>>>()?;
    let mut pair_decisions = Vec::new();
    for left_operation in &left_descriptors {
        for right_operation in &right_descriptors {
            pair_decisions.push(decide(left_operation, right_operation));
        }
    }

    let conflict_count = pair_decisions
        .iter()
        .filter(|pair| pair.decision == "conflict")
        .count();
    let manual_review_count = pair_decisions
        .iter()
        .filter(|pair| pair.decision == "manual_review")
        .count();
    let mut blockers = Vec::new();
    if conflict_count > 0 {
        blockers.push("Conflicting edits require an explicit resolution.".into());
    }
    if manual_review_count > 0 {
        blockers.push("One or more operation kinds require manual review.".into());
    }

    let mut seen = BTreeSet::new();
    let mut combined = Vec::new();
    let mut deduplicated_operations = 0;
    for operation in left
        .plan
        .operations
        .iter()
        .chain(right.plan.operations.iter())
    {
        if !seen.insert(operation.id().to_owned()) {
            deduplicated_operations += 1;
        } else {
            combined.push(operation.clone());
        }
    }
    combined.sort_by(|left, right| left.id().cmp(right.id()));

    let combined_scripts = combined
        .iter()
        .filter(|operation| matches!(operation, Operation::Script(_)))
        .count();
    let combined_plan_id = if blockers.is_empty()
        && left_descriptors.iter().all(Descriptor::supported)
        && right_descriptors.iter().all(Descriptor::supported)
        && combined_scripts <= 1
    {
        match batch_plan::plan(base, relative, &combined) {
            Ok(plan) => Some(plan.plan_id),
            Err(error) => {
                blockers.push(format!("Combined candidate validation failed: {error}"));
                None
            }
        }
    } else if combined_scripts > 1 {
        let non_script = combined
            .iter()
            .filter(|operation| !matches!(operation, Operation::Script(_)))
            .cloned()
            .collect::<Vec<_>>();
        if non_script.len() >= 2 {
            if let Err(error) = batch_plan::plan(base, relative, &non_script) {
                blockers.push(format!(
                    "Combined non-script candidate validation failed: {error}"
                ));
            }
        }
        None
    } else {
        None
    };
    if change_plan::fingerprint(base)? != base_before {
        bail!("Common base changed during merge analysis");
    }

    let status = if conflict_count > 0 || manual_review_count > 0 || !blockers.is_empty() {
        "blocked"
    } else if combined_plan_id.is_some() {
        "compatible"
    } else {
        "requires_merge_execution"
    };
    Ok(Report {
        schema_version: 1,
        base: base_before,
        left_changeset_id: left.changeset_id.clone(),
        right_changeset_id: right.changeset_id.clone(),
        status: status.into(),
        left_operations: left_descriptors.iter().map(Descriptor::summary).collect(),
        right_operations: right_descriptors.iter().map(Descriptor::summary).collect(),
        pair_decisions,
        conflict_count,
        manual_review_count,
        deduplicated_operations,
        combined_plan_id,
        blockers,
    })
}

fn combined_operations(
    source: &Path,
    relative: &str,
    left: &changeset::ChangeSet,
    right: &changeset::ChangeSet,
) -> Result<Vec<Operation>> {
    let mut unique = std::collections::BTreeMap::new();
    for operation in left
        .plan
        .operations
        .iter()
        .chain(right.plan.operations.iter())
    {
        unique
            .entry(operation.id().to_owned())
            .or_insert_with(|| operation.clone());
    }
    let mut operations = unique.into_values().collect::<Vec<_>>();
    let scripts = operations
        .iter()
        .filter_map(|operation| match operation {
            Operation::Script(plan) => Some(plan.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    if scripts.len() > 1 {
        if scripts
            .iter()
            .any(|plan| plan.operation != "exact_script_fragment_replace")
        {
            bail!("Multiple whole-script edits cannot be merged automatically");
        }
        let script = vpin::vpx::open(source)?.read_gamedata()?.code.string;
        let fingerprint = change_plan::fingerprint(source)?;
        let start = scripts
            .iter()
            .map(|plan| plan.match_byte_offset)
            .min()
            .context("Missing script edit offset")?;
        let end = scripts
            .iter()
            .map(|plan| plan.match_byte_offset + plan.old_text.len())
            .max()
            .context("Missing script edit end")?;
        if !script.is_char_boundary(start) || !script.is_char_boundary(end) {
            bail!("Script edit boundary is not a UTF-8 character boundary");
        }
        let original_region = script
            .get(start..end)
            .context("Script edit span is outside the common base")?;
        let mut merged_region = original_region.to_owned();
        let mut ordered = scripts;
        ordered.sort_by_key(|plan| std::cmp::Reverse(plan.match_byte_offset));
        for plan in ordered {
            if plan.original_script_sha256 != change_plan::sha(script.as_bytes())
                || plan.original_script_bytes != script.len()
            {
                bail!("Script edit does not match the common base");
            }
            let local_start = plan.match_byte_offset - start;
            let local_end = local_start + plan.old_text.len();
            if merged_region.get(local_start..local_end) != Some(plan.old_text.as_str()) {
                bail!("Script edit fragment differs from the common base");
            }
            merged_region.replace_range(local_start..local_end, &plan.new_text);
        }
        let merged_script = change_plan::plan(
            source,
            relative,
            &change_plan::Edit {
                expected_source_sha256: fingerprint.sha256,
                old_text: original_region.to_owned(),
                new_text: merged_region,
            },
        )?;
        operations.retain(|operation| !matches!(operation, Operation::Script(_)));
        operations.push(Operation::Script(merged_script));
    }
    operations.sort_by(|left, right| left.id().cmp(right.id()));
    Ok(operations)
}

pub fn create_merge_plan(
    base: &Path,
    relative: &str,
    left: &changeset::ChangeSet,
    right: &changeset::ChangeSet,
    description: String,
) -> Result<MergePlan> {
    let analysis = analyze(base, relative, left, right)?;
    if analysis.status == "blocked" {
        bail!("Merge is blocked: {}", analysis.blockers.join("; "));
    }
    let operations = combined_operations(base, relative, left, right)?;
    let batch = batch_plan::plan(base, relative, &operations)?;
    let merged_changeset = changeset::create(base, relative, description, batch)?;
    let mut plan = MergePlan {
        schema_version: 1,
        merge_id: String::new(),
        base: analysis.base,
        left_changeset_id: left.changeset_id.clone(),
        right_changeset_id: right.changeset_id.clone(),
        merged_changeset,
    };
    plan.merge_id = merge_id(&plan)?;
    validate_merge_plan_size(&plan)?;
    Ok(plan)
}

pub fn validate_merge_plan(
    base: &Path,
    relative: &str,
    plan: &MergePlan,
) -> Result<MergeValidation> {
    validate_merge_plan_size(plan)?;
    validate_merge_envelope(plan)?;
    if plan.merged_changeset.plan.source_path != relative {
        bail!("Merge plan targets a different table path");
    }
    changeset::validate(base, relative, &plan.merged_changeset)?;
    Ok(MergeValidation {
        schema_version: 1,
        merge_id: plan.merge_id.clone(),
        merged_changeset_id: plan.merged_changeset.changeset_id.clone(),
        base: plan.base.clone(),
        operation_count: plan.merged_changeset.plan.operations.len(),
        status: "matches_current_common_base_preview_only".into(),
        apply_enabled: false,
    })
}

pub fn validate_candidate(
    source_root: &Path,
    base_relative: &str,
    output_root: &Path,
    candidate_relative: &str,
    plan: &MergePlan,
) -> Result<CandidateValidation> {
    let source_root = dunce::canonicalize(source_root)?;
    let output_root = dunce::canonicalize(output_root)?;
    let base = Workspace::new(&source_root)?.resolve(base_relative)?;
    let candidate = Workspace::new(&output_root)?.resolve(candidate_relative)?;
    validate_merge_plan(&base, base_relative, plan)?;
    let source_before = change_plan::fingerprint(&base)?;
    let candidate_before = change_plan::fingerprint(&candidate)?;
    let assets = batch_plan::configured_assets(&plan.merged_changeset.plan.operations)?;
    let staging = tempfile::tempdir()?;
    let receipt = crate::apply_batch::apply(
        &source_root,
        staging.path(),
        assets.as_deref(),
        "rebuilt-candidate.vpx",
        &plan.merged_changeset.plan,
        |_| Ok(()),
    )?;
    apply_plan::require_mac(&candidate)?;
    let candidate_after = change_plan::fingerprint(&candidate)?;
    if candidate_after != candidate_before || change_plan::fingerprint(&base)? != source_before {
        bail!("Base or candidate changed during independent validation");
    }
    let matches_rebuilt_candidate = candidate_after == receipt.output;
    Ok(CandidateValidation {
        schema_version: 1,
        merge_id: plan.merge_id.clone(),
        candidate: candidate_after,
        rebuilt_candidate: receipt.output,
        matches_rebuilt_candidate,
        mac_verified: true,
        status: if matches_rebuilt_candidate {
            "matches_independently_rebuilt_candidate".into()
        } else {
            "candidate_differs_from_rebuilt_plan".into()
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{property_plan, table_plan};
    use vpin::vpx::{
        self,
        gameitem::{GameItemEnum, flipper::Flipper},
    };

    fn fixture(path: &Path) -> Result<()> {
        vpx::new_minimal_vpx(path)?;
        let mut table = vpx::read(path)?;
        table.set_script("Option Explicit\r\nAlpha = 1\r\nBeta = 1\r\n".into());
        for index in 0..4 {
            let mut item = Flipper::default();
            item.name = format!("Flipper{index}");
            item.strength = 2000.0;
            item.is_locked = false;
            table.add_game_item(GameItemEnum::Flipper(item));
        }
        vpx::write(path, &table)?;
        Ok(())
    }

    fn property(path: &Path, index: usize, new_value: f32) -> Result<Operation> {
        let fingerprint = change_plan::fingerprint(path)?;
        Ok(Operation::ObjectProperty(property_plan::plan(
            path,
            "base.vpx",
            &property_plan::Edit {
                expected_source_sha256: fingerprint.sha256,
                index,
                expected_name: format!("Flipper{index}"),
                property: property_plan::Property::FlipperStrength,
                expected_value: 2000.0,
                new_value,
            },
        )?))
    }

    fn make_changeset(
        path: &Path,
        operations: &[Operation],
        description: &str,
    ) -> Result<changeset::ChangeSet> {
        let plan = batch_plan::plan(path, "base.vpx", operations)?;
        changeset::create(path, "base.vpx", description.into(), plan)
    }

    #[test]
    fn independent_edits_are_order_independent_and_conflicts_are_explicit() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("base.vpx");
        fixture(&path)?;
        let left = make_changeset(
            &path,
            &[property(&path, 0, 2100.0)?, property(&path, 1, 2200.0)?],
            "left",
        )?;
        let right = make_changeset(
            &path,
            &[property(&path, 2, 2300.0)?, property(&path, 3, 2400.0)?],
            "right",
        )?;

        let analysis = analyze(&path, "base.vpx", &left, &right)?;
        let swapped = analyze(&path, "base.vpx", &right, &left)?;
        assert_eq!(analysis.status, "compatible");
        assert_eq!(analysis.conflict_count, 0);
        assert!(analysis.combined_plan_id.is_some());
        assert_eq!(analysis.combined_plan_id, swapped.combined_plan_id);

        let conflict = make_changeset(
            &path,
            &[property(&path, 0, 2500.0)?, property(&path, 3, 2400.0)?],
            "conflict",
        )?;
        let blocked = analyze(&path, "base.vpx", &left, &conflict)?;
        assert_eq!(blocked.status, "blocked");
        assert_eq!(blocked.conflict_count, 1);
        assert!(
            create_merge_plan(
                &path,
                "base.vpx",
                &left,
                &conflict,
                "Must be refused".into(),
            )
            .is_err()
        );
        assert!(
            blocked
                .pair_decisions
                .iter()
                .any(|pair| pair.decision == "conflict")
        );
        Ok(())
    }

    #[test]
    fn identical_changes_deduplicate_and_script_overlap_blocks_merge() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("base.vpx");
        fixture(&path)?;
        let duplicate_left = make_changeset(
            &path,
            &[property(&path, 0, 2100.0)?, property(&path, 1, 2200.0)?],
            "left",
        )?;
        let duplicate_right = make_changeset(
            &path,
            &[property(&path, 0, 2100.0)?, property(&path, 2, 2300.0)?],
            "right",
        )?;
        let duplicate = analyze(&path, "base.vpx", &duplicate_left, &duplicate_right)?;
        assert_eq!(duplicate.status, "compatible");
        assert_eq!(duplicate.deduplicated_operations, 1);
        assert!(
            duplicate
                .pair_decisions
                .iter()
                .any(|pair| pair.decision == "duplicate")
        );

        let source = change_plan::fingerprint(&path)?;
        let script_edit = |old: &str, new: &str| -> Result<Operation> {
            Ok(Operation::Script(change_plan::plan(
                &path,
                "base.vpx",
                &change_plan::Edit {
                    expected_source_sha256: source.sha256.clone(),
                    old_text: old.into(),
                    new_text: new.into(),
                },
            )?))
        };
        let shared = table_plan::plan(
            &path,
            "base.vpx",
            &table_plan::Edit {
                expected_source_sha256: source.sha256.clone(),
                property: table_plan::Property::Friction,
                expected_value: vpx::open(&path)?.read_gamedata()?.friction,
                new_value: 0.4,
            },
        )?;
        let left_script = make_changeset(
            &path,
            &[
                script_edit("Alpha = 1", "Alpha = 2")?,
                Operation::TableProperty(shared.clone()),
            ],
            "script left",
        )?;
        let disjoint = make_changeset(
            &path,
            &[
                script_edit("Beta = 1", "Beta = 2")?,
                Operation::TableProperty(shared.clone()),
            ],
            "script right",
        )?;
        let disjoint_analysis = analyze(&path, "base.vpx", &left_script, &disjoint)?;
        assert_eq!(disjoint_analysis.status, "requires_merge_execution");
        assert_eq!(disjoint_analysis.conflict_count, 0);
        let merge_plan = create_merge_plan(
            &path,
            "base.vpx",
            &left_script,
            &disjoint,
            "Combined disjoint scripts".into(),
        )?;
        assert_eq!(
            validate_merge_plan(&path, "base.vpx", &merge_plan)?.status,
            "matches_current_common_base_preview_only"
        );
        let candidate_root = tempfile::tempdir()?;
        crate::apply_batch::apply(
            directory.path(),
            candidate_root.path(),
            None,
            "candidate.vpx",
            &merge_plan.merged_changeset.plan,
            |_| Ok(()),
        )?;
        let merged_table = vpx::read(&candidate_root.path().join("candidate.vpx"))?;
        assert!(merged_table.gamedata.code.string.contains("Alpha = 2"));
        assert!(merged_table.gamedata.code.string.contains("Beta = 2"));
        let candidate = validate_candidate(
            directory.path(),
            "base.vpx",
            candidate_root.path(),
            "candidate.vpx",
            &merge_plan,
        )?;
        assert!(candidate.matches_rebuilt_candidate);
        assert_eq!(candidate.status, "matches_independently_rebuilt_candidate");
        let candidate_path = candidate_root.path().join("candidate.vpx");
        let mut changed_candidate = vpx::read(&candidate_path)?;
        changed_candidate.set_script("Unexpected = True\r\n".into());
        vpx::write(&candidate_path, &changed_candidate)?;
        let mismatch = validate_candidate(
            directory.path(),
            "base.vpx",
            candidate_root.path(),
            "candidate.vpx",
            &merge_plan,
        )?;
        assert!(!mismatch.matches_rebuilt_candidate);
        assert_eq!(mismatch.status, "candidate_differs_from_rebuilt_plan");
        let mut tampered = merge_plan.clone();
        tampered.left_changeset_id = "0".repeat(64);
        assert!(validate_merge_plan(&path, "base.vpx", &tampered).is_err());

        let overlapping = make_changeset(
            &path,
            &[
                script_edit("Alpha = 1", "Alpha = 3")?,
                Operation::TableProperty(shared),
            ],
            "script overlap",
        )?;
        let overlap_analysis = analyze(&path, "base.vpx", &left_script, &overlapping)?;
        assert_eq!(overlap_analysis.status, "blocked");
        assert_eq!(overlap_analysis.conflict_count, 1);
        Ok(())
    }

    #[test]
    fn stale_common_base_is_refused() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("base.vpx");
        fixture(&path)?;
        let left = make_changeset(
            &path,
            &[property(&path, 0, 2100.0)?, property(&path, 1, 2200.0)?],
            "left",
        )?;
        let right = make_changeset(
            &path,
            &[property(&path, 2, 2300.0)?, property(&path, 3, 2400.0)?],
            "right",
        )?;
        let mut table = vpx::read(&path)?;
        table.gamedata.friction = 0.4;
        vpx::write(&path, &table)?;
        assert!(analyze(&path, "base.vpx", &left, &right).is_err());
        Ok(())
    }
}
