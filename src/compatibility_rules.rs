use crate::script_sources::Platform;
#[cfg(test)]
use crate::script_sources::Profile;
use anyhow::{Context, Result, bail};
use serde::Deserialize;
use std::collections::HashSet;

const BUNDLED_RULES: &str = include_str!("../data/compatibility-rules-v1.json");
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
    applicability: Vec<PlayerTarget>,
    confidence: Confidence,
    detector_ids: Vec<String>,
    prerequisites: Vec<String>,
    sources: Vec<ReviewedSource>,
    manual_playtest: ManualPlaytest,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PlayerTarget {
    min_build: u32,
    max_build: Option<u32>,
    platform: Platform,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Confidence {
    Low,
    Medium,
    High,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReviewedSource {
    url: String,
    reviewed_revision: String,
    reviewed_at: String,
    claim: String,
}

#[derive(Debug, Deserialize)]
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
        if self.schema_version != 1 {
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
            let _ = &rule.confidence;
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
}

impl PlayerTarget {
    #[cfg(test)]
    fn matches(&self, profile: &Profile) -> bool {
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
        assert_eq!(catalog.schema_version, 1);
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
}
