//! Typed preview only. No object mutation, no approval or publication path.
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::Path;
use vpin::vpx::{self, gameitem::GameItemEnum};
use crate::change_plan::{self, Fingerprint};

/// Explicit first-generation property allowlist. These are stored f32 values,
/// not effective runtime physics. Bounds are conservative tool policy, not
/// authoritative Visual Pinball engine limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Property {
    FlipperStrength, FlipperMass, FlipperElasticity, FlipperFriction,
    BumperForce, BumperRadius, BumperThreshold,
    LightIntensity, LightFadeSpeedUp, LightFadeSpeedDown,
    KickerRadius, KickerOrientation, KickerScatter,
}

impl Property {
    pub(crate) fn bounds(self) -> (f32, f32) {
        match self {
            Self::FlipperMass => (0.01, 100.0),
            Self::FlipperElasticity => (0.0, 2.0),
            Self::FlipperFriction => (0.0, 1.0),
            Self::BumperRadius | Self::KickerRadius => (0.1, 1000.0),
            Self::KickerOrientation => (-360.0, 360.0),
            Self::KickerScatter => (0.0, 360.0),
            Self::BumperThreshold => (0.0, 10000.0),
            _ => (0.0, 100000.0),
        }
    }

    pub(crate) fn read(self, item: &GameItemEnum) -> Result<f32> {
        let value = match (self, item) {
            (Self::FlipperStrength, GameItemEnum::Flipper(v)) => v.strength,
            (Self::FlipperMass, GameItemEnum::Flipper(v)) => v.mass,
            (Self::FlipperElasticity, GameItemEnum::Flipper(v)) => v.elasticity,
            (Self::FlipperFriction, GameItemEnum::Flipper(v)) => v.friction,
            (Self::BumperForce, GameItemEnum::Bumper(v)) => v.force,
            (Self::BumperRadius, GameItemEnum::Bumper(v)) => v.radius,
            (Self::BumperThreshold, GameItemEnum::Bumper(v)) => v.threshold,
            (Self::LightIntensity, GameItemEnum::Light(v)) => v.intensity,
            (Self::LightFadeSpeedUp, GameItemEnum::Light(v)) => v.fade_speed_up,
            (Self::LightFadeSpeedDown, GameItemEnum::Light(v)) => v.fade_speed_down,
            (Self::KickerRadius, GameItemEnum::Kicker(v)) => v.radius,
            (Self::KickerOrientation, GameItemEnum::Kicker(v)) => v.orientation,
            (Self::KickerScatter, GameItemEnum::Kicker(v)) => v.scatter,
            _ => bail!("Property is not supported for this game-item type"),
        };
        if !value.is_finite() { bail!("Stored property is not finite"); }
        Ok(value)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub expected_source_sha256: String,
    /// Zero-based game-item index in this exact source revision.
    pub index: usize,
    /// Exact, case-sensitive stored object name as an additional identity check.
    pub expected_name: String,
    pub property: Property,
    /// Expected stored value, converted to f32 by JSON decoding.
    pub expected_value: f32,
    /// Proposed stored value; must be finite and within tool policy bounds.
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
    pub index: usize,
    pub item_name: String,
    pub item_type: String,
    pub property: Property,
    pub old_value: f32,
    pub new_value: f32,
    pub policy_min: f32,
    pub policy_max: f32,
    pub apply_enabled: bool,
}

fn validate(edit: &Edit) -> Result<()> {
    if edit.expected_source_sha256.len() != 64 ||
        !edit.expected_source_sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        bail!("expected_source_sha256 must be a lowercase SHA-256");
    }
    if edit.expected_name.is_empty() || edit.expected_name.len() > 256 || edit.expected_name.contains('\0') {
        bail!("Expected object name must contain 1–256 UTF-8 bytes without NUL");
    }
    let (min, max) = edit.property.bounds();
    if !edit.expected_value.is_finite() || !edit.new_value.is_finite()
        || !(min..=max).contains(&edit.new_value) {
        bail!("Expected value must be finite and proposed value must be within tool policy bounds [{min}, {max}]");
    }
    if edit.expected_value == edit.new_value { bail!("No-op property edit"); }
    Ok(())
}

