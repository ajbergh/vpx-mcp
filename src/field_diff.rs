//! Selected field differences for a uniquely named object, backed by raw
//! stream hashes. Unrepresented or truncated fields never imply equivalence.
use crate::{
    apply_property,
    change_plan::{self, Fingerprint},
    object_properties,
};
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
use vpin::vpx::{self, gameitem::GameItemEnum};

#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Query {
    pub start_index: Option<usize>,
    pub limit: Option<usize>,
}
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct Side {
    pub index: usize,
    pub name: String,
    pub item_type: String,
    pub stream_sha256: String,
    pub stream_bytes: usize,
    pub properties_supported: bool,
    pub properties_truncated: bool,
    pub editor_locked: Option<bool>,
}
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct Change {
    pub index: usize,
    pub field: String,
    pub before: Option<Value>,
    pub after: Option<Value>,
}
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct DomainSummary {
    pub domain: String,
    pub changed_fields: usize,
    pub field_paths: Vec<String>,
    pub field_paths_truncated: bool,
}
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct Comparison {
    pub schema_version: u32,
    pub original: Fingerprint,
    pub modified: Fingerprint,
    pub before: Side,
    pub after: Side,
    pub raw_stream_changed: bool,
    pub same_type: bool,
    pub selected_fields_compared: bool,
    pub total_changed_fields: usize,
    pub domain_summaries: Vec<DomainSummary>,
    pub changes: Vec<Change>,
    pub next_index: Option<usize>,
    pub coverage: String,
}
fn unique<'a>(items: &'a [GameItemEnum], name: &str) -> Result<(usize, &'a GameItemEnum)> {
    let mut found = items
        .iter()
        .enumerate()
        .filter(|(_, i)| i.name().eq_ignore_ascii_case(name));
    let item = found.next().context("Object name not found")?;
    if found.next().is_some() {
        bail!("Object name is ambiguous");
    }
    Ok(item)
}
fn flatten<'a>(prefix: &str, value: &'a Value, out: &mut BTreeMap<String, &'a Value>) {
    // Arrays are compared as complete bounded values, preserving component order.
    if let Value::Object(map) = value {
        for (k, v) in map {
            let path = if prefix.is_empty() {
                k.clone()
            } else {
                format!("{prefix}.{k}")
            };
            flatten(&path, v, out);
        }
    } else {
        out.insert(prefix.into(), value);
    }
}
pub fn compare(original: &Path, modified: &Path, name: &str, q: &Query) -> Result<Comparison> {
    if name.is_empty() || name.len() > 256 || name.contains('\0') {
        bail!("Expected 1–256 UTF-8 bytes of object name");
    }
    let limit = q.limit.unwrap_or(50);
    if !(1..=100).contains(&limit) {
        bail!("limit must be 1–100");
    }
    let start = q.start_index.unwrap_or(0);
    let a = change_plan::fingerprint(original)?;
    let b = change_plan::fingerprint(modified)?;
    let left = vpx::open(original)?.read_gameitems()?;
    let right = vpx::open(modified)?.read_gameitems()?;
    let (li, l) = unique(&left, name)?;
    let (ri, r) = unique(&right, name)?;
    let lp = object_properties::properties(li, l);
    let rp = object_properties::properties(ri, r);
    let raw_left = apply_property::read_item_at(original, li)?;
    let raw_right = apply_property::read_item_at(modified, ri)?;
    let same_type = lp.item_type == rp.item_type;
    let selected_fields_compared = same_type && lp.properties_supported && rp.properties_supported;
    let mut left_fields = BTreeMap::new();
    let mut right_fields = BTreeMap::new();
    if selected_fields_compared {
        flatten("", &lp.properties, &mut left_fields);
        flatten("", &rp.properties, &mut right_fields);
    }
    let keys: BTreeSet<_> = left_fields.keys().chain(right_fields.keys()).collect();
    let mut total = 0;
    let mut next_index = None;
    let mut changes = Vec::new();
    let mut domains: BTreeMap<String, DomainSummary> = BTreeMap::new();
    for key in keys {
        let before = left_fields.get(key).copied();
        let after = right_fields.get(key).copied();
        if before == after {
            continue;
        }
        let domain = key.split('.').next().unwrap_or("unclassified");
        let summary = domains
            .entry(domain.to_owned())
            .or_insert_with(|| DomainSummary {
                domain: domain.to_owned(),
                changed_fields: 0,
                field_paths: Vec::new(),
                field_paths_truncated: false,
            });
        summary.changed_fields += 1;
        if summary.field_paths.len() < 64 {
            summary.field_paths.push(key.clone());
        } else {
            summary.field_paths_truncated = true;
        }
        let index = total;
        total += 1;
        if index < start {
            continue;
        }
        if changes.len() >= limit {
            if next_index.is_none() {
                next_index = Some(index);
            }
            continue;
        }
        changes.push(Change {
            index,
            field: key.clone(),
            before: before.cloned(),
            after: after.cloned(),
        });
    }
    let before = Side {
        index: li,
        name: lp.name,
        item_type: lp.item_type,
        stream_sha256: change_plan::sha(&raw_left),
        stream_bytes: raw_left.len(),
        properties_supported: lp.properties_supported,
        properties_truncated: lp.truncated,
        editor_locked: l.is_locked(),
    };
    let after = Side {
        index: ri,
        name: rp.name,
        item_type: rp.item_type,
        stream_sha256: change_plan::sha(&raw_right),
        stream_bytes: raw_right.len(),
        properties_supported: rp.properties_supported,
        properties_truncated: rp.truncated,
        editor_locked: r.is_locked(),
    };
    let raw_stream_changed = before.stream_sha256 != after.stream_sha256;
    if change_plan::fingerprint(original)? != a || change_plan::fingerprint(modified)? != b {
        bail!("Input changed during comparison");
    }
    Ok(Comparison{schema_version:1,original:a,modified:b,before,after,raw_stream_changed,same_type,
        selected_fields_compared,total_changed_fields:total,domain_summaries:domains.into_values().collect(),changes,next_index,
        coverage:"selected_decoded_properties_only; null may mean absent or nonfinite; raw hash covers omitted fields".into()})
}

