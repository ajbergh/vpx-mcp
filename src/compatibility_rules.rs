#[cfg(test)]
use crate::script_sources::Profile;
use crate::{change_plan::sha, script_sources::Platform};
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

const BUNDLED_RULES: &str = include_str!("../data/compatibility-rules-v2.json");
const KNOWN_PREREQUISITES: &[&str] = &[
    "vpx_get_control_points",
    "vpx_search_script",
    "vpx_sound_catalog",
];
const REGISTERED_DETECTOR_IDS: &[&str] = &[];

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleCatalog {
    schema_version: u32,
    detector_ids: Vec<String>,
    rules: Vec<CompatibilityRule>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CompatibilityRule {
    id: String,
    title: String,
    summary: String,
    applicability: Vec<ApplicabilityRange>,
    confidence: Confidence,
    detector_ids: Vec<String>,
    prerequisites: Vec<String>,
    sources: Vec<ReviewedSource>,
    build_evidence: Vec<BuildEvidence>,
    manual_playtest: ManualPlaytest,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ApplicabilityRange {
    min_build: u32,
    max_build: Option<u32>,
    platform: Platform,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Confidence {
    Low,
    Medium,
    High,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ReviewedSource {
    url: String,
    reviewed_revision: String,
    reviewed_at: String,
    claim: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BuildEvidence {
    player_build: u32,
    platform: Platform,
    outcome: BuildEvidenceOutcome,
    source_revisions: Vec<String>,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum BuildEvidenceOutcome {
    ReportedAffected,
    ReportedUnaffected,
    SourceReviewedFixPresent,
    IssueOpenChangePresent,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlayerTarget {
    pub profile_id: String,
    pub player_build: u32,
    pub platform: Platform,
}

#[derive(Debug, Clone, Copy, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum TargetStatus {
    ReportedAffected,
    ReportedUnaffected,
    SourceReviewedFixPresent,
    IssueOpenChangePresent,
    Unknown,
    Disabled,
}

#[derive(Debug, Clone, Copy, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum ApplicabilityStatus {
    WithinReviewedRange,
    OutsideReviewedRange,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RuleAssessment {
    rule_id: String,
    title: String,
    summary: String,
    status: TargetStatus,
    applicability: ApplicabilityStatus,
    build_evidence: Option<BuildEvidenceOutcome>,
    evidence_source_revisions: Vec<String>,
    confidence: Confidence,
    detector_ids: Vec<String>,
    prerequisites: Vec<String>,
    sources: Vec<ReviewedSource>,
    manual_playtest: ManualPlaytest,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ProfileAssessment {
    profile_id: String,
    player_build: u32,
    platform: Platform,
    rules: Vec<RuleAssessment>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CompatibilityReport {
    schema_version: u32,
    catalog_schema_version: u32,
    catalog_sha256: String,
    profiles: Vec<ProfileAssessment>,
    detectors_executed: bool,
    runtime_tested: bool,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ManualPlaytest {
    setup: String,
    action: String,
    expected: String,
    safety: String,
}

impl RuleCatalog {
    fn parse(json: &str) -> Result<Self> {
        let catalog: Self =
            serde_json::from_str(json).context("invalid compatibility rules JSON")?;
        catalog.validate()?;
        Ok(catalog)
    }

    fn validate(&self) -> Result<()> {
        if self.schema_version != 2 {
            bail!(
                "unsupported compatibility rules schema version {}",
                self.schema_version
            );
        }

        let mut detector_ids = HashSet::new();
        for id in &self.detector_ids {
            if !is_stable_id(id) || !detector_ids.insert(id) {
                bail!("invalid or duplicate detector ID '{id}'");
            }
            if !REGISTERED_DETECTOR_IDS.contains(&id.as_str()) {
                bail!("detector ID '{id}' is not registered in this build");
            }
        }

        if self.rules.is_empty() {
            bail!("compatibility rules catalog must contain at least one rule");
        }
        let mut rule_ids = HashSet::new();
        for rule in &self.rules {
            if !is_stable_id(&rule.id) || !rule_ids.insert(&rule.id) {
                bail!("invalid or duplicate rule ID '{}'", rule.id);
            }
            require_text(&rule.title, "title", &rule.id)?;
            require_text(&rule.summary, "summary", &rule.id)?;
            if rule.applicability.is_empty() {
                bail!("rule '{}' has no explicit player applicability", rule.id);
            }
            let mut targets = Vec::new();
            for target in &rule.applicability {
                if target.min_build == 0
                    || target
                        .max_build
                        .is_some_and(|max_build| target.min_build > max_build)
                {
                    bail!("rule '{}' has an invalid player build range", rule.id);
                }
                let signature = (target.min_build, target.max_build, target.platform);
                if targets.contains(&signature) {
                    bail!("rule '{}' repeats a player applicability target", rule.id);
                }
                targets.push(signature);
            }

            let mut rule_detectors = HashSet::new();
            for id in &rule.detector_ids {
                if !detector_ids.contains(id) {
                    bail!("rule '{}' references unknown detector ID '{id}'", rule.id);
                }
                if !rule_detectors.insert(id) {
                    bail!("rule '{}' repeats detector ID '{id}'", rule.id);
                }
            }

            let mut prerequisites = HashSet::new();
            for prerequisite in &rule.prerequisites {
                if !KNOWN_PREREQUISITES.contains(&prerequisite.as_str()) {
                    bail!(
                        "rule '{}' references unknown prerequisite '{prerequisite}'",
                        rule.id
                    );
                }
                if !prerequisites.insert(prerequisite) {
                    bail!("rule '{}' repeats prerequisite '{prerequisite}'", rule.id);
                }
            }

            if rule.sources.is_empty() {
                bail!("rule '{}' has no reviewed upstream source", rule.id);
            }
            for source in &rule.sources {
                if !source.url.starts_with("https://")
                    || source.reviewed_revision.trim().is_empty()
                    || !is_date(&source.reviewed_at)
                    || source.claim.trim().is_empty()
                {
                    bail!("rule '{}' has an incomplete reviewed source", rule.id);
                }
            }
            let mut builds = Vec::new();
            for evidence in &rule.build_evidence {
                if evidence.player_build == 0
                    || evidence.source_revisions.is_empty()
                    || builds.contains(&(evidence.player_build, evidence.platform))
                {
                    bail!("rule '{}' has invalid or duplicate build evidence", rule.id);
                }
                builds.push((evidence.player_build, evidence.platform));
                let mut revisions = HashSet::new();
                for revision in &evidence.source_revisions {
                    if !revisions.insert(revision)
                        || !rule
                            .sources
                            .iter()
                            .any(|source| source.reviewed_revision == *revision)
                    {
                        bail!(
                            "rule '{}' build evidence references an unknown or duplicate source revision",
                            rule.id
                        );
                    }
                }
            }
            for (field, value) in [
                ("playtest setup", &rule.manual_playtest.setup),
                ("playtest action", &rule.manual_playtest.action),
                ("playtest expected result", &rule.manual_playtest.expected),
                ("playtest safety", &rule.manual_playtest.safety),
            ] {
                require_text(value, field, &rule.id)?;
            }
        }
        Ok(())
    }

    pub fn evaluate(
        &self,
        profiles: Vec<PlayerTarget>,
        disabled_rule_ids: &[String],
    ) -> Result<CompatibilityReport> {
        if profiles.is_empty() || profiles.len() > 8 {
            bail!("provide between 1 and 8 explicit player profiles");
        }

        let mut profile_ids = HashSet::new();
        for profile in &profiles {
            if profile.profile_id.trim().is_empty()
                || profile.profile_id.len() > 64
                || profile.player_build == 0
                || !profile_ids.insert(profile.profile_id.as_str())
            {
                bail!("player profiles require unique non-empty IDs and positive build numbers");
            }
        }

        let known_rules: HashSet<_> = self.rules.iter().map(|rule| rule.id.as_str()).collect();
        let mut disabled = HashSet::new();
        for id in disabled_rule_ids {
            if !disabled.insert(id.as_str()) {
                bail!("duplicate disabled compatibility rule ID '{id}'");
            }
            if !known_rules.contains(id.as_str()) {
                bail!("unknown disabled compatibility rule ID '{id}'");
            }
        }

        let assessments = profiles
            .into_iter()
            .map(|profile| {
                let rules = self
                    .rules
                    .iter()
                    .map(|rule| {
                        let evidence = rule.build_evidence.iter().find(|evidence| {
                            evidence.player_build == profile.player_build
                                && evidence.platform == profile.platform
                        });
                        let within_range = rule
                            .applicability
                            .iter()
                            .any(|target| target.matches_target(&profile));
                        let status = if disabled.contains(rule.id.as_str()) {
                            TargetStatus::Disabled
                        } else {
                            match evidence.map(|evidence| evidence.outcome) {
                                Some(BuildEvidenceOutcome::ReportedAffected) => {
                                    TargetStatus::ReportedAffected
                                }
                                Some(BuildEvidenceOutcome::ReportedUnaffected) => {
                                    TargetStatus::ReportedUnaffected
                                }
                                Some(BuildEvidenceOutcome::SourceReviewedFixPresent) => {
                                    TargetStatus::SourceReviewedFixPresent
                                }
                                Some(BuildEvidenceOutcome::IssueOpenChangePresent) => {
                                    TargetStatus::IssueOpenChangePresent
                                }
                                None => TargetStatus::Unknown,
                            }
                        };

                        RuleAssessment {
                            rule_id: rule.id.clone(),
                            title: rule.title.clone(),
                            summary: rule.summary.clone(),
                            status,
                            applicability: if within_range {
                                ApplicabilityStatus::WithinReviewedRange
                            } else {
                                ApplicabilityStatus::OutsideReviewedRange
                            },
                            build_evidence: evidence.map(|evidence| evidence.outcome),
                            evidence_source_revisions: evidence
                                .map(|evidence| evidence.source_revisions.clone())
                                .unwrap_or_default(),
                            confidence: rule.confidence,
                            detector_ids: rule.detector_ids.clone(),
                            prerequisites: rule.prerequisites.clone(),
                            sources: rule
                                .sources
                                .iter()
                                .map(|source| ReviewedSource {
                                    url: source.url.clone(),
                                    reviewed_revision: source.reviewed_revision.clone(),
                                    reviewed_at: source.reviewed_at.clone(),
                                    claim: source.claim.clone(),
                                })
                                .collect(),
                            manual_playtest: ManualPlaytest {
                                setup: rule.manual_playtest.setup.clone(),
                                action: rule.manual_playtest.action.clone(),
                                expected: rule.manual_playtest.expected.clone(),
                                safety: rule.manual_playtest.safety.clone(),
                            },
                        }
                    })
                    .collect();
                ProfileAssessment {
                    profile_id: profile.profile_id,
                    player_build: profile.player_build,
                    platform: profile.platform,
                    rules,
                }
            })
            .collect();

        Ok(CompatibilityReport {
            schema_version: 1,
            catalog_schema_version: self.schema_version,
            catalog_sha256: sha(BUNDLED_RULES.as_bytes()),
            profiles: assessments,
            detectors_executed: false,
            runtime_tested: false,
        })
    }
}

impl ApplicabilityRange {
    #[cfg(test)]
    fn matches(&self, profile: &Profile) -> bool {
        self.platform == profile.platform
            && profile.player_build >= self.min_build
            && self
                .max_build
                .is_none_or(|max_build| profile.player_build <= max_build)
    }

    fn matches_target(&self, profile: &PlayerTarget) -> bool {
        self.platform == profile.platform
            && profile.player_build >= self.min_build
            && self
                .max_build
                .is_none_or(|max_build| profile.player_build <= max_build)
    }
}

fn is_stable_id(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && value
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_lowercase())
}

fn is_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| matches!(index, 4 | 7) || byte.is_ascii_digit())
}

fn require_text(value: &str, field: &str, rule_id: &str) -> Result<()> {
    if value.trim().is_empty() {
        bail!("rule '{rule_id}' has an empty {field}");
    }
    Ok(())
}

pub fn validate_bundled() -> Result<()> {
    RuleCatalog::parse(BUNDLED_RULES).context("bundled compatibility rules failed validation")?;
    Ok(())
}

pub fn compare_profiles(
    profiles: Vec<PlayerTarget>,
    disabled_rule_ids: &[String],
) -> Result<CompatibilityReport> {
    RuleCatalog::parse(BUNDLED_RULES)
        .context("bundled compatibility rules failed validation")?
        .evaluate(profiles, disabled_rule_ids)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn bundled_value() -> Value {
        serde_json::from_str(BUNDLED_RULES).expect("bundled rules are JSON")
    }

    fn validate_value(value: Value) -> Result<RuleCatalog> {
        let json = serde_json::to_string(&value)?;
        RuleCatalog::parse(&json)
    }

    #[test]
    fn bundled_rules_are_valid_and_match_only_the_explicit_player_profile() -> Result<()> {
        let catalog = RuleCatalog::parse(BUNDLED_RULES)?;
        assert_eq!(catalog.schema_version, 2);
        assert_eq!(catalog.rules.len(), 2);

        let audio_rule = catalog
            .rules
            .iter()
            .find(|rule| rule.id == "vpx-4687-wav-retrigger")
            .expect("audio rule");
        let vpx_10_8 = Profile {
            id: "historical-10.8".into(),
            player_build: 2051,
            platform: Platform::Windows,
            application_root: None,
            preferences_root: None,
        };
        let vpx_10_9_beta_2 = Profile {
            id: "historical-10.9-beta-2".into(),
            player_build: 7328,
            platform: Platform::Windows,
            application_root: None,
            preferences_root: None,
        };
        assert!(
            !audio_rule
                .applicability
                .iter()
                .any(|target| target.matches(&vpx_10_8))
        );
        assert!(
            !audio_rule
                .applicability
                .iter()
                .any(|target| target.matches(&vpx_10_9_beta_2))
        );

        let wall_rule = catalog
            .rules
            .iter()
            .find(|rule| rule.id == "vpx-4634-wall-self-intersection")
            .expect("wall rule");
        assert!(
            wall_rule
                .applicability
                .iter()
                .any(|target| target.matches(&vpx_10_9_beta_2))
        );
        assert!(
            !wall_rule
                .applicability
                .iter()
                .any(|target| target.matches(&vpx_10_8))
        );
        Ok(())
    }

    #[test]
    fn build_comparison_preserves_reported_and_source_reviewed_boundaries() -> Result<()> {
        let report = compare_profiles(
            vec![
                PlayerTarget {
                    profile_id: "vpx-10-8-2051".into(),
                    player_build: 2051,
                    platform: Platform::Windows,
                },
                PlayerTarget {
                    profile_id: "vpx-10-9-beta-2-7328".into(),
                    player_build: 7328,
                    platform: Platform::Windows,
                },
                PlayerTarget {
                    profile_id: "later-build".into(),
                    player_build: 9000,
                    platform: Platform::Windows,
                },
                PlayerTarget {
                    profile_id: "unreviewed-platform".into(),
                    player_build: 7328,
                    platform: Platform::Linux,
                },
                PlayerTarget {
                    profile_id: "issue-reported-affected-5436".into(),
                    player_build: 5436,
                    platform: Platform::Windows,
                },
                PlayerTarget {
                    profile_id: "issue-reported-affected-7267".into(),
                    player_build: 7267,
                    platform: Platform::Windows,
                },
            ],
            &[],
        )?;

        assert_eq!(report.profiles.len(), 6);
        assert_eq!(report.catalog_sha256.len(), 64);
        assert!(!report.detectors_executed);
        assert!(!report.runtime_tested);
        fn wav_rule(profile: &ProfileAssessment) -> &RuleAssessment {
            profile
                .rules
                .iter()
                .find(|rule| rule.rule_id == "vpx-4687-wav-retrigger")
                .expect("WAV rule is present for every explicit profile")
        }
        assert_eq!(
            wav_rule(&report.profiles[0]).status,
            TargetStatus::ReportedUnaffected
        );
        assert_eq!(
            wav_rule(&report.profiles[1]).status,
            TargetStatus::SourceReviewedFixPresent
        );
        assert_eq!(
            wav_rule(&report.profiles[1]).evidence_source_revisions,
            [
                "d87989c88cbd481d83450bf5912237a5a3ea85db",
                "01908a0fbcfed59c40bb37f69bade2c36c857fe0"
            ]
        );
        assert_eq!(wav_rule(&report.profiles[2]).status, TargetStatus::Unknown);
        assert_eq!(
            wav_rule(&report.profiles[2]).applicability,
            ApplicabilityStatus::OutsideReviewedRange
        );
        assert_eq!(wav_rule(&report.profiles[3]).status, TargetStatus::Unknown);
        assert_eq!(
            wav_rule(&report.profiles[4]).status,
            TargetStatus::ReportedAffected
        );
        assert_eq!(
            wav_rule(&report.profiles[5]).status,
            TargetStatus::ReportedAffected
        );
        assert_eq!(
            report.profiles[1].rules[0].status,
            TargetStatus::IssueOpenChangePresent
        );
        Ok(())
    }

    #[test]
    fn disabled_rules_remain_explicit_and_unknown_ids_fail() -> Result<()> {
        let disabled = vec!["vpx-4687-wav-retrigger".to_owned()];
        let report = compare_profiles(
            vec![PlayerTarget {
                profile_id: "affected-point".into(),
                player_build: 5436,
                platform: Platform::Windows,
            }],
            &disabled,
        )?;
        let audio_rule = report.profiles[0]
            .rules
            .iter()
            .find(|rule| rule.rule_id == "vpx-4687-wav-retrigger")
            .expect("WAV rule");
        assert_eq!(audio_rule.status, TargetStatus::Disabled);
        assert_eq!(
            audio_rule.build_evidence,
            Some(BuildEvidenceOutcome::ReportedAffected)
        );
        assert!(
            compare_profiles(
                vec![PlayerTarget {
                    profile_id: "affected-point".into(),
                    player_build: 5436,
                    platform: Platform::Windows,
                }],
                &["unknown-rule".to_owned()],
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn profile_inputs_must_be_explicit_and_unique() {
        assert!(
            compare_profiles(Vec::new(), &[]).is_err(),
            "an empty profile list is ambiguous"
        );
        assert!(
            compare_profiles(
                vec![
                    PlayerTarget {
                        profile_id: "same".into(),
                        player_build: 2051,
                        platform: Platform::Windows,
                    },
                    PlayerTarget {
                        profile_id: "same".into(),
                        player_build: 7328,
                        platform: Platform::Windows,
                    },
                ],
                &[],
            )
            .is_err()
        );
    }

    #[test]
    fn duplicate_rule_ids_are_rejected() {
        let mut value = bundled_value();
        let duplicate = value["rules"][0].clone();
        value["rules"]
            .as_array_mut()
            .expect("rules array")
            .push(duplicate);
        assert!(validate_value(value).is_err());
    }

    #[test]
    fn unknown_detector_ids_are_rejected() {
        let mut value = bundled_value();
        value["detector_ids"] = serde_json::json!(["not-registered"]);
        value["rules"][0]["detector_ids"] = serde_json::json!(["not-registered"]);
        assert!(validate_value(value).is_err());
    }

    #[test]
    fn invalid_player_build_ranges_are_rejected() {
        let mut value = bundled_value();
        value["rules"][0]["applicability"][0]["min_build"] = serde_json::json!(9000);
        value["rules"][0]["applicability"][0]["max_build"] = serde_json::json!(8000);
        assert!(validate_value(value).is_err());
    }

    #[test]
    fn build_evidence_must_reference_catalogued_sources_and_unique_targets() {
        let mut unknown_source = bundled_value();
        unknown_source["rules"][0]["build_evidence"][0]["source_revisions"] =
            serde_json::json!(["not-reviewed"]);
        assert!(validate_value(unknown_source).is_err());

        let mut duplicate_target = bundled_value();
        let duplicate = duplicate_target["rules"][1]["build_evidence"][0].clone();
        duplicate_target["rules"][1]["build_evidence"]
            .as_array_mut()
            .expect("build evidence")
            .push(duplicate);
        assert!(validate_value(duplicate_target).is_err());
    }
}
