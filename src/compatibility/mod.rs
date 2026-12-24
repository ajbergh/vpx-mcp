//! Read-only compatibility analysis. The worker owns all file access.
mod binary;
mod catalog;
mod script;
use crate::{
    change_plan::{fingerprint, sha},
    compatibility_finding_diff::{
        self as diff, AnalysisContext, CheckCoverage, CoverageStatus, Finding, Snapshot,
    },
    compatibility_rules::{PlayerTarget, compare_profiles},
    script_sources::{self, Origin, Profile, ScriptRoots},
    structured_audit::Severity,
    worker::{NativeOp, Worker},
};
use anyhow::{Context, Result, ensure};
pub(crate) use catalog::{Catalog, catalog, registered};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    path::Path,
};

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub schema_version: u32,
    pub path: String,
    pub profiles: Vec<Profile>,
    #[serde(default)]
    pub detectors: Vec<String>,
    pub domain: Option<String>,
    /// Filters the evidence page only. The snapshot remains complete.
    pub severity: Option<Severity>,
    #[serde(default)]
    pub offset: usize,
    pub limit: Option<usize>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Pair {
    pub base_path: String,
    pub candidate: Request,
}

#[derive(Serialize, Deserialize, JsonSchema)]
pub struct Report {
    pub schema_version: u32,
    /// All requested checks have complete coverage. Unrequested checks are listed separately.
    pub complete: bool,
    pub excluded_detectors: Vec<String>,
    pub profiles: Vec<Analysis>,
    pub runtime_tested: bool,
}
#[derive(Serialize, Deserialize, JsonSchema)]
pub struct Analysis {
    pub scripts: script_sources::ScriptReport,
    pub snapshot: Snapshot,
    pub deployment_sha256: String,
    pub community_sha256: Option<String>,
    pub build_evidence: Value,
    pub markers: Vec<String>,
    pub evidence: Vec<Value>,
    pub evidence_total: usize,
    pub next_offset: Option<usize>,
    pub markdown: String,
}
#[derive(Serialize, JsonSchema)]
pub struct Comparison {
    pub schema_version: u32,
    pub complete: bool,
    pub profiles: Vec<Delta>,
}
#[derive(Serialize, JsonSchema)]
pub struct Delta {
    pub base_deployment_sha256: String,
    pub candidate_deployment_sha256: String,
    pub selection_changed: bool,
    pub comparison: diff::Report,
}

