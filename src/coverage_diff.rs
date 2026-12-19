//! Aggregate the current exact, identity-based and selected-field comparisons.
use anyhow::{Result, bail};
use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::Path;

use crate::{
    change_plan::{self, Fingerprint},
    field_diff, named_diff, semantic_diff,
};

#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Query {
    pub start_index: Option<usize>,
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct CoverageArea {
    pub area: String,
    pub complete: bool,
    pub findings: usize,
    pub note: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct Report {
    pub schema_version: u32,
    pub original: Fingerprint,
    pub modified: Fingerprint,
    pub start_index: usize,
    pub limit: usize,
    pub exact_file_match: bool,
    pub outcome: String,
    pub native_streams: semantic_diff::Comparison,
    pub named_objects: named_diff::Page,
    pub named_assets: named_diff::Page,
    pub selected_object_fields: Option<field_diff::Comparison>,
    pub covered_areas: Vec<CoverageArea>,
    pub uncovered_areas: Vec<String>,
}

pub fn compare(
    original: &Path,
    modified: &Path,
    object_name: Option<&str>,
    query: &Query,
) -> Result<Report> {
    let limit = query.limit.unwrap_or(50);
    if !(1..=100).contains(&limit) {
        bail!("limit must be 1–100");
    }
    let start_index = query.start_index.unwrap_or(0);
    let original_fingerprint = change_plan::fingerprint(original)?;
    let modified_fingerprint = change_plan::fingerprint(modified)?;
    let native_streams = semantic_diff::compare(
        original,
        modified,
        &semantic_diff::Query {
            start_index: Some(start_index),
            limit: Some(limit),
        },
    )?;
    let named_query = named_diff::Query {
        start_index: Some(start_index),
        limit: Some(limit),
        include_unchanged: Some(false),
    };
    let named_objects = named_diff::compare(
        original,
        modified,
        &[named_diff::Kind::Object],
        &named_query,
    )?;
    let named_assets = named_diff::compare(
        original,
        modified,
        &[named_diff::Kind::Image, named_diff::Kind::Sound],
        &named_query,
    )?;
    let selected_object_fields = object_name
        .map(|name| {
            field_diff::compare(
                original,
                modified,
                name,
                &field_diff::Query {
                    start_index: Some(start_index),
                    limit: Some(limit),
                },
            )
        })
        .transpose()?;
    if change_plan::fingerprint(original)? != original_fingerprint
        || change_plan::fingerprint(modified)? != modified_fingerprint
    {
        bail!("Input changed during aggregate comparison");
    }
    let exact_file_match = original_fingerprint == modified_fingerprint;
    let page_complete = start_index == 0;
    let mut covered_areas = vec![
        CoverageArea {
            area: "native_stream_bytes".into(),
            complete: page_complete && native_streams.next_index.is_none(),
            findings: native_streams.total_changed_streams,
            note: "Exact non-MAC stream hashes; details may be paginated. Stream changes do not identify semantic meaning.".into(),
        },
        CoverageArea {
            area: "named_objects".into(),
            complete: page_complete
                && named_objects.next_index.is_none()
                && named_objects.counts.ambiguous == 0,
            findings: named_objects.matching_rows,
            note: format!(
                "Unique case-insensitive names; {} duplicate/empty identities are ambiguous.",
                named_objects.counts.ambiguous
            ),
        },
        CoverageArea {
            area: "named_images_and_sounds".into(),
            complete: page_complete
                && named_assets.next_index.is_none()
                && named_assets.counts.ambiguous == 0,
            findings: named_assets.matching_rows,
            note: format!(
                "Unique case-insensitive names; {} duplicate/empty identities are ambiguous.",
                named_assets.counts.ambiguous
            ),
        },
    ];
    let mut uncovered_areas = vec![
        "Semantics of unmodeled or unsupported native records".into(),
        "Dynamic script behavior and runtime/gameplay equivalence".into(),
        "Fields not decoded by the selected object-property comparison".into(),
    ];
    if start_index > 0
        || native_streams.next_index.is_some()
        || named_objects.next_index.is_some()
        || named_assets.next_index.is_some()
        || selected_object_fields
            .as_ref()
            .is_some_and(|fields| fields.next_index.is_some())
    {
        uncovered_areas
            .push("One or more detail lists are paginated or begin after the first page".into());
    }
    if let Some(fields) = &selected_object_fields {
        covered_areas.push(CoverageArea {
            area: "selected_object_fields".into(),
            complete: fields.selected_fields_compared
                && page_complete
                && !fields.before.properties_truncated
                && !fields.after.properties_truncated
                && fields.next_index.is_none(),
            findings: fields.total_changed_fields,
            note: fields.coverage.clone(),
        });
    } else {
        covered_areas.push(CoverageArea {
            area: "selected_object_fields".into(),
            complete: false,
            findings: 0,
            note: "Not requested; provide object_name to compare selected decoded fields for one unique object.".into(),
        });
    }
    if native_streams.settings_may_be_truncated {
        uncovered_areas.push("One or more selected stored table settings may be truncated".into());
    }
    let outcome = if exact_file_match {
        "exact_file_match"
    } else if native_streams.total_changed_streams
        + named_objects.matching_rows
        + named_assets.matching_rows
        + selected_object_fields
            .as_ref()
            .map_or(0, |fields| fields.total_changed_fields)
        > 0
    {
        "differences_detected"
    } else {
        "differences_not_fully_explained"
    };
    Ok(Report {
        schema_version: 1,
        original: original_fingerprint,
        modified: modified_fingerprint,
        start_index,
        limit,
        exact_file_match,
        outcome: outcome.into(),
        native_streams,
        named_objects,
        named_assets,
        selected_object_fields,
        covered_areas,
        uncovered_areas,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use vpin::vpx::{gameitem::GameItemEnum, gameitem::flipper::Flipper};

    #[test]
    fn aggregate_report_exposes_differences_and_incomplete_scope() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let original = directory.path().join("original.vpx");
        let modified = directory.path().join("modified.vpx");
        vpin::vpx::new_minimal_vpx(&original)?;
        vpin::vpx::new_minimal_vpx(&modified)?;

        let mut left = vpin::vpx::read(&original)?;
        let mut right = vpin::vpx::read(&modified)?;
        let mut flipper = Flipper::default();
        flipper.name = "Left".into();
        flipper.strength = 2000.0;
        left.add_game_item(GameItemEnum::Flipper(flipper.clone()));
        flipper.strength = 2300.0;
        right.add_game_item(GameItemEnum::Flipper(flipper));
        vpin::vpx::write(&original, &left)?;
        vpin::vpx::write(&modified, &right)?;

        let report = compare(&original, &modified, Some("Left"), &Query::default())?;
        assert!(!report.exact_file_match);
        assert_eq!(report.outcome, "differences_detected");
        assert!(report.native_streams.total_changed_streams > 0);
        assert_eq!(report.named_objects.counts.modified, 1);
        let fields = report.selected_object_fields.as_ref().unwrap();
        assert!(fields.selected_fields_compared);
        assert!(fields.total_changed_fields > 0);
        assert!(!report.uncovered_areas.is_empty());
        Ok(())
    }

    #[test]
    fn exact_bytes_are_reported_as_exact_without_claiming_universal_coverage() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let table = directory.path().join("same.vpx");
        vpin::vpx::new_minimal_vpx(&table)?;
        let report = compare(&table, &table, None, &Query::default())?;
        assert!(report.exact_file_match);
        assert_eq!(report.outcome, "exact_file_match");
        assert!(
            report
                .uncovered_areas
                .iter()
                .any(|area| area.contains("Dynamic script behavior"))
        );
        Ok(())
    }

    #[test]
    fn later_detail_pages_are_not_reported_as_complete_coverage() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let table = directory.path().join("same.vpx");
        vpin::vpx::new_minimal_vpx(&table)?;
        let report = compare(
            &table,
            &table,
            None,
            &Query {
                start_index: Some(1),
                limit: Some(50),
            },
        )?;

        assert_eq!(report.start_index, 1);
        assert!(report.covered_areas.iter().all(|area| !area.complete));
        assert!(
            report
                .uncovered_areas
                .iter()
                .any(|area| area.contains("paginated"))
        );
        Ok(())
    }
}
