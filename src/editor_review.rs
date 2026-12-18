//! Review editor-save differences against an exact base without applying them.
use anyhow::{Result, bail};
use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, path::Path};

use crate::{
    change_plan::{self, Fingerprint},
    field_diff, named_diff, semantic_diff,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScopeKind {
    Object,
    Image,
    Sound,
    Script,
    Setting,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExpectedChange {
    pub kind: ScopeKind,
    /// Required for object, image, sound, and setting; omitted for script.
    pub name: Option<String>,
    /// Restrict an object scope to selected decoded fields. Other stream changes stay unclassified.
    pub fields: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Query {
    pub start_index: Option<usize>,
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct ClassifiedField {
    pub field: String,
    pub classification: String,
    pub before: Option<serde_json::Value>,
    pub after: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct ClassifiedNamedChange {
    pub kind: named_diff::Kind,
    pub match_name: String,
    pub status: String,
    pub classification: String,
    pub reason: String,
    pub source: named_diff::Row,
    pub field_changes: Vec<ClassifiedField>,
    pub field_changes_truncated: bool,
    pub field_comparison_error: Option<String>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct ClassifiedSettingChange {
    pub field: String,
    pub classification: String,
    pub before: serde_json::Value,
    pub after: serde_json::Value,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct Report {
    pub schema_version: u32,
    pub base: Fingerprint,
    pub edited: Fingerprint,
    pub exact_file_match: bool,
    pub outcome: String,
    pub scope: Vec<ExpectedChange>,
    pub classified_objects: Vec<ClassifiedNamedChange>,
    pub object_changes_total: usize,
    pub object_changes_truncated: bool,
    pub classified_assets: Vec<ClassifiedNamedChange>,
    pub asset_changes_total: usize,
    pub asset_changes_truncated: bool,
    pub script_changed: bool,
    pub script_classification: Option<String>,
    pub setting_changes: Vec<ClassifiedSettingChange>,
    pub raw_stream_changes: Vec<semantic_diff::StreamChange>,
    pub raw_stream_changes_total: usize,
    pub raw_stream_changes_truncated: bool,
    pub unmatched_scope: Vec<ExpectedChange>,
    pub coverage_complete: bool,
    pub limitations: Vec<String>,
}

pub fn review(
    base: &Path,
    edited: &Path,
    scope: &[ExpectedChange],
    query: &Query,
) -> Result<Report> {
    if scope.len() > 100 {
        bail!("scope must contain no more than 100 entries");
    }
    if scope.is_empty() {
        bail!("Provide at least one expected scope entry");
    }
    if serde_json::to_vec(scope)?.len() > 32 * 1024 {
        bail!("Serialized expected scope exceeds the request size limit");
    }
    let limit = query.limit.unwrap_or(50);
    if !(1..=100).contains(&limit) {
        bail!("limit must be 1–100");
    }
    validate_scope(scope)?;
    let start_index = query.start_index.unwrap_or(0);
    let base_fingerprint = change_plan::fingerprint(base)?;
    let edited_fingerprint = change_plan::fingerprint(edited)?;
    let native = semantic_diff::compare(
        base,
        edited,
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
    let object_page = named_diff::compare(base, edited, &[named_diff::Kind::Object], &named_query)?;
    let asset_page = named_diff::compare(
        base,
        edited,
        &[named_diff::Kind::Image, named_diff::Kind::Sound],
        &named_query,
    )?;
    if change_plan::fingerprint(base)? != base_fingerprint
        || change_plan::fingerprint(edited)? != edited_fingerprint
    {
        bail!("Editor-save input changed during review");
    }

    let mut matched_scope = BTreeSet::new();
    let classified_objects =
        classify_named_changes(base, edited, &object_page.rows, scope, &mut matched_scope)?;
    let classified_assets =
        classify_named_changes(base, edited, &asset_page.rows, scope, &mut matched_scope)?;
    let mut setting_changes = Vec::new();
    for change in &native.setting_changes {
        let scope_index = scope.iter().position(|item| {
            item.kind == ScopeKind::Setting
                && item
                    .name
                    .as_deref()
                    .is_some_and(|name| name == change.field)
        });
        if let Some(index) = scope_index {
            matched_scope.insert(index);
        }
        setting_changes.push(ClassifiedSettingChange {
            field: change.field.clone(),
            classification: if scope_index.is_some() {
                "in_scope".into()
            } else {
                "out_of_scope".into()
            },
            before: change.before.clone(),
            after: change.after.clone(),
        });
    }
    let script_classification = native.script.changed.then(|| {
        let expected = scope.iter().position(|item| item.kind == ScopeKind::Script);
        if let Some(index) = expected {
            matched_scope.insert(index);
        }
        if expected.is_some() {
            "in_scope"
        } else {
            "out_of_scope"
        }
        .to_string()
    });
    let unmatched_scope = scope
        .iter()
        .enumerate()
        .filter(|(index, _)| !matched_scope.contains(index))
        .map(|(_, item)| item.clone())
        .collect::<Vec<_>>();
    let mut limitations = vec![
        "Raw stream differences remain visible and may include unmodeled or editor-maintained data.".into(),
        "Script and runtime behavior are not executed or certified.".into(),
        "Named identity comparisons cannot pair duplicate or empty names.".into(),
    ];
    if !unmatched_scope.is_empty() {
        limitations
            .push("Some expected scope entries had no corresponding observed change.".into());
    }
    let pagination_complete = native.next_index.is_none()
        && object_page.next_index.is_none()
        && asset_page.next_index.is_none();
    if !pagination_complete {
        limitations.push("One or more change lists are paginated; inspect the reported cursors before making a complete review decision.".into());
    }
    if native.settings_may_be_truncated {
        limitations.push("Selected table settings may be truncated.".into());
    }
    if classified_objects
        .iter()
        .chain(classified_assets.iter())
        .any(|change| {
            change.field_comparison_error.as_ref().is_some()
                || change.classification == "unclassified"
                || change.field_changes_truncated
        })
    {
        limitations.push("At least one object-level change could not be fully classified against the requested field scope.".into());
    }
    let exact_file_match = base_fingerprint == edited_fingerprint;
    let outcome = if exact_file_match {
        "exact_file_match"
    } else if native.script.changed
        || !native.setting_changes.is_empty()
        || object_page.matching_rows > 0
        || asset_page.matching_rows > 0
    {
        "changes_detected"
    } else {
        "unclassified_changes_detected"
    };
    let coverage_complete = exact_file_match
        && pagination_complete
        && !native.settings_may_be_truncated
        && native.total_changed_streams == 0
        && classified_objects
            .iter()
            .all(|change| change.classification != "unclassified")
        && classified_assets
            .iter()
            .all(|change| change.classification != "unclassified")
        && classified_objects
            .iter()
            .all(|change| !change.field_changes_truncated);
    Ok(Report {
        schema_version: 1,
        base: base_fingerprint,
        edited: edited_fingerprint,
        exact_file_match,
        outcome: outcome.into(),
        scope: scope.to_vec(),
        classified_objects,
        object_changes_total: object_page.matching_rows,
        object_changes_truncated: object_page.next_index.is_some(),
        classified_assets,
        asset_changes_total: asset_page.matching_rows,
        asset_changes_truncated: asset_page.next_index.is_some(),
        script_changed: native.script.changed,
        script_classification,
        setting_changes,
        raw_stream_changes: native.changes,
        raw_stream_changes_total: native.total_changed_streams,
        raw_stream_changes_truncated: native.next_index.is_some(),
        unmatched_scope,
        coverage_complete,
        limitations,
    })
}

fn validate_scope(scope: &[ExpectedChange]) -> Result<()> {
    let mut identities = BTreeSet::new();
    for item in scope {
        let name_required = matches!(
            item.kind,
            ScopeKind::Object | ScopeKind::Image | ScopeKind::Sound | ScopeKind::Setting
        );
        if name_required != item.name.is_some()
            || item.name.as_ref().is_some_and(|name| {
                name.trim().is_empty() || name.len() > 256 || name.chars().any(char::is_control)
            })
        {
            bail!(
                "Scope names are required and bounded for object, asset, and setting entries; script scope has no name"
            );
        }
        if item.fields.is_some() && item.kind != ScopeKind::Object {
            bail!("Only object scope entries may specify fields");
        }
        if let Some(fields) = &item.fields {
            if fields.is_empty()
                || fields.len() > 100
                || fields.iter().any(|field| {
                    field.trim().is_empty()
                        || field.len() > 128
                        || field.chars().any(char::is_control)
                })
            {
                bail!("Object field scopes must contain 1–100 bounded field names");
            }
            if fields
                .iter()
                .map(|field| field.to_ascii_lowercase())
                .collect::<BTreeSet<_>>()
                .len()
                != fields.len()
            {
                bail!("Object field scope contains duplicate field names");
            }
        }
        let identity = format!(
            "{:?}:{}",
            item.kind,
            item.name
                .as_deref()
                .unwrap_or_default()
                .to_ascii_lowercase()
        );
        if !identities.insert(identity) {
            bail!("Expected scope contains duplicate identities");
        }
    }
    Ok(())
}

fn classify_named_changes(
    base: &Path,
    edited: &Path,
    rows: &[named_diff::Row],
    scope: &[ExpectedChange],
    matched_scope: &mut BTreeSet<usize>,
) -> Result<Vec<ClassifiedNamedChange>> {
    let mut changes = Vec::with_capacity(rows.len());
    for row in rows {
        let actual_name = row
            .before
            .as_ref()
            .map(|slot| slot.name.as_str())
            .or_else(|| row.after.as_ref().map(|slot| slot.name.as_str()))
            .unwrap_or(row.match_name.as_str());
        let scope_entry = scope.iter().enumerate().find(|(_, item)| {
            item.name.as_deref().is_some_and(|name| {
                name.eq_ignore_ascii_case(actual_name)
                    && match (row.kind, item.kind) {
                        (named_diff::Kind::Object, ScopeKind::Object)
                        | (named_diff::Kind::Image, ScopeKind::Image)
                        | (named_diff::Kind::Sound, ScopeKind::Sound) => true,
                        _ => false,
                    }
            })
        });
        let mut field_changes = Vec::new();
        let mut field_changes_truncated = false;
        let mut field_comparison_error = None;
        let classification;
        let reason;
        if row.status == "ambiguous" {
            classification = "unclassified";
            reason = "Duplicate or empty identity cannot be paired safely.".into();
        } else if let Some((scope_index, item)) = scope_entry {
            matched_scope.insert(scope_index);
            if let Some(fields) = &item.fields {
                if row.status != "modified" && row.status != "moved_only" {
                    classification = "out_of_scope";
                    reason = "The expected scope names fields, but this change adds or removes the whole object.".into();
                } else {
                    match field_diff::compare(
                        base,
                        edited,
                        actual_name,
                        &field_diff::Query::default(),
                    ) {
                        Ok(comparison) if comparison.selected_fields_compared => {
                            field_changes_truncated = comparison.next_index.is_some();
                            for change in comparison.changes {
                                field_changes.push(ClassifiedField {
                                    classification: if fields
                                        .iter()
                                        .any(|field| field == &change.field)
                                    {
                                        "in_scope".into()
                                    } else {
                                        "out_of_scope".into()
                                    },
                                    field: change.field,
                                    before: change.before,
                                    after: change.after,
                                });
                            }
                            classification = "unclassified";
                            reason = "Selected field changes were classified, but raw bytes outside the selected decoded fields remain unclassified.".into();
                        }
                        Ok(_) => {
                            classification = "unclassified";
                            reason = "The object type or selected decoded properties are unsupported or truncated.".into();
                        }
                        Err(error) => {
                            field_comparison_error = Some(error.to_string());
                            classification = "unclassified";
                            reason = "The expected field scope could not be compared.".into();
                        }
                    }
                }
            } else {
                classification = "in_scope";
                reason = "The caller declared the complete named object or asset in scope.".into();
            }
        } else {
            classification = "out_of_scope";
            reason = "No matching expected object or asset was supplied.".into();
        }
        changes.push(ClassifiedNamedChange {
            kind: row.kind,
            match_name: row.match_name.clone(),
            status: row.status.clone(),
            classification: classification.into(),
            reason,
            source: row.clone(),
            field_changes,
            field_changes_truncated,
            field_comparison_error,
        });
    }
    Ok(changes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use vpin::vpx::gameitem::{GameItemEnum, flipper::Flipper};

    #[test]
    fn editor_review_keeps_expected_and_incidental_changes_visible() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let base = directory.path().join("base.vpx");
        let edited = directory.path().join("edited.vpx");
        vpin::vpx::new_minimal_vpx(&base)?;
        let mut table = vpin::vpx::read(&base)?;
        let mut in_scope = Flipper::default();
        in_scope.name = "ScopedFlipper".into();
        in_scope.strength = 2000.0;
        table.add_game_item(GameItemEnum::Flipper(in_scope.clone()));
        let mut incidental = Flipper::default();
        incidental.name = "IncidentalFlipper".into();
        incidental.strength = 2100.0;
        table.add_game_item(GameItemEnum::Flipper(incidental.clone()));
        vpin::vpx::write(&base, &table)?;

        vpin::vpx::new_minimal_vpx(&edited)?;
        let mut table = vpin::vpx::read(&edited)?;
        in_scope.strength = 2300.0;
        incidental.strength = 2400.0;
        table.add_game_item(GameItemEnum::Flipper(in_scope));
        table.add_game_item(GameItemEnum::Flipper(incidental));
        vpin::vpx::write(&edited, &table)?;
        let scope = vec![ExpectedChange {
            kind: ScopeKind::Object,
            name: Some("ScopedFlipper".into()),
            fields: Some(vec!["physics.strength".into()]),
        }];
        let report = review(&base, &edited, &scope, &Query::default())?;
        assert_eq!(report.outcome, "changes_detected");
        assert!(!report.exact_file_match);
        let scoped = report
            .classified_objects
            .iter()
            .find(|change| change.match_name == "scopedflipper")
            .unwrap();
        assert_eq!(scoped.classification, "unclassified");
        assert!(scoped.field_changes.iter().any(
            |change| change.field == "physics.strength" && change.classification == "in_scope"
        ));
        let incidental = report
            .classified_objects
            .iter()
            .find(|change| change.match_name == "incidentalflipper")
            .unwrap();
        assert_eq!(incidental.classification, "out_of_scope");
        assert!(!report.raw_stream_changes.is_empty());
        Ok(())
    }

    #[test]
    fn scope_rejects_duplicate_and_invalid_entries() {
        let duplicate = vec![
            ExpectedChange {
                kind: ScopeKind::Image,
                name: Some("Playfield".into()),
                fields: None,
            },
            ExpectedChange {
                kind: ScopeKind::Image,
                name: Some("playfield".into()),
                fields: None,
            },
        ];
        assert!(validate_scope(&duplicate).is_err());
        assert!(
            validate_scope(&[ExpectedChange {
                kind: ScopeKind::Script,
                name: Some("script".into()),
                fields: None,
            }])
            .is_err()
        );
    }
}