#[derive(Default)]
struct Output {
    hits: BTreeMap<(String, String), Value>,
    gaps: BTreeMap<String, String>,
    markers: Vec<String>,
}
impl Output {
    fn hit(&mut self, id: &str, subject: &str, evidence: Value) {
        if self.hits.len() >= 4096 || subject.len() > 512 || evidence.to_string().len() > 2048 {
            self.incomplete(id, "observation-budget");
            return;
        }
        self.hits
            .entry((id.into(), subject.to_ascii_lowercase()))
            .or_insert(evidence);
    }
    fn incomplete(&mut self, id: &str, reason: &str) {
        self.gaps.entry(id.into()).or_insert_with(|| {
            reason
                .split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("-")
                .to_ascii_lowercase()
        });
    }
    fn suppress(&mut self, id: &str) {
        self.hits.retain(|(k, _), _| k != id);
        self.gaps.remove(id);
    }
}
struct ContextData<'a> {
    req: &'a Request,
    catalog: &'a Catalog,
    engine: String,
    community: Option<catalog::Community>,
}
impl ContextData<'_> {
    fn selected(&self, r: &catalog::Rule) -> bool {
        (self.req.detectors.is_empty() || self.req.detectors.contains(&r.id))
            && self.req.domain.as_ref().is_none_or(|d| *d == r.domain)
    }
    fn observe(&self, path: &Path, res: &script_sources::Resolution) -> Output {
        let mut out = Output::default();
        let report = &res.report;
        let selected = report
            .selected
            .as_ref()
            .filter(|_| report.coverage_complete);
        let facts = if let Some(sel) = selected {
            if sel.origin == Origin::FolderName {
                out.hit("folder-script","folder",json!({"shared":report.shared_folder_override,"siblings":report.sibling_table_count}));
            }
            if self.req.detectors.is_empty() || self.req.detectors.iter().any(|d| d == "community")
            {
                if let Some(index) = &self.community {
                    index.check(&sel.identity.sha256, &mut out);
                } else {
                    out.incomplete("community", "snapshot-unavailable");
                }
            }
            Some(script::analyze(
                &res.selected_text().unwrap_or_default(),
                res.selected_bytes.as_deref().unwrap_or_default(),
                &mut out,
            ))
        } else {
            for id in script::IDS
                .iter()
                .copied()
                .chain(["folder-script", "community"])
            {
                out.incomplete(id, "script-unavailable");
            }
            None
        };
        if self
            .catalog
            .rules
            .iter()
            .any(|r| self.selected(r) && matches!(r.prerequisite.as_str(), "binary" | "both"))
            && binary::analyze(path, facts.as_ref(), &mut out).is_err()
        {
            out.suppress("script-tuning");
            for id in binary::IDS.iter().copied().chain(["script-tuning"]) {
                out.incomplete(id, "binary-unavailable");
            }
        }
        out
    }

    fn report(&self, scripts: script_sources::ScriptReport, out: &Output) -> Result<Analysis> {
        let p = &scripts.profile;
        let community_sha256 = self.community.as_ref().map(|c| c.pin().to_owned());
        let deployment_sha256 = sha(&serde_json::to_vec(&(
            &scripts.table_fingerprint,
            &scripts.search_policy_sha256,
            &scripts.inventory_sha256,
            &scripts.selected,
        ))?);
        let rules: BTreeMap<_, _> = self
            .catalog
            .rules
            .iter()
            .filter(|r| self.selected(r))
            .map(|r| (r.id.as_str(), r))
            .collect();
        ensure!(!rules.is_empty(), "empty detector selection");
        let config = sha(&serde_json::to_vec(&(
            &scripts.search_policy_sha256,
            &community_sha256,
            rules.keys().collect::<Vec<_>>(),
        ))?);
        let context = AnalysisContext {
            engine_sha256: self.engine.clone(),
            catalog_sha256: self.catalog.catalog_sha256.clone(),
            analysis_config_sha256: config,
            profile_id: p.id.clone(),
            player_build: p.player_build,
            platform: p.platform,
        };
        let build_evidence = serde_json::to_value(compare_profiles(
            vec![PlayerTarget {
                profile_id: p.id.clone(),
                player_build: p.player_build,
                platform: p.platform,
            }],
            &[],
        )?)?;
        let mut snapshot = Snapshot {
            schema_version: 1,
            source_sha256: scripts.table_fingerprint.sha256.clone(),
            context,
            checks: vec![],
            findings: vec![],
        };
        let mut gaps = out.gaps.clone();
        let mut evidence = vec![];
        let mut evidence_total = 0;
        for ((id, subject), detail) in &out.hits {
            let Some(rule) = rules.get(id.as_str()) else {
                continue;
            };
            if snapshot.findings.len() >= 1024 / self.req.profiles.len() {
                gaps.insert(id.clone(), "snapshot-budget".into());
                continue;
            }
            let finding_id = sha(&serde_json::to_vec(&(id, rule.rule_id(), subject))?);
            snapshot.findings.push(Finding {
                check_id: id.clone(),
                rule_id: rule.rule_id().into(),
                finding_id: finding_id.clone(),
                severity: rule.severity,
            });
            if self.req.severity.is_some_and(|v| v != rule.severity) {
                continue;
            }
            if evidence_total >= self.req.offset && evidence.len() < self.req.limit.unwrap_or(20) {
                let (expected, failure) = rule.outcomes();
                let assessment = build_evidence["profiles"][0]["rules"]
                    .as_array()
                    .and_then(|rows| rows.iter().find(|row| row["rule_id"] == rule.rule_id()));
                evidence.push(json!({
                "check_id":id,"finding_id":finding_id,"subject":subject,"observed":detail,
                "build_status":assessment.map_or(json!("unknown"),|a|a["status"].clone()),
                "confidence":assessment.map_or(json!("static_observation_only"),|a|a["confidence"].clone()),
                "kind":rule.kind,"behavior":rule.behavior,"source":rule.source,"severity":rule.severity,
                "playtest":{
                    "precondition":"Revalidate the deployment digest and confirm the reported condition.",
                    "deployment_sha256":deployment_sha256,"profile":p.id,
                    "setup":"Use isolated player preferences, a trusted table copy and disposable NVRAM. Record plugin versions.",
                    "action":rule.action,
                    "expected":expected,
                    "failure":failure,
                    "safety":"Disconnect cabinet outputs. Do not run untrusted scripts or overwrite production settings.",
                    "capture":"Record build, setup, reproduction steps, observations and a private trace or clip."
                }
            }));
            }
            evidence_total += 1;
        }
        for rule in rules.values() {
            let reason_code = gaps.get(&rule.id).cloned();
            snapshot.checks.push(CheckCoverage {
                check_id: rule.id.clone(),
                version: rule.version.clone(),
                status: if reason_code.is_some() {
                    CoverageStatus::Incomplete
                } else {
                    CoverageStatus::Complete
                },
                reason_code,
            });
        }
        let missing = snapshot
            .checks
            .iter()
            .filter(|c| c.status != CoverageStatus::Complete)
            .count();
        let markdown = format!(
            "### Static compatibility for {} (build {})\n\n{} findings across {} requested checks. {} incomplete. No player execution.\n",
            p.id,
            p.player_build,
            snapshot.findings.len(),
            snapshot.checks.len(),
            missing
        );
        let end = self.req.offset.saturating_add(evidence.len());
        Ok(Analysis {
            scripts,
            snapshot,
            deployment_sha256,
            community_sha256,
            build_evidence,
            markers: out.markers.clone(),
            evidence,
            evidence_total,
            next_offset: (end < evidence_total).then_some(end),
            markdown,
        })
    }
}

