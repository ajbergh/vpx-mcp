//! Portable envelope for reviewed, fingerprint-bound batch plans.
use anyhow::{Result, bail};
use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;

use crate::{
    batch_plan,
    change_plan::{self, Fingerprint},
    property_plan, table_plan,
};
use vpin::vpx;

const MAX_CHANGESET_BYTES: usize = 64 * 1024;
const MAX_DESCRIPTION_BYTES: usize = 1024;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeSet {
    pub schema_version: u32,
    pub changeset_id: String,
    pub description: String,
    pub plan: batch_plan::Plan,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Summary {
    pub schema_version: u32,
    pub changeset_id: String,
    pub description: String,
    pub source_path: String,
    pub base: Fingerprint,
    pub operations: Vec<String>,
    pub apply_enabled: bool,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct Validation {
    pub schema_version: u32,
    pub changeset_id: String,
    pub status: String,
    pub base: Fingerprint,
    pub operations: usize,
    pub apply_enabled: bool,
}

fn validate_description(description: &str) -> Result<()> {
    if description.trim().is_empty()
        || description.len() > MAX_DESCRIPTION_BYTES
        || description
            .chars()
            .any(|character| character.is_control() && !"\n\r\t".contains(character))
    {
        bail!("description must be 1–1024 UTF-8 bytes and contain no control characters");
    }
    Ok(())
}

fn changeset_id(changeset: &ChangeSet) -> Result<String> {
    let mut unsigned = changeset.clone();
    unsigned.changeset_id.clear();
    let payload = serde_json::to_vec(&unsigned)?;
    if payload.len() > MAX_CHANGESET_BYTES {
        bail!("Change set exceeds the 64 KiB portability limit");
    }
    let mut digest = Sha256::new();
    digest.update(b"vpx-mcp-changeset-v1\0");
    digest.update(payload);
    Ok(format!("{:x}", digest.finalize()))
}

fn validate_envelope(changeset: &ChangeSet) -> Result<()> {
    validate_description(&changeset.description)?;
    if changeset.schema_version != 1
        || changeset.plan.schema_version != 1
        || changeset.plan.operation != "preview_batch_replace"
        || changeset.plan.apply_enabled
    {
        bail!("Unsupported or apply-enabled change set");
    }
    if changeset.changeset_id.len() != 64
        || !changeset
            .changeset_id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        bail!("changeset_id must be a lowercase SHA-256");
    }
    if changeset_id(changeset)? != changeset.changeset_id {
        bail!("Change-set content does not match changeset_id");
    }
    Ok(())
}

pub fn create(
    source: &Path,
    relative: &str,
    description: String,
    plan: batch_plan::Plan,
) -> Result<ChangeSet> {
    validate_description(&description)?;
    if plan.source_path != relative {
        bail!("Batch plan source path differs from the requested table path");
    }
    batch_plan::validate_plan(source, relative, &plan)?;
    let mut changeset = ChangeSet {
        schema_version: 1,
        changeset_id: String::new(),
        description,
        plan,
    };
    changeset.changeset_id = changeset_id(&changeset)?;
    Ok(changeset)
}

pub fn inspect(changeset: &ChangeSet) -> Result<Summary> {
    validate_envelope(changeset)?;
    let operations = changeset
        .plan
        .operations
        .iter()
        .map(operation_name)
        .map(str::to_owned)
        .collect();
    Ok(Summary {
        schema_version: 1,
        changeset_id: changeset.changeset_id.clone(),
        description: changeset.description.clone(),
        source_path: changeset.plan.source_path.clone(),
        base: changeset.plan.source.clone(),
        operations,
        apply_enabled: false,
    })
}

pub fn validate(source: &Path, relative: &str, changeset: &ChangeSet) -> Result<Validation> {
    validate_envelope(changeset)?;
    if changeset.plan.source_path != relative {
        bail!("Change set targets a different table path");
    }
    batch_plan::validate_plan(source, relative, &changeset.plan)?;
    Ok(Validation {
        schema_version: 1,
        changeset_id: changeset.changeset_id.clone(),
        status: "matches_current_source_and_inputs_preview_only".into(),
        base: changeset.plan.source.clone(),
        operations: changeset.plan.operations.len(),
        apply_enabled: false,
    })
}

pub fn reverse(source: &Path, relative: &str, changeset: &ChangeSet) -> Result<ChangeSet> {
    validate_envelope(changeset)?;
    if changeset.plan.source_path != relative {
        bail!("Change set targets a different table path");
    }

    let mut reversed = Vec::with_capacity(changeset.plan.operations.len());
    for operation in &changeset.plan.operations {
        reversed.push(reverse_operation(source, relative, operation)?);
    }
    let plan = batch_plan::plan(source, relative, &reversed)?;
    create(
        source,
        relative,
        format!("Reverse: {}", changeset.description),
        plan,
    )
}

fn reverse_operation(
    source: &Path,
    relative: &str,
    operation: &batch_plan::Operation,
) -> Result<batch_plan::Operation> {
    let fingerprint = change_plan::fingerprint(source)?;
    match operation {
        batch_plan::Operation::Script(plan) => {
            let script = vpx::open(source)?.read_gamedata()?.code.string;
            if change_plan::sha(script.as_bytes()) != plan.proposed_script_sha256
                || script.len() != plan.proposed_script_bytes
            {
                bail!("Current script does not match the change set's proposed result");
            }

            let (original, inverse) = match plan.operation.as_str() {
                "exact_full_script_replace" => {
                    if change_plan::sha(plan.old_text.as_bytes()) != plan.original_script_sha256
                        || plan.old_text.len() != plan.original_script_bytes
                        || plan.new_text != script
                    {
                        bail!("Full-script change set does not contain a verified inverse");
                    }
                    (
                        plan.old_text.clone(),
                        change_plan::plan_full(
                            source,
                            relative,
                            &change_plan::FullEdit {
                                expected_source_sha256: fingerprint.sha256.clone(),
                                expected_script_sha256: plan.proposed_script_sha256.clone(),
                                new_text: plan.old_text.clone(),
                            },
                        )?,
                    )
                }
                "exact_script_fragment_replace" => {
                    let start = plan.match_byte_offset;
                    let end = start
                        .checked_add(plan.new_text.len())
                        .ok_or_else(|| anyhow::anyhow!("Script offset overflow"))?;
                    if !script.is_char_boundary(start)
                        || !script.is_char_boundary(end)
                        || script.get(start..end) != Some(plan.new_text.as_str())
                    {
                        bail!("Current script fragment differs from the proposed result");
                    }
                    let mut original = String::with_capacity(
                        script.len() - plan.new_text.len() + plan.old_text.len(),
                    );
                    original.push_str(&script[..start]);
                    original.push_str(&plan.old_text);
                    original.push_str(&script[end..]);
                    if change_plan::sha(original.as_bytes()) != plan.original_script_sha256
                        || original.len() != plan.original_script_bytes
                    {
                        bail!(
                            "Reconstructed original script does not match its recorded fingerprint"
                        );
                    }

                    let inverse = if original.len() <= 8192 && script.len() <= 8192 {
                        change_plan::plan_full(
                            source,
                            relative,
                            &change_plan::FullEdit {
                                expected_source_sha256: fingerprint.sha256.clone(),
                                expected_script_sha256: plan.proposed_script_sha256.clone(),
                                new_text: original.clone(),
                            },
                        )?
                    } else if !plan.new_text.is_empty() {
                        change_plan::plan(
                            source,
                            relative,
                            &change_plan::Edit {
                                expected_source_sha256: fingerprint.sha256.clone(),
                                old_text: plan.new_text.clone(),
                                new_text: plan.old_text.clone(),
                            },
                        )?
                    } else {
                        bail!(
                            "Large script deletions cannot be reversed losslessly by the current policy"
                        );
                    };
                    (original, inverse)
                }
                _ => bail!("Unsupported script operation in change set"),
            };
            if change_plan::sha(original.as_bytes()) != inverse.proposed_script_sha256 {
                bail!("Generated script reversal does not match the verified original");
            }
            Ok(batch_plan::Operation::Script(inverse))
        }
        batch_plan::Operation::ObjectProperty(plan) => {
            Ok(batch_plan::Operation::ObjectProperty(property_plan::plan(
                source,
                relative,
                &property_plan::Edit {
                    expected_source_sha256: fingerprint.sha256,
                    index: plan.index,
                    expected_name: plan.item_name.clone(),
                    property: plan.property,
                    expected_value: plan.new_value,
                    new_value: plan.old_value,
                },
            )?))
        }
        batch_plan::Operation::TableProperty(plan) => {
            Ok(batch_plan::Operation::TableProperty(table_plan::plan(
                source,
                relative,
                &table_plan::Edit {
                    expected_source_sha256: fingerprint.sha256,
                    property: plan.property,
                    expected_value: plan.new_value,
                    new_value: plan.old_value,
                },
            )?))
        }
        other => bail!(
            "Reversal is not supported for the {} operation; source remains unchanged and recovery requires a verified original or backup",
            operation_name(other)
        ),
    }
}

fn operation_name(operation: &batch_plan::Operation) -> &'static str {
    match operation {
        batch_plan::Operation::Script(_) => "script",
        batch_plan::Operation::ObjectProperty(_) => "object_property",
        batch_plan::Operation::TableProperty(_) => "table_property",
        batch_plan::Operation::Asset(_) => "asset",
        batch_plan::Operation::AssetAppend(_) => "asset_append",
        batch_plan::Operation::Collection(_) => "collection",
        batch_plan::Operation::MaterialAppend(_) => "material_append",
        batch_plan::Operation::ModernMaterial(_) => "modern_material",
        batch_plan::Operation::TableReference(_) => "table_reference",
        batch_plan::Operation::AssetRemove(_) => "asset_remove",
        batch_plan::Operation::TypedProperty(_) => "typed_property",
        batch_plan::Operation::ObjectReference(_) => "object_reference",
        batch_plan::Operation::ControlPoints(_) => "control_points",
        batch_plan::Operation::ItemAppend(_) => "item_append",
        batch_plan::Operation::ItemRemove(_) => "item_remove",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{change_plan, table_plan};
    use vpin::vpx;

    fn sample_changeset(path: &Path) -> Result<ChangeSet> {
        vpx::new_minimal_vpx(path)?;
        let mut table = vpx::read(path)?;
        table.set_script("Option Explicit\r\nConst Value = 1\r\n".into());
        table.gamedata.friction = 0.3;
        vpx::write(path, &table)?;
        let source = change_plan::fingerprint(path)?;
        let script = batch_plan::Operation::Script(change_plan::plan(
            path,
            "base.vpx",
            &change_plan::Edit {
                expected_source_sha256: source.sha256.clone(),
                old_text: "Value = 1".into(),
                new_text: "Value = 2".into(),
            },
        )?);
        let physics = batch_plan::Operation::TableProperty(table_plan::plan(
            path,
            "base.vpx",
            &table_plan::Edit {
                expected_source_sha256: source.sha256,
                property: table_plan::Property::Friction,
                expected_value: 0.3,
                new_value: 0.5,
            },
        )?);
        let plan = batch_plan::plan(path, "base.vpx", &[script, physics])?;
        create(path, "base.vpx", "Test changeset".into(), plan)
    }

    #[test]
    fn change_set_roundtrips_and_revalidates_current_source() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("base.vpx");
        let changeset = sample_changeset(&path)?;
        let encoded = serde_json::to_vec(&changeset)?;
        assert!(encoded.len() <= MAX_CHANGESET_BYTES);
        let decoded: ChangeSet = serde_json::from_slice(&encoded)?;
        let summary = inspect(&decoded)?;
        assert_eq!(summary.operations, ["script", "table_property"]);
        assert!(!summary.apply_enabled);
        let validation = validate(&path, "base.vpx", &decoded)?;
        assert_eq!(validation.changeset_id, decoded.changeset_id);
        assert!(!validation.apply_enabled);
        Ok(())
    }

    #[test]
    fn changed_payload_stale_source_and_wrong_path_are_refused() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("base.vpx");
        let changeset = sample_changeset(&path)?;

        let mut tampered = changeset.clone();
        tampered.description.push('!');
        assert!(inspect(&tampered).is_err());
        assert!(validate(&path, "other.vpx", &changeset).is_err());

        let mut table = vpx::read(&path)?;
        table.gamedata.friction = 0.4;
        vpx::write(&path, &table)?;
        assert!(validate(&path, "base.vpx", &changeset).is_err());
        Ok(())
    }

    #[test]
    fn reverse_requires_exact_proposed_state_and_rebuilds_an_inverse_preview() -> Result<()> {
        let source_root = tempfile::tempdir()?;
        let candidate_root = tempfile::tempdir()?;
        let restored_root = tempfile::tempdir()?;
        let path = source_root.path().join("base.vpx");
        let changeset = sample_changeset(&path)?;
        crate::apply_batch::apply(
            source_root.path(),
            candidate_root.path(),
            None,
            "base.vpx",
            &changeset.plan,
            |_| Ok(()),
        )?;
        let candidate = candidate_root.path().join("base.vpx");

        let reversed = reverse(&candidate, "base.vpx", &changeset)?;
        assert_eq!(validate(&candidate, "base.vpx", &reversed)?.operations, 2);
        assert_eq!(inspect(&reversed)?.operations, ["script", "table_property"]);

        crate::apply_batch::apply(
            candidate_root.path(),
            restored_root.path(),
            None,
            "base.vpx",
            &reversed.plan,
            |_| Ok(()),
        )?;
        let restored = vpx::read(&restored_root.path().join("base.vpx"))?;
        assert_eq!(
            restored.gamedata.code.string,
            "Option Explicit\r\nConst Value = 1\r\n"
        );
        assert_eq!(restored.gamedata.friction, 0.3);

        let mut table = vpx::read(&candidate)?;
        table.gamedata.friction = 0.6;
        vpx::write(&candidate, &table)?;
        assert!(reverse(&candidate, "base.vpx", &changeset).is_err());
        Ok(())
    }
}
