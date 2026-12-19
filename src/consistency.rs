//! Source-bound, independently paged static evidence. No runtime claims.
use crate::{
    change_plan::{self, Fingerprint},
    mesh_inspect, references, structured_audit,
};
use anyhow::{Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::Path;
#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Query {
    pub expected_source_sha256: String,
    pub mesh_start: Option<usize>,
    pub geometry_start: Option<usize>,
    pub reference_start: Option<usize>,
    pub finding_start: Option<usize>,
}
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Report {
    pub schema_version: u32,
    pub source: Fingerprint,
    pub mac_verified: bool,
    pub mesh: mesh_inspect::AuditPage,
    pub references: references::UnifiedPage,
    pub findings: structured_audit::AuditPage,
    pub geometry: GeometryPage,
    pub runtime_tested: bool,
    pub policy: String,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct GeometryRow {
    pub index: usize,
    pub name: String,
    pub item_type: String,
    pub points: usize,
    pub diagnostics: Vec<String>,
}
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct GeometryPage {
    pub scanned_slots: usize,
    pub next_index: Option<usize>,
    pub entries: Vec<GeometryRow>,
}
fn geometry_page(path: &Path, start: usize) -> Result<GeometryPage> {
    use vpin::vpx::{self, gameitem::GameItemEnum};
    let count = vpx::open(path)?.read_gamedata()?.gameitems_size as usize;
    if count > 10000 || start > count {
        bail!("Geometry audit cursor outside policy");
    }
    let end = start.saturating_add(8).min(count);
    let mut entries = Vec::new();
    for index in start..end {
        let item = match crate::apply_property::read_item_at(path, index)
            .and_then(|raw| Ok(vpx::gameitem::read(&raw)?))
        {
            Ok(item) => item,
            Err(_) => {
                entries.push(GeometryRow {
                    index,
                    name: String::new(),
                    item_type: "unknown".into(),
                    points: 0,
                    diagnostics: vec!["item_unreadable".into()],
                });
                continue;
            }
        };
        let (points, closed) = match &item {
            GameItemEnum::Wall(v) => (&v.drag_points, true),
            GameItemEnum::Ramp(v) => (&v.drag_points, false),
            GameItemEnum::Rubber(v) => (&v.drag_points, true),
            GameItemEnum::Trigger(v)
                if matches!(v.shape, vpin::vpx::gameitem::trigger::TriggerShape::None)
                    && !v.is_visible =>
            {
                (&v.drag_points, true)
            }
            GameItemEnum::Light(v) if !v.is_backglass && !v.drag_points.is_empty() => {
                (&v.drag_points, true)
            }
            GameItemEnum::Flasher(v)
                if crate::geometry::supported_flasher(v) && !v.drag_points.is_empty() =>
            {
                (&v.drag_points, true)
            }
            _ => continue,
        };
        // Only known polygon/path layouts reach this branch. Empty mandatory
        // wall/ramp/rubber/polygon-trigger points are a policy violation.
        let mut diagnostics = Vec::new();
        if points.iter().any(|p| {
            !p.x.is_finite() || !p.y.is_finite() || !p.z.is_finite() || !p.tex_coord.is_finite()
        }) {
            diagnostics.push("nonfinite_control_point".into());
        }
        if points.len() > 128 {
            diagnostics.push("outside_authoring_point_count_policy".into());
        } else {
            let xy: Vec<_> = points
                .iter()
                .map(|p| crate::geometry::Point { x: p.x, y: p.y })
                .collect();
            if let Err(e) = crate::geometry::validate_points(&xy, closed) {
                diagnostics.push(format!("authoring_policy: {e}"));
            }
        }
        let mut name = item.name().to_owned();
        let mut n = name.len().min(256);
        while !name.is_char_boundary(n) {
            n -= 1;
        }
        name.truncate(n);
        entries.push(GeometryRow {
            index,
            name,
            item_type: item.type_name(),
            points: points.len(),
            diagnostics,
        });
    }
    Ok(GeometryPage {
        scanned_slots: end - start,
        next_index: (end < count).then_some(end),
        entries,
    })
}

pub fn audit(path: &Path, q: &Query) -> Result<Report> {
    let source = change_plan::fingerprint(path)?;
    if source.sha256 != q.expected_source_sha256 {
        bail!("Source revision mismatch");
    }
    let mesh = mesh_inspect::audit(
        path,
        &mesh_inspect::AuditQuery {
            expected_source_sha256: Some(source.sha256.clone()),
            start_index: q.mesh_start,
            limit: Some(4),
        },
    )?;
    let references = references::unified(
        path,
        &references::UnifiedQuery {
            start_index: q.reference_start,
            limit: Some(25),
            ..Default::default()
        },
    )?;
    let findings = structured_audit::audit(
        path,
        &structured_audit::AuditQuery {
            start_index: q.finding_start,
            limit: Some(25),
            ..Default::default()
        },
    )?;
    let geometry = geometry_page(path, q.geometry_start.unwrap_or(0))?;
    let mac_verified = crate::apply_plan::require_mac(path).is_ok();
    if change_plan::fingerprint(path)? != source {
        bail!("Source changed during consistency audit");
    }
    Ok(Report {
        schema_version: 1,
        source,
        mac_verified,
        mesh,
        references,
        findings,
        geometry,
        runtime_tested: false,
        policy:
            "independent_page_cursors_static_stored_and_lexical_evidence_not_runtime_certification"
                .into(),
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_source_required_and_audit_is_read_only() -> Result<()> {
        let d = tempfile::tempdir()?;
        let p = d.path().join("audit.vpx");
        vpin::vpx::new_minimal_vpx(&p)?;
        let source = change_plan::fingerprint(&p)?;
        let mut q = Query {
            expected_source_sha256: source.sha256.clone(),
            ..Default::default()
        };
        let report = audit(&p, &q)?;
        assert_eq!(report.source, source);
        assert!(report.mac_verified);
        assert!(!report.runtime_tested);
        q.expected_source_sha256 = "stale".into();
        assert!(audit(&p, &q).is_err());
        assert_eq!(change_plan::fingerprint(&p)?, source);
        Ok(())
    }
}