pub fn analyze(path: &Path, req: Request) -> Result<Report> {
    let roots = ScriptRoots::from_env()?;
    analyze_with_roots(path, req, &roots)
}

pub(crate) fn analyze_with_roots(path: &Path, req: Request, roots: &ScriptRoots) -> Result<Report> {
    let data = catalog()?;
    let mut seen = BTreeSet::new();
    ensure!(
        req.schema_version == 1
            && (1..=8).contains(&req.profiles.len())
            && (1..=40).contains(&req.limit.unwrap_or(20))
            && req
                .detectors
                .iter()
                .all(|id| registered(id) && seen.insert(id)),
        "invalid schema, profile count, detector selection or page size"
    );
    if let Some(domain) = &req.domain {
        ensure!(
            data.rules.iter().any(|r| r.domain == *domain)
                && req.detectors.iter().all(|id| data
                    .rules
                    .iter()
                    .any(|r| r.id == *id && r.domain == *domain)),
            "unknown domain or conflicting detector selection"
        );
    }
    let ctx = ContextData {
        req: &req,
        catalog: &data,
        engine: fingerprint(&std::env::current_exe()?)?.sha256,
        community: if (req.detectors.is_empty() || req.detectors.iter().any(|d| d == "community"))
            && req.domain.as_deref().is_none_or(|d| d == "scripts")
        {
            catalog::Community::load().ok()
        } else {
            None
        },
    };
    let source = script_sources::ScanSource::open(path)?;
    let mut profiles: Vec<Analysis> = vec![];
    let mut cache = BTreeMap::new();
    let mut names = BTreeSet::new();
    for profile in &req.profiles {
        ensure!(
            profile.player_build > 0
                && (1..=64).contains(&profile.id.len())
                && profile
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                && !profile.id.starts_with('-')
                && names.insert(&profile.id),
            "invalid or repeated snapshot profile"
        );
        let res = source.resolve(&req.path, profile.clone(), roots)?;
        let key = serde_json::to_vec(&(
            &res.report.selected,
            res.report.coverage_complete,
            profile.player_build == 7328,
        ))?;
        let out = cache.entry(key).or_insert_with(|| ctx.observe(path, &res));
        profiles.push(ctx.report(res.report, out)?);
    }
    for a in &profiles {
        let current = source
            .resolve(&req.path, a.scripts.profile.clone(), roots)?
            .report;
        ensure!(
            current.inventory_sha256 == a.scripts.inventory_sha256
                && current.selected == a.scripts.selected
                && current.issues == a.scripts.issues,
            "deployment changed during scan"
        );
    }
    source.verify()?;
    let complete = profiles.iter().all(|a| {
        a.snapshot
            .checks
            .iter()
            .all(|c| c.status == CoverageStatus::Complete)
    });
    Ok(Report {
        schema_version: 1,
        complete,
        profiles,
        excluded_detectors: data
            .rules
            .iter()
            .filter(|r| !ctx.selected(r))
            .map(|r| r.id.clone())
            .collect(),
        runtime_tested: false,
    })
}