pub fn plan(path: &Path, relative: &str, edit: &Edit) -> Result<Plan> {
    validate(edit)?;
    let before = change_plan::fingerprint(path)?;
    if before.sha256 != edit.expected_source_sha256 { bail!("Source fingerprint mismatch; inspect again"); }
    let mut file = vpx::open(path).context("Cannot open VPX for property planning")?;
    let data = file.read_gamedata()?;
    if data.locked.unwrap_or(0) & 1 != 0 { bail!("Table is editor-locked"); }
    let items = file.read_gameitems()?;
    let item = items.get(edit.index).context("Game item index out of range")?;
    if item.name() != edit.expected_name { bail!("Stored item name does not match expected_name"); }
    if item.is_locked() == Some(true) { bail!("Game item is editor-locked"); }
    let old = edit.property.read(item)?;
    if old != edit.expected_value { bail!("Stored property differs from expected_value"); }
    let (min, max) = edit.property.bounds();
    let mut plan = Plan { schema_version: 1, plan_id: String::new(),
        operation: "preview_object_property_replace".into(), source_path: relative.into(),
        source: before.clone(), index: edit.index, item_name: item.name().into(),
        item_type: item.type_name(), property: edit.property, old_value: old,
        new_value: edit.new_value, policy_min: min, policy_max: max, apply_enabled: false };
    let mut digest_input = b"vpx-mcp-property-plan-v1\0".to_vec();
    digest_input.extend(serde_json::to_vec(&plan)?);
    plan.plan_id = change_plan::sha(&digest_input);
    if change_plan::fingerprint(path)? != before { bail!("Source changed during planning"); }
    Ok(plan)
}

pub fn validate_plan(path: &Path, relative: &str, supplied: &Plan) -> Result<change_plan::PlanValidation> {
    if supplied.schema_version != 1 || supplied.source_path != relative
        || supplied.operation != "preview_object_property_replace" || supplied.apply_enabled {
        bail!("Unsupported or mismatched property plan");
    }
    let regenerated = plan(path, relative, &Edit {
        expected_source_sha256: supplied.source.sha256.clone(), index: supplied.index,
        expected_name: supplied.item_name.clone(), property: supplied.property,
        expected_value: supplied.old_value, new_value: supplied.new_value,
    })?;
    if &regenerated != supplied { bail!("Property plan differs from recomputed preview"); }
    Ok(change_plan::PlanValidation { schema_version: 1, plan_id: regenerated.plan_id,
        status: "matches_current_source_preview_only".into(), source: regenerated.source,
        apply_enabled: false })
}

#[cfg(test)]
mod tests {
    use super::*;
    use vpin::vpx::gameitem::flipper::Flipper;

    #[test]
    fn typed_plan_checks_identity_range_staleness_and_preserves_source() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        let mut flipper = Flipper::default();
        flipper.name = "LeftFlipper".into();
        flipper.strength = 2200.0;
        flipper.is_locked = false;
        table.add_game_item(GameItemEnum::Flipper(flipper));
        vpx::write(&path, &table)?;
        let before = change_plan::fingerprint(&path)?;
        let mut edit = Edit { expected_source_sha256: before.sha256.clone(),
            index: 0, expected_name: "LeftFlipper".into(), property: Property::FlipperStrength,
            expected_value: 2200.0, new_value: 2400.0 };
        let p = plan(&path, "source.vpx", &edit)?;
        assert_eq!(p.old_value, 2200.0);
        assert_eq!(p.new_value, 2400.0);
        assert!(!p.apply_enabled);
        let decoded: Plan = serde_json::from_slice(&serde_json::to_vec(&p)?)?;
        assert_eq!(validate_plan(&path, "source.vpx", &decoded)?.plan_id, p.plan_id);
        let mut bad = p.clone();
        bad.new_value = 2500.0;
        assert!(validate_plan(&path, "source.vpx", &bad).is_err());
        edit.expected_name = "RightFlipper".into();
        assert!(plan(&path, "source.vpx", &edit).is_err());
        edit.expected_name = "LeftFlipper".into();
        edit.expected_value = 2100.0;
        assert!(plan(&path, "source.vpx", &edit).is_err());
        edit.expected_value = 2200.0;
        edit.property = Property::BumperForce;
        assert!(plan(&path, "source.vpx", &edit).is_err());
        edit.property = Property::FlipperStrength;
        edit.new_value = -1.0;
        assert!(plan(&path, "source.vpx", &edit).is_err());
        edit.new_value = 2400.0;
        edit.index = 100;
        assert!(plan(&path, "source.vpx", &edit).is_err());
        assert_eq!(change_plan::fingerprint(&path)?, before);
        table.set_script("' changed".into());
        vpx::write(&path, &table)?;
        assert!(validate_plan(&path, "source.vpx", &p).is_err());
        Ok(())
    }

    #[test]
    fn finite_noop_and_bounds() {
        let mut edit = Edit { expected_source_sha256: "0".repeat(64), index: 0,
            expected_name: "Light1".into(), property: Property::LightIntensity,
            expected_value: 1.0, new_value: f32::NAN };
        assert!(validate(&edit).is_err());
        edit.new_value = 1.0;
        assert!(validate(&edit).is_err());
        edit.new_value = 2.0;
        assert!(validate(&edit).is_ok());
    }
}