#[cfg(test)]
mod tests {
    use super::*;
    use vpin::vpx::gameitem::{flipper::Flipper, light::Light};
    #[test]
    fn selected_physics_and_geometry_changes_paginate() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let a = dir.path().join("a.vpx");
        let b = dir.path().join("b.vpx");
        vpx::new_minimal_vpx(&a)?;
        vpx::new_minimal_vpx(&b)?;
        let mut left = vpx::read(&a)?;
        let mut right = vpx::read(&b)?;
        let mut f = Flipper::default();
        f.name = "Left".into();
        f.strength = 2200.0;
        f.height = 50.0;
        left.add_game_item(GameItemEnum::Flipper(f.clone()));
        f.strength = 2400.0;
        f.height = 60.0;
        right.add_game_item(GameItemEnum::Flipper(f.clone()));
        vpx::write(&a, &left)?;
        vpx::write(&b, &right)?;
        let p = compare(
            &a,
            &b,
            "left",
            &Query {
                limit: Some(1),
                ..Default::default()
            },
        )?;
        assert!(p.raw_stream_changed && p.selected_fields_compared);
        assert_eq!(p.total_changed_fields, 2);
        assert_eq!(p.domain_summaries.len(), 2);
        assert_eq!(p.domain_summaries[0].domain, "geometry");
        assert_eq!(p.domain_summaries[0].changed_fields, 1);
        assert_eq!(p.domain_summaries[1].domain, "physics");
        assert_eq!(p.domain_summaries[1].changed_fields, 1);
        assert_eq!(p.changes[0].field, "geometry.height");
        assert_eq!(p.next_index, Some(1));
        let p = compare(
            &a,
            &b,
            "LEFT",
            &Query {
                start_index: Some(1),
                limit: Some(1),
            },
        )?;
        assert_eq!(p.changes[0].field, "physics.strength");
        assert!(p.next_index.is_none());
        right.add_game_item(GameItemEnum::Flipper(f));
        vpx::write(&b, &right)?;
        assert!(compare(&a, &b, "Left", &Query::default()).is_err());
        Ok(())
    }

    #[test]
    fn selected_lighting_fields_report_intensity_and_color_without_runtime_claims() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let a = dir.path().join("a.vpx");
        let b = dir.path().join("b.vpx");
        vpx::new_minimal_vpx(&a)?;
        vpx::new_minimal_vpx(&b)?;
        let mut left = vpx::read(&a)?;
        let mut right = vpx::read(&b)?;
        let mut left_light = Light::default();
        left_light.name = "GI".into();
        left_light.drag_points.clear();
        let mut right_light = Light::default();
        right_light.name = "GI".into();
        right_light.drag_points.clear();
        right_light.intensity += 1.0;
        right_light.color.r = left_light.color.r.wrapping_add(1);
        left.add_game_item(GameItemEnum::Light(left_light));
        right.add_game_item(GameItemEnum::Light(right_light));
        vpx::write(&a, &left)?;
        vpx::write(&b, &right)?;
        let comparison = compare(&a, &b, "GI", &Query::default())?;
        assert!(comparison.raw_stream_changed && comparison.selected_fields_compared);
        assert!(
            comparison
                .changes
                .iter()
                .any(|change| change.field == "rendering.intensity")
        );
        assert!(
            comparison
                .changes
                .iter()
                .any(|change| change.field == "rendering.color_rgb")
        );
        assert!(!comparison.coverage.contains("runtime"));
        Ok(())
    }
}
