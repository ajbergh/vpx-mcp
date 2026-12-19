//! Typed global physics previews and exact sized GameData patching.
use crate::{
    apply_plan,
    change_plan::{self, Fingerprint, PlanValidation},
};
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::Path;
use vpin::vpx::{self, gamedata::GameData};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Property {
    GravityInternal,
    Friction,
    Elasticity,
    ElasticFalloff,
    SlopeMinDeg,
    SlopeMaxDeg,
    GlobalDifficulty,
}

impl Property {
    pub(crate) fn tag(self) -> &'static [u8; 4] {
        match self {
            Self::GravityInternal => b"GAVT",
            Self::Friction => b"FRCT",
            Self::Elasticity => b"ELAS",
            Self::ElasticFalloff => b"ELFA",
            Self::SlopeMinDeg => b"SLOP",
            Self::SlopeMaxDeg => b"SLPX",
            Self::GlobalDifficulty => b"TDFT",
        }
    }
    fn bounds(self) -> (f32, f32) {
        match self {
            Self::GravityInternal => (0.0, 10.0),
            Self::Elasticity => (0.0, 2.0),
            Self::SlopeMinDeg | Self::SlopeMaxDeg => (0.0, 30.0),
            _ => (0.0, 1.0),
        }
    }
    pub(crate) fn read(self, d: &GameData) -> f32 {
        match self {
            Self::GravityInternal => d.gravity,
            Self::Friction => d.friction,
            Self::Elasticity => d.elasticity,
            Self::ElasticFalloff => d.elastic_falloff,
            Self::SlopeMinDeg => d.angle_tilt_min,
            Self::SlopeMaxDeg => d.angle_tilt_max,
            Self::GlobalDifficulty => d.global_difficulty,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub expected_source_sha256: String,
    pub property: Property,
    pub expected_value: f32,
    pub new_value: f32,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub schema_version: u32,
    pub plan_id: String,
    pub operation: String,
    pub source_path: String,
    pub source: Fingerprint,
    pub property: Property,
    pub old_value: f32,
    pub new_value: f32,
    pub policy_min: f32,
    pub policy_max: f32,
    pub apply_enabled: bool,
}

fn u32_at(b: &[u8], at: usize) -> Result<u32> {
    let end = at.checked_add(4).context("Record offset overflow")?;
    Ok(u32::from_le_bytes(
        b.get(at..end).context("Truncated record")?.try_into()?,
    ))
}

/// GameData uses sized BIFF records except CODE, which has a separate
/// length-prefixed payload. Unknown sized records and script bytes are retained.
pub(crate) fn patch(raw: &[u8], property: Property, old: f32, new: f32) -> Result<Vec<u8>> {
    patch_u32(raw, property.tag(), old.to_bits(), new.to_bits())
}

pub(crate) fn patch_u32(raw: &[u8], wanted: &[u8; 4], old: u32, new: u32) -> Result<Vec<u8>> {
    let mut at = 0usize;
    let mut found = None;
    let mut ended = false;
    let mut code = false;
    while at < raw.len() {
        let size = u32_at(raw, at)? as usize;
        if size < 4 {
            bail!("Invalid BIFF size");
        }
        let tag_start = at.checked_add(4).context("Offset overflow")?;
        let payload = tag_start.checked_add(4).context("Offset overflow")?;
        let tag = raw.get(tag_start..payload).context("Truncated tag")?;
        let mut end = tag_start.checked_add(size).context("Record overflow")?;
        if tag == b"CODE" {
            if code || size != 4 {
                bail!("Unsupported CODE layout");
            }
            code = true;
            let len = u32_at(raw, end)? as usize;
            end = end
                .checked_add(4)
                .and_then(|v| v.checked_add(len))
                .context("CODE overflow")?;
        }
        if end > raw.len() {
            bail!("Truncated GameData record");
        }
        if tag == b"ENDB" {
            if size != 4 || end != raw.len() {
                bail!("Invalid ENDB");
            }
            ended = true;
            break;
        }
        if tag == wanted {
            if size != 8 || found.is_some() || u32_at(raw, payload)? != old {
                bail!("Ambiguous or mismatched stored four-byte record");
            }
            found = Some(payload);
        }
        at = end;
    }
    if !ended {
        bail!("Missing GameData ENDB");
    }
    let offset = found.context("Explicit property record missing")?;
    let mut out = raw.to_vec();
    out[offset..offset + 4].copy_from_slice(&new.to_le_bytes());
    Ok(out)
}

pub fn plan(path: &Path, relative: &str, edit: &Edit) -> Result<Plan> {
    let (min, max) = edit.property.bounds();
    if !edit.expected_value.is_finite()
        || !edit.new_value.is_finite()
        || !(min..=max).contains(&edit.new_value)
        || edit.new_value == edit.expected_value
    {
        bail!("Invalid or no-op property proposal; policy range [{min},{max}]");
    }
    let source = change_plan::fingerprint(path)?;
    if source.sha256 != edit.expected_source_sha256 {
        bail!("Source fingerprint mismatch");
    }
    let d = vpx::open(path)?.read_gamedata()?;
    if d.locked.unwrap_or(0) & 1 != 0 {
        bail!("Table is editor-locked");
    }
    let old = edit.property.read(&d);
    if old.to_bits() != edit.expected_value.to_bits() {
        bail!("Stored property differs from expected f32 bits");
    }
    match edit.property {
        Property::SlopeMinDeg
            if !d.angle_tilt_max.is_finite() || edit.new_value > d.angle_tilt_max =>
        {
            bail!("Minimum slope cannot exceed stored maximum")
        }
        Property::SlopeMaxDeg
            if !d.angle_tilt_min.is_finite() || edit.new_value < d.angle_tilt_min =>
        {
            bail!("Maximum slope cannot be below stored minimum")
        }
        _ => {}
    }
    // Refuse unsupported layout already at planning time.
    let (raw, _) = apply_plan::snapshot(path)?;
    patch(&raw, edit.property, old, edit.new_value)?;
    if change_plan::fingerprint(path)? != source {
        bail!("Source changed during planning");
    }
    let mut p = Plan {
        schema_version: 1,
        plan_id: String::new(),
        operation: "preview_table_property_replace".into(),
        source_path: relative.into(),
        source,
        property: edit.property,
        old_value: old,
        new_value: edit.new_value,
        policy_min: min,
        policy_max: max,
        apply_enabled: false,
    };
    let mut bytes = b"vpx-mcp-table-property-v1\0".to_vec();
    bytes.extend(serde_json::to_vec(&p)?);
    p.plan_id = change_plan::sha(&bytes);
    Ok(p)
}
pub fn validate_plan(path: &Path, relative: &str, p: &Plan) -> Result<PlanValidation> {
    if p.schema_version != 1
        || p.operation != "preview_table_property_replace"
        || p.source_path != relative
        || p.apply_enabled
    {
        bail!("Unsupported global property plan");
    }
    let rebuilt = plan(
        path,
        relative,
        &Edit {
            expected_source_sha256: p.source.sha256.clone(),
            property: p.property,
            expected_value: p.old_value,
            new_value: p.new_value,
        },
    )?;
    if &rebuilt != p {
        bail!("Plan differs from recomputed preview");
    }
    Ok(PlanValidation {
        schema_version: 1,
        plan_id: rebuilt.plan_id,
        source: rebuilt.source,
        status: "matches_current_source_preview_only".into(),
        apply_enabled: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn global_fields_have_exact_records_and_preserve_script() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        table.set_script("' GAVT FRCT ELAS SLOP ENDB".into());
        table.gamedata.angle_tilt_min = 5.0;
        table.gamedata.angle_tilt_max = 7.0;
        vpx::write(&path, &table)?;
        let source = change_plan::fingerprint(&path)?;
        let data = vpx::open(&path)?.read_gamedata()?;
        let (raw, _) = apply_plan::snapshot(&path)?;
        for (property, new_value) in [
            (Property::GravityInternal, 1.2),
            (Property::Friction, 0.3),
            (Property::Elasticity, 0.5),
            (Property::ElasticFalloff, 0.2),
            (Property::SlopeMinDeg, 4.0),
            (Property::SlopeMaxDeg, 8.0),
            (Property::GlobalDifficulty, 0.4),
        ] {
            let old = property.read(&data);
            let new_value = if old == new_value {
                (new_value + property.bounds().1) / 2.0
            } else {
                new_value
            };
            let p = plan(
                &path,
                "source.vpx",
                &Edit {
                    expected_source_sha256: source.sha256.clone(),
                    property,
                    expected_value: old,
                    new_value,
                },
            )?;
            assert_eq!(validate_plan(&path, "source.vpx", &p)?.plan_id, p.plan_id);
            let updated = patch(&raw, property, old, new_value)?;
            assert_eq!(patch(&updated, property, new_value, old)?, raw);
            assert!(raw.iter().zip(&updated).filter(|(a, b)| a != b).count() <= 4);
        }
        assert!(
            plan(
                &path,
                "source.vpx",
                &Edit {
                    expected_source_sha256: source.sha256.clone(),
                    property: Property::SlopeMinDeg,
                    expected_value: 5.0,
                    new_value: 9.0
                }
            )
            .is_err()
        );
        assert_eq!(change_plan::fingerprint(&path)?, source);
        Ok(())
    }
}