pub async fn run(worker: &Worker, req: Request) -> Result<Report> {
    worker
        .run(req.path.clone(), NativeOp::Compatibility(req))
        .await
}
// Concurrent arrivals and departures in a named-object check could be a
// rename. Retain common findings, withhold both new and resolved verdicts.
fn guard_renames(base: &mut Snapshot, candidate: &mut Snapshot) -> bool {
    let mut changed = false;
    for id in [
        "wall-crossing",
        "short-timer",
        "negative-light",
        "gate-clearance",
        "kicker-surface",
        "wav-retrigger",
        "compressed-overlap",
        "playfield-audio",
    ] {
        fn subjects(snapshot: &Snapshot, id: &str) -> BTreeSet<String> {
            snapshot
                .findings
                .iter()
                .filter(|f| f.check_id == id)
                .map(|f| f.finding_id.clone())
                .collect()
        }
        let old = subjects(base, id);
        let new = subjects(candidate, id);
        if !old.is_subset(&new) && !new.is_subset(&old) {
            for check in base
                .checks
                .iter_mut()
                .chain(&mut candidate.checks)
                .filter(|c| c.check_id == id && c.status == CoverageStatus::Complete)
            {
                check.status = CoverageStatus::Incomplete;
                check.reason_code = Some("possible-rename".into());
                changed = true;
            }
        }
    }
    changed
}
pub async fn compare(worker: &Worker, pair: Pair) -> Result<Comparison> {
    let mut base = pair.candidate.clone();
    base.path = pair.base_path;
    let a = run(worker, base).await?;
    let b = run(worker, pair.candidate).await?;
    let mut profiles = vec![];
    let mut complete = a.complete && b.complete;
    for (mut old, mut new) in a.profiles.into_iter().zip(b.profiles) {
        if guard_renames(&mut old.snapshot, &mut new.snapshot) {
            complete = false;
        }
        profiles.push(Delta {
            base_deployment_sha256: old.deployment_sha256,
            candidate_deployment_sha256: new.deployment_sha256,
            selection_changed: old.scripts.selected != new.scripts.selected,
            comparison: diff::compare(old.snapshot, new.snapshot)?,
        });
    }
    Ok(Comparison {
        schema_version: 1,
        complete,
        profiles,
    })
}
pub async fn cli(command: &str) -> Result<bool> {
    if command == "--list-compatibility-rules" {
        println!("{}", serde_json::to_string(&catalog()?)?);
        return Ok(true);
    }
    let mut bytes = vec![];
    std::io::stdin().take(65537).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 65536, "request exceeds 64 KiB");
    let worker = Worker::new()?;
    if command == "--compare-table-compatibility" {
        let report = compare(&worker, serde_json::from_slice(&bytes)?).await?;
        println!("{}", serde_json::to_string(&report)?);
        Ok(report.complete)
    } else {
        let report = run(&worker, serde_json::from_slice(&bytes)?).await?;
        println!("{}", serde_json::to_string(&report)?);
        Ok(report.complete)
    }
}
