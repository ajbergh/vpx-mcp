//! Bounded repair decisions and durable evidence for one Studio repair run.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    graph::{self, TaskSpec},
    snapshot,
};
use crate::{change_plan, design, layout_check, project::is_reparse};

const VERSION: u32 = 1;
const LEDGER_NAME: &str = "repair-ledger.json";
const LOCK_NAME: &str = "repair-ledger.lock";
const MAX_LEDGER_BYTES: u64 = 16 * 1024 * 1024;
const MAX_FINDINGS: usize = 128;
const MAX_INPUTS_PER_FINDING: usize = 128;
const MAX_ATTEMPTS_PER_FINDING: u32 = 16;
const NON_IMPROVEMENT_LIMIT: u32 = 2;

fn default_attempts() -> u32 {
    3
}

/// The executor reserves resource units and uses the granted absolute deadline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Budget {
    pub max_wall_seconds: u64,
    pub max_resource_units: u64,
    #[serde(default = "default_attempts")]
    pub max_attempts_per_finding: u32,
}

impl Budget {
    pub(crate) fn new(max_wall_seconds: u64, max_resource_units: u64) -> Self {
        Self {
            max_wall_seconds,
            max_resource_units,
            max_attempts_per_finding: default_attempts(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FindingSpec {
    pub id: String,
    pub task_id: String,
    pub changed_inputs: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FindingRoute {
    pub owner: String,
    pub director_review: bool,
    pub affected_tasks: BTreeSet<String>,
}

/// Severity order precedes the within-severity score. Lower is better.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Severity {
    Clear,
    Info,
    Low,
    Medium,
    High,
    Critical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FindingScore {
    pub severity: Severity,
    pub score: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RegressionEvidence {
    pub suite_sha256: String,
    pub report_sha256: String,
    pub passed: bool,
}

/// Explicit observations from the same full suite that assessed the baseline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Assessment {
    pub candidate_sha256: String,
    pub regression: RegressionEvidence,
    pub findings: BTreeMap<String, FindingScore>,
}

impl Assessment {
    fn check(&self, findings: &BTreeMap<String, FindingRecord>) -> Result<()> {
        for (digest, description) in [
            (&self.candidate_sha256, "candidate digest"),
            (&self.regression.suite_sha256, "regression suite digest"),
            (&self.regression.report_sha256, "regression report digest"),
        ] {
            ensure!(
                digest.len() == 64
                    && digest
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
                "{description} must be lowercase SHA-256"
            );
        }
        ensure!(
            self.findings.keys().eq(findings.keys()),
            "assessment must include an observation for every recorded finding"
        );
        for (id, observation) in &self.findings {
            ensure!(
                observation.severity != Severity::Clear || observation.score == 0,
                "clear finding {id:?} must have score zero"
            );
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FindingRecord {
    pub spec: FindingSpec,
    pub route: FindingRoute,
    pub attempts_used: u32,
    pub consecutive_non_improvements: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FindingStatus {
    Ready,
    Resolved,
    AttemptLimit,
    NoImprovementLimit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StopReason {
    AllResolved,
    WallTime,
    ResourceBudget,
    FindingsExhausted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RepairAttempt {
    pub token: u64,
    pub finding_id: String,
    pub route: FindingRoute,
    pub base_candidate_sha256: String,
    pub before: FindingScore,
    pub started_at: u64,
    pub deadline_at: u64,
    pub reserved_units: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AttemptOutcome {
    Improved,
    NoImprovement,
    RegressionFailed,
    FindingRegressed,
    WallTimeExceeded,
    ResourceBudgetExceeded,
    Abandoned,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CompletedAttempt {
    pub attempt: RepairAttempt,
    pub outcome: AttemptOutcome,
    pub assessment: Option<Assessment>,
    pub spent_units: Option<u64>,
    pub finished_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RepairState {
    pub schema_version: u32,
    pub budget: Budget,
    pub started_at: u64,
    pub deadline_at: u64,
    pub updated_at: u64,
    pub charged_units: u64,
    pub baseline: Assessment,
    pub best: Assessment,
    pub findings: BTreeMap<String, FindingRecord>,
    pub pending: Option<RepairAttempt>,
    pub attempts: Vec<CompletedAttempt>,
    resource_overrun: bool,
}

impl RepairState {
    pub(crate) fn new(
        tasks: &[TaskSpec],
        findings: Vec<FindingSpec>,
        baseline: Assessment,
        budget: Budget,
        now: u64,
    ) -> Result<Self> {
        graph::validate(tasks)?;
        ensure!(
            budget.max_wall_seconds > 0 && budget.max_resource_units > 0,
            "repair wall time and resource budgets must be positive"
        );
        ensure!(
            (1..=MAX_ATTEMPTS_PER_FINDING).contains(&budget.max_attempts_per_finding),
            "repair attempt limit must be between 1 and {MAX_ATTEMPTS_PER_FINDING}"
        );
        ensure!(
            findings.len() <= MAX_FINDINGS,
            "repair findings exceed the {MAX_FINDINGS}-finding limit"
        );
        ensure!(
            baseline.regression.passed,
            "repair baseline must have passed the full regression suite"
        );
        let deadline_at = now
            .checked_add(budget.max_wall_seconds)
            .context("repair deadline overflow")?;
        let mut records = BTreeMap::new();
        for spec in findings {
            ensure!(
                !spec.id.is_empty()
                    && spec.id.len() <= 64
                    && spec.id.bytes().all(|byte| {
                        byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"._-".contains(&byte)
                    }),
                "invalid repair finding ID {:?}",
                spec.id
            );
            ensure!(
                spec.changed_inputs.len() <= MAX_INPUTS_PER_FINDING
                    && spec.changed_inputs.iter().all(|key| !key.is_empty()
                        && key.len() <= 256
                        && !key.chars().any(char::is_control)),
                "invalid or oversized changed inputs for finding {:?}",
                spec.id
            );
            let route = route(tasks, &spec)?;
            let id = spec.id.clone();
            let record = FindingRecord {
                spec,
                route,
                attempts_used: 0,
                consecutive_non_improvements: 0,
            };
            ensure!(
                records.insert(id.clone(), record).is_none(),
                "duplicate repair finding {id:?}"
            );
        }
        baseline.check(&records)?;
        Ok(Self {
            schema_version: VERSION,
            budget,
            started_at: now,
            deadline_at,
            updated_at: now,
            charged_units: 0,
            baseline: baseline.clone(),
            best: baseline,
            findings: records,
            pending: None,
            attempts: Vec::new(),
            resource_overrun: false,
        })
    }

    pub(crate) fn finding_status(&self, id: &str) -> Result<FindingStatus> {
        let finding = self
            .findings
            .get(id)
            .with_context(|| format!("unknown repair finding {id:?}"))?;
        let score = self
            .best
            .findings
            .get(id)
            .context("missing finding observation")?;
        Ok(if score.severity == Severity::Clear {
            FindingStatus::Resolved
        } else if finding.consecutive_non_improvements >= NON_IMPROVEMENT_LIMIT {
            FindingStatus::NoImprovementLimit
        } else if finding.attempts_used >= self.budget.max_attempts_per_finding {
            FindingStatus::AttemptLimit
        } else {
            FindingStatus::Ready
        })
    }

    pub(crate) fn unresolved(&self) -> BTreeMap<String, FindingScore> {
        self.best
            .findings
            .iter()
            .filter(|(_, score)| score.severity != Severity::Clear)
            .map(|(id, score)| (id.clone(), *score))
            .collect()
    }

    pub(crate) fn stop_reason(&self, now: u64) -> Option<StopReason> {
        if self
            .best
            .findings
            .values()
            .all(|score| score.severity == Severity::Clear)
        {
            return Some(StopReason::AllResolved);
        }
        if now >= self.deadline_at {
            return Some(StopReason::WallTime);
        }
        if self.pending.is_some() {
            return None;
        }
        if self.resource_overrun || self.charged_units >= self.budget.max_resource_units {
            return Some(StopReason::ResourceBudget);
        }
        self.findings
            .keys()
            .all(|id| self.finding_status(id).ok() != Some(FindingStatus::Ready))
            .then_some(StopReason::FindingsExhausted)
    }

    pub(crate) fn begin(
        &mut self,
        id: &str,
        resource_units: u64,
        now: u64,
    ) -> Result<RepairAttempt> {
        self.check_time(now)?;
        ensure!(self.pending.is_none(), "another repair attempt is pending");
        if let Some(reason) = self.stop_reason(now) {
            anyhow::bail!("repair run stopped: {reason:?}");
        }
        let status = self.finding_status(id)?;
        ensure!(
            status == FindingStatus::Ready,
            "finding {id:?} is {status:?}"
        );
        ensure!(
            resource_units > 0,
            "repair attempt must reserve positive resource units"
        );
        let charged_units = self
            .charged_units
            .checked_add(resource_units)
            .context("repair resource budget exhausted")?;
        ensure!(
            charged_units <= self.budget.max_resource_units,
            "repair resource budget exhausted"
        );
        let finding = self
            .findings
            .get_mut(id)
            .context("missing repair finding")?;
        let token = self.attempts.len() as u64 + 1;
        let before = *self
            .best
            .findings
            .get(id)
            .context("missing finding observation")?;
        let attempt = RepairAttempt {
            token,
            finding_id: id.to_owned(),
            route: finding.route.clone(),
            base_candidate_sha256: self.best.candidate_sha256.clone(),
            before,
            started_at: now,
            deadline_at: self.deadline_at,
            reserved_units: resource_units,
        };
        finding.attempts_used += 1;
        self.charged_units = charged_units;
        self.updated_at = now;
        self.pending = Some(attempt.clone());
        Ok(attempt)
    }

    pub(crate) fn finish(
        &mut self,
        token: u64,
        assessment: Assessment,
        spent_units: u64,
        now: u64,
    ) -> Result<AttemptOutcome> {
        if let Some(previous) = self
            .attempts
            .iter()
            .find(|entry| entry.attempt.token == token)
        {
            ensure!(
                previous.assessment.as_ref() == Some(&assessment)
                    && previous.spent_units == Some(spent_units),
                "repair attempt already recorded with different evidence"
            );
            return Ok(previous.outcome);
        }
        self.check_time(now)?;
        let attempt = self.current(token)?;
        assessment.check(&self.findings)?;
        ensure!(
            assessment.regression.suite_sha256 == self.best.regression.suite_sha256,
            "repair assessment did not use the full baseline regression suite"
        );
        let after = *assessment
            .findings
            .get(&attempt.finding_id)
            .context("missing repair assessment observation")?;
        let finding_regressed = self.best.findings.iter().any(|(id, before)| {
            assessment
                .findings
                .get(id)
                .is_some_and(|after| after > before)
        });
        let overrun = spent_units.saturating_sub(attempt.reserved_units);
        self.charged_units = self.charged_units.saturating_add(overrun);
        self.resource_overrun |= overrun > 0;
        let outcome = if self.resource_overrun {
            AttemptOutcome::ResourceBudgetExceeded
        } else if now >= self.deadline_at {
            AttemptOutcome::WallTimeExceeded
        } else if !assessment.regression.passed {
            AttemptOutcome::RegressionFailed
        } else if assessment.candidate_sha256 == attempt.base_candidate_sha256
            || after >= attempt.before
        {
            AttemptOutcome::NoImprovement
        } else if finding_regressed {
            AttemptOutcome::FindingRegressed
        } else {
            AttemptOutcome::Improved
        };
        self.complete(attempt, outcome, Some(assessment), Some(spent_units), now);
        Ok(outcome)
    }

    pub(crate) fn abandon(&mut self, token: u64, now: u64) -> Result<AttemptOutcome> {
        if self
            .attempts
            .iter()
            .any(|entry| entry.attempt.token == token && entry.outcome == AttemptOutcome::Abandoned)
        {
            return Ok(AttemptOutcome::Abandoned);
        }
        self.check_time(now)?;
        let attempt = self.current(token)?;
        self.complete(attempt, AttemptOutcome::Abandoned, None, None, now);
        Ok(AttemptOutcome::Abandoned)
    }

    fn check_time(&self, now: u64) -> Result<()> {
        ensure!(
            now >= self.updated_at,
            "repair time precedes the latest ledger event"
        );
        Ok(())
    }

    fn current(&self, token: u64) -> Result<RepairAttempt> {
        let attempt = self
            .pending
            .as_ref()
            .context("repair has no pending attempt")?;
        ensure!(attempt.token == token, "stale repair attempt token");
        ensure!(
            self.findings.contains_key(&attempt.finding_id),
            "pending repair references an unknown finding"
        );
        Ok(attempt.clone())
    }

    fn complete(
        &mut self,
        attempt: RepairAttempt,
        outcome: AttemptOutcome,
        assessment: Option<Assessment>,
        spent_units: Option<u64>,
        now: u64,
    ) {
        let finding = self
            .findings
            .get_mut(&attempt.finding_id)
            .expect("known repair finding");
        if outcome == AttemptOutcome::Improved {
            finding.consecutive_non_improvements = 0;
            self.best = assessment
                .clone()
                .expect("improvement has passing evidence");
        } else {
            finding.consecutive_non_improvements += 1;
        }
        self.attempts.push(CompletedAttempt {
            attempt,
            outcome,
            assessment,
            spent_units,
            finished_at: now,
        });
        self.pending = None;
        self.updated_at = now;
    }
}

fn route(tasks: &[TaskSpec], finding: &FindingSpec) -> Result<FindingRoute> {
    let owner_task = tasks
        .iter()
        .find(|task| task.id == finding.task_id)
        .with_context(|| {
            format!(
                "finding {:?} references unknown task {:?}",
                finding.id, finding.task_id
            )
        })?;
    let director_review = finding.changed_inputs.contains("layout");
    let owner = if director_review {
        "director".to_owned()
    } else {
        owner_task.owner.clone()
    };
    let mut affected_tasks = graph::affected(tasks, &finding.changed_inputs);
    if affected_tasks.insert(owner_task.id.clone()) {
        let mut dependents: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for task in tasks {
            for dependency in &task.dependencies {
                dependents.entry(dependency).or_default().push(&task.id);
            }
        }
        let mut pending = VecDeque::from([owner_task.id.as_str()]);
        while let Some(task) = pending.pop_front() {
            if let Some(children) = dependents.get(task) {
                for child in children {
                    if affected_tasks.insert((*child).to_owned()) {
                        pending.push_back(child);
                    }
                }
            }
        }
    }
    Ok(FindingRoute {
        owner,
        director_review,
        affected_tasks,
    })
}

/// Private, local ledger. The lock file remains stable across atomic state replacement.
pub(crate) struct RepairLedger {
    root: PathBuf,
}

impl RepairLedger {
    pub(crate) fn open(run_root: &Path) -> Result<Self> {
        fs::create_dir_all(run_root).context("create Studio repair run root")?;
        check_root(run_root)?;
        Ok(Self {
            root: fs::canonicalize(run_root)?,
        })
    }

    pub(crate) fn inspect(run_root: &Path) -> Result<RepairState> {
        check_root(run_root)?;
        Self {
            root: run_root.to_path_buf(),
        }
        .read()
    }

    pub(crate) fn initialize(
        &self,
        tasks: &[TaskSpec],
        findings: Vec<FindingSpec>,
        baseline: Assessment,
        budget: Budget,
        now: u64,
    ) -> Result<RepairState> {
        let state = RepairState::new(tasks, findings, baseline, budget, now)?;
        let _lock = self.lock()?;
        ensure!(
            !regular_file_exists(&self.root.join(LEDGER_NAME))?,
            "repair run already initialized"
        );
        self.write(&state)?;
        Ok(state)
    }

    pub(crate) fn read(&self) -> Result<RepairState> {
        let path = self.root.join(LEDGER_NAME);
        ensure!(regular_file_exists(&path)?, "repair run is not initialized");
        let mut bytes = Vec::new();
        File::open(path)?
            .take(MAX_LEDGER_BYTES + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= MAX_LEDGER_BYTES,
            "repair ledger exceeds byte limit"
        );
        let state: RepairState =
            serde_json::from_slice(&bytes).context("parse Studio repair ledger")?;
        ensure!(
            state.schema_version == VERSION,
            "unsupported repair ledger version"
        );
        state.baseline.check(&state.findings)?;
        state.best.check(&state.findings)?;
        ensure!(
            state.baseline.regression.passed
                && state.best.regression.passed
                && state.baseline.regression.suite_sha256 == state.best.regression.suite_sha256,
            "repair ledger baseline and best must pass the same full regression suite"
        );
        Ok(state)
    }

    pub(crate) fn begin(&self, id: &str, resource_units: u64, now: u64) -> Result<RepairAttempt> {
        self.update(|state| state.begin(id, resource_units, now))
    }

    pub(crate) fn finish(
        &self,
        token: u64,
        assessment: Assessment,
        spent_units: u64,
        now: u64,
    ) -> Result<AttemptOutcome> {
        self.update(|state| state.finish(token, assessment, spent_units, now))
    }

    pub(crate) fn abandon(&self, token: u64, now: u64) -> Result<AttemptOutcome> {
        self.update(|state| state.abandon(token, now))
    }

    fn update<T>(&self, action: impl FnOnce(&mut RepairState) -> Result<T>) -> Result<T> {
        let _lock = self.lock()?;
        let mut state = self.read()?;
        let result = action(&mut state)?;
        self.write(&state)?;
        Ok(result)
    }

    fn lock(&self) -> Result<File> {
        let path = self.root.join(LOCK_NAME);
        regular_file_exists(&path)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .context("open Studio repair ledger lock")?;
        lock.lock().context("lock Studio repair ledger")?;
        Ok(lock)
    }

    fn write(&self, state: &RepairState) -> Result<()> {
        let bytes = serde_json::to_vec(state)?;
        ensure!(
            bytes.len() as u64 <= MAX_LEDGER_BYTES,
            "repair ledger exceeds byte limit"
        );
        #[cfg(unix)]
        let dir = File::open(&self.root).context("open Studio repair directory for sync")?;
        let mut staging = tempfile::NamedTempFile::new_in(&self.root)?;
        staging.write_all(&bytes)?;
        staging.as_file().sync_all()?;
        staging
            .persist(self.root.join(LEDGER_NAME))
            .map_err(|error| error.error)
            .context("replace Studio repair ledger")?;
        #[cfg(unix)]
        dir.sync_all().context("sync Studio repair directory")?;
        Ok(())
    }
}

/// Request for one bounded Studio repair driver invocation.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DriverRequest {
    schema_version: u32,
    /// Root-relative design JSON to repair.
    design: String,
    tasks: Vec<TaskSpec>,
    findings: Vec<FindingSpec>,
    budget: Budget,
    /// Optional per-invocation attempt limit for resumable host scheduling.
    #[serde(default)]
    max_attempts_per_call: Option<usize>,
}

#[derive(Debug, Serialize)]
pub(crate) struct DriverReport {
    pub schema_version: u32,
    pub evidence: &'static str,
    pub snapshot_revision: String,
    pub baseline_candidate_sha256: String,
    pub best_candidate_sha256: String,
    pub best_candidate_path: String,
    pub repaired: bool,
    pub stop_reason: Option<StopReason>,
    pub unresolved: BTreeMap<String, FindingScore>,
    pub attempts: usize,
    pub outcomes: Vec<AttemptOutcome>,
}

/// Runs bounded targeted repairs with real staged compilation and durable restart.
///
/// Every assessment is derived from the actual design layout check and a fresh
/// disposable compile. No caller-supplied assessment or digest is trusted.
pub(crate) fn run_driver(root: &Path, manifest: &str, request_file: &str) -> Result<DriverReport> {
    let root = std::path::absolute(root)?;
    let inputs = snapshot::load(&root, manifest)?;
    let request_bytes = snapshot::read_document(&root, request_file, 1024 * 1024)?;
    let request: DriverRequest =
        serde_json::from_slice(&request_bytes).context("invalid Studio repair request")?;
    ensure!(
        request.schema_version == 1,
        "unsupported Studio repair request schema"
    );
    ensure!(
        request.max_attempts_per_call != Some(0),
        "max_attempts_per_call must be positive"
    );
    let base_design = snapshot::resolve_file(&root, &request.design)?;
    let base_bytes = crate::project::read_regular(&base_design, 1024 * 1024)?;
    let run_root = root.join(&inputs.manifest.run_root);
    let repair_root = run_root.join("repair");
    let ledger = RepairLedger::open(&repair_root)?;
    let staging_root = run_root.join("repair-staging");
    fs::create_dir_all(&staging_root)?;
    let candidates_dir = repair_root.join("candidates");
    fs::create_dir_all(&candidates_dir)?;
    let suite_sha256 = suite_digest(&request.findings)?;
    let base_seconds = unix_seconds()?;
    let best_design_path = repair_root.join("best-design.json");

    let mut clock = base_seconds;
    let mut state;
    if regular_file_exists(&repair_root.join(LEDGER_NAME))? {
        state = ledger.read()?;
        clock = clock.max(state.updated_at);
        validate_restart(&request, &state, &suite_sha256)?;
        if let Some(pending) = state.pending.clone() {
            let now = next_time(&mut clock)?;
            ledger.abandon(pending.token, now)?;
            state = ledger.read()?;
            clock = clock.max(state.updated_at);
        }
        ensure!(
            best_design_path.is_file(),
            "repair restart is missing its best design snapshot"
        );
        let best_bytes = fs::read(&best_design_path).context("read best repair design")?;
        let meta: BestDesignMeta = serde_json::from_slice(
            &fs::read(repair_root.join(BEST_META_NAME)).context("read best design metadata")?,
        )
        .context("parse best design metadata")?;
        ensure!(
            meta.candidate_sha256 == state.best.candidate_sha256,
            "repair restart best design does not match the durable best candidate"
        );
        ensure!(
            meta.design_sha256 == change_plan::sha(&best_bytes),
            "repair restart best design snapshot does not match its durable digest"
        );
    } else {
        let (assessment, candidate) =
            assess_design(&staging_root, &base_bytes, &request.findings, &suite_sha256)?;
        ensure!(
            assessment.regression.passed,
            "Studio repair baseline failed the full staging regression suite"
        );
        let baseline_sha = assessment.candidate_sha256.clone();
        if let Some(bytes) = &candidate {
            persist_candidate(&candidates_dir, &baseline_sha, bytes)?;
        }
        write_best_design(&repair_root, &base_bytes, &baseline_sha)?;
        state = ledger.initialize(
            &request.tasks,
            request.findings.clone(),
            assessment,
            request.budget,
            base_seconds,
        )?;
    }
    drop(state);

    let limit = request.max_attempts_per_call.unwrap_or(64);
    let mut performed = 0usize;
    loop {
        let now = next_time(&mut clock)?;
        state = ledger.read()?;
        if state.stop_reason(now).is_some() {
            break;
        }
        let Some(next_id) = request
            .findings
            .iter()
            .find(|spec| state.finding_status(&spec.id).ok() == Some(FindingStatus::Ready))
            .map(|spec| spec.id.clone())
        else {
            break;
        };
        if performed >= limit {
            break;
        }
        let attempt = ledger.begin(&next_id, 1, now)?;
        let best_bytes = fs::read(&best_design_path).context("read best repair design")?;
        let original: Value =
            serde_json::from_slice(&best_bytes).context("parse best repair design")?;
        let mut candidate_value = original.clone();
        let _plan = crate::repair::plan_for(&mut candidate_value, &original, &next_id)?;
        let candidate_bytes = serde_json::to_vec_pretty(&candidate_value)?;
        let (assessment, candidate) = assess_design(
            &staging_root,
            &candidate_bytes,
            &request.findings,
            &suite_sha256,
        )?;
        let candidate_sha = assessment.candidate_sha256.clone();
        if let Some(bytes) = &candidate {
            persist_candidate(&candidates_dir, &candidate_sha, bytes)?;
        }
        let finished = next_time(&mut clock)?;
        let outcome = ledger.finish(attempt.token, assessment, 1, finished)?;
        if outcome == AttemptOutcome::Improved {
            write_best_design(&repair_root, &candidate_bytes, &candidate_sha)?;
        }
        performed += 1;
    }
    let stop_now = next_time(&mut clock)?;
    state = ledger.read()?;
    let stop_reason = state.stop_reason(stop_now);
    let baseline_sha = state.baseline.candidate_sha256.clone();
    let best_sha = state.best.candidate_sha256.clone();
    let best_path = candidates_dir.join(format!("{best_sha}.vpx"));
    let best_candidate_path = best_path
        .strip_prefix(&root)
        .unwrap_or(&best_path)
        .to_string_lossy()
        .replace('\\', "/");
    Ok(DriverReport {
        schema_version: 1,
        evidence: "deterministic_staging_build",
        snapshot_revision: inputs.revision,
        baseline_candidate_sha256: baseline_sha,
        best_candidate_sha256: best_sha.clone(),
        best_candidate_path,
        repaired: best_sha != state.baseline.candidate_sha256,
        stop_reason,
        unresolved: state.unresolved(),
        attempts: state.attempts.len(),
        outcomes: state.attempts.iter().map(|entry| entry.outcome).collect(),
    })
}

/// Rejects a restart request that no longer matches the durable ledger.
fn validate_restart(
    request: &DriverRequest,
    state: &RepairState,
    suite_sha256: &str,
) -> Result<()> {
    ensure!(
        request.budget == state.budget,
        "repair request budget does not match the durable ledger"
    );
    ensure!(
        state.baseline.regression.suite_sha256 == suite_sha256,
        "repair request findings do not match the durable regression suite"
    );
    ensure!(
        request.findings.len() == state.findings.len(),
        "repair request findings do not match the durable ledger"
    );
    for spec in &request.findings {
        let record = state.findings.get(&spec.id).with_context(|| {
            format!("repair request finding {:?} is not in the ledger", spec.id)
        })?;
        ensure!(
            record.spec == *spec,
            "repair request finding {:?} does not match the durable spec",
            spec.id
        );
        ensure!(
            record.route == route(&request.tasks, spec)?,
            "repair request tasks do not match the durable route for {:?}",
            spec.id
        );
    }
    Ok(())
}

fn next_time(clock: &mut u64) -> Result<u64> {
    *clock = (*clock).max(unix_seconds()?);
    Ok(*clock)
}

fn suite_digest(findings: &[FindingSpec]) -> Result<String> {
    let definition = serde_json::json!({
        "schema_version": 1,
        "checks": ["design_parse", "layout_check", "staged_design_compile"],
        "findings": findings.iter().map(|spec| serde_json::json!({
            "id": spec.id,
            "task_id": spec.task_id,
        })).collect::<Vec<_>>(),
    });
    Ok(change_plan::sha(&serde_json::to_vec(&definition)?))
}

fn assess_design(
    staging_root: &Path,
    design_bytes: &[u8],
    findings: &[FindingSpec],
    suite_sha256: &str,
) -> Result<(Assessment, Option<Vec<u8>>)> {
    let machine = design::parse(design_bytes).context("repair candidate does not parse")?;
    let layout = layout_check::analyse(&machine, None)?;
    let mut scores = BTreeMap::new();
    for spec in findings {
        let count = layout
            .issues
            .iter()
            .filter(|issue| issue.code == spec.id)
            .count() as u32;
        scores.insert(
            spec.id.clone(),
            FindingScore {
                severity: if count == 0 {
                    Severity::Clear
                } else {
                    Severity::High
                },
                score: count,
            },
        );
    }
    let stage = tempfile::Builder::new()
        .prefix("repair-attempt-")
        .tempdir_in(staging_root)?;
    let design_path = stage.path().join("machine.json");
    fs::write(&design_path, design_bytes)?;
    let build_dir = stage.path().join("build");
    let candidate_path = build_dir.join("candidate.vpx");
    let (compile_status, compile_issues, candidate) =
        match design::compile(&design_path, &build_dir) {
            Ok(compiled) => {
                let issues = compiled
                    .issues
                    .iter()
                    .map(|issue| issue.code.to_owned())
                    .collect::<Vec<_>>();
                let candidate = if compiled.status == "compiled" {
                    if let Some(candidate) = &compiled.candidate {
                        let bytes =
                            fs::read(&candidate_path).context("read staged repair candidate")?;
                        ensure!(
                            change_plan::sha(&bytes) == candidate.sha256,
                            "staged repair candidate digest mismatch"
                        );
                        Some((candidate.sha256.clone(), bytes))
                    } else {
                        None
                    }
                } else {
                    None
                };
                (compiled.status.to_owned(), issues, candidate)
            }
            Err(error) => (format!("error: {error:#}"), Vec::new(), None),
        };
    let passed = candidate.is_some();
    let (candidate_sha256, candidate_bytes) = match candidate {
        Some((sha256, bytes)) => (sha256, Some(bytes)),
        None => (change_plan::sha(design_bytes), None),
    };
    let report_sha256 = change_plan::sha(&serde_json::to_vec(&serde_json::json!({
        "compile_status": compile_status,
        "compile_issues": compile_issues,
        "layout_issues": layout.issues.iter().map(|issue| serde_json::json!({
            "code": issue.code,
            "ids": issue.ids,
        })).collect::<Vec<_>>(),
        "findings": scores,
    }))?);
    Ok((
        Assessment {
            candidate_sha256,
            regression: RegressionEvidence {
                suite_sha256: suite_sha256.to_owned(),
                report_sha256,
                passed,
            },
            findings: scores,
        },
        candidate_bytes,
    ))
}

fn persist_candidate(directory: &Path, sha256: &str, bytes: &[u8]) -> Result<()> {
    ensure!(
        change_plan::sha(bytes) == sha256,
        "repair candidate bytes do not match their digest"
    );
    let target = directory.join(format!("{sha256}.vpx"));
    if regular_file_exists(&target)? {
        ensure!(
            fs::read(&target)? == bytes,
            "existing repair candidate differs from the staged bytes"
        );
        return Ok(());
    }
    let mut staging = tempfile::NamedTempFile::new_in(directory)?;
    staging.write_all(bytes)?;
    staging.as_file().sync_all()?;
    staging
        .persist(&target)
        .map_err(|error| error.error)
        .context("persist repair candidate")?;
    Ok(())
}

const BEST_META_NAME: &str = "best-design.meta.json";

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BestDesignMeta {
    candidate_sha256: String,
    design_sha256: String,
}

fn write_best_design(repair_root: &Path, bytes: &[u8], candidate_sha256: &str) -> Result<()> {
    let mut staging = tempfile::NamedTempFile::new_in(repair_root)?;
    staging.write_all(bytes)?;
    staging.as_file().sync_all()?;
    staging
        .persist(repair_root.join("best-design.json"))
        .map_err(|error| error.error)
        .context("persist best repair design")?;
    let meta = BestDesignMeta {
        candidate_sha256: candidate_sha256.to_owned(),
        design_sha256: change_plan::sha(bytes),
    };
    let mut staging = tempfile::NamedTempFile::new_in(repair_root)?;
    staging.write_all(&serde_json::to_vec(&meta)?)?;
    staging.as_file().sync_all()?;
    staging
        .persist(repair_root.join(BEST_META_NAME))
        .map_err(|error| error.error)
        .context("persist best repair design metadata")?;
    Ok(())
}

fn unix_seconds() -> Result<u64> {
    Ok(std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs())
}

fn check_root(path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path).context("inspect Studio repair run root")?;
    ensure!(
        metadata.is_dir() && !is_reparse(&metadata),
        "Studio repair run root must be an unlinked directory"
    );
    Ok(())
}

fn regular_file_exists(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            ensure!(
                metadata.is_file() && !is_reparse(&metadata),
                "expected regular repair ledger file at {path:?}"
            );
            Ok(true)
        }
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(id: &str, owner: &str, deps: &[&str], inputs: &[&str]) -> TaskSpec {
        TaskSpec {
            id: id.into(),
            owner: owner.into(),
            dependencies: deps.iter().map(|dep| (*dep).into()).collect(),
            inputs: inputs.iter().map(|input| (*input).into()).collect(),
            max_attempts: 3,
        }
    }

    fn tasks() -> Vec<TaskSpec> {
        vec![
            task("ramp", "ramp-specialist", &[], &["component:ramp"]),
            task("path", "physics-specialist", &["ramp"], &[]),
            task("inserts", "insert-specialist", &[], &["layout"]),
        ]
    }

    fn finding(id: &str, task_id: &str, inputs: &[&str]) -> FindingSpec {
        FindingSpec {
            id: id.into(),
            task_id: task_id.into(),
            changed_inputs: inputs.iter().map(|input| (*input).into()).collect(),
        }
    }

    fn score(score: u32) -> FindingScore {
        FindingScore {
            severity: if score == 0 {
                Severity::Clear
            } else {
                Severity::Low
            },
            score,
        }
    }

    fn assessment(mark: char, passed: bool, scores: &[(&str, u32)]) -> Assessment {
        Assessment {
            candidate_sha256: mark.to_string().repeat(64),
            regression: RegressionEvidence {
                suite_sha256: "e".repeat(64),
                report_sha256: mark.to_string().repeat(63) + "f",
                passed,
            },
            findings: scores
                .iter()
                .map(|(id, value)| ((*id).into(), score(*value)))
                .collect(),
        }
    }

    #[test]
    fn successful_fix_routes_only_affected_work_and_promotes_passing_candidate() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let ledger = RepairLedger::open(dir.path())?;
        let baseline = assessment('a', true, &[("clearance", 5), ("layout-overlap", 7)]);
        let initialized = ledger.initialize(
            &tasks(),
            vec![
                finding("clearance", "ramp", &["component:ramp"]),
                finding("layout-overlap", "path", &["layout"]),
            ],
            baseline.clone(),
            Budget::new(60, 10),
            10,
        )?;
        assert_eq!(initialized.budget.max_attempts_per_finding, 3);
        assert_eq!(
            initialized.findings["layout-overlap"].route.owner,
            "director"
        );
        assert!(initialized.findings["layout-overlap"].route.director_review);
        assert_eq!(
            initialized.findings["layout-overlap"].route.affected_tasks,
            BTreeSet::from(["inserts".into(), "path".into()])
        );
        let attempt = ledger.begin("clearance", 2, 11)?;
        assert_eq!(attempt.route.owner, "ramp-specialist");
        assert_eq!(
            attempt.route.affected_tasks,
            BTreeSet::from(["path".into(), "ramp".into()])
        );
        let better = assessment('b', true, &[("clearance", 0), ("layout-overlap", 7)]);
        assert_eq!(
            ledger.finish(attempt.token, better.clone(), 2, 12)?,
            AttemptOutcome::Improved
        );
        assert_eq!(
            ledger.finish(attempt.token, better.clone(), 2, 12)?,
            AttemptOutcome::Improved
        );
        let state = RepairLedger::inspect(dir.path())?;
        assert_eq!(state.baseline, baseline);
        assert_eq!(state.best, better);
        assert_eq!(state.attempts.len(), 1);
        assert_eq!(state.finding_status("clearance")?, FindingStatus::Resolved);
        assert_eq!(
            state.unresolved(),
            BTreeMap::from([("layout-overlap".into(), score(7))])
        );
        Ok(())
    }

    #[test]
    fn consecutive_non_improvements_and_attempt_limit_stop_unresolved_work() -> Result<()> {
        let original = assessment('a', true, &[("constraint", 5), ("clearance", 5)]);
        let mut state = RepairState::new(
            &tasks(),
            vec![
                finding("constraint", "ramp", &[]),
                finding("clearance", "ramp", &[]),
            ],
            original,
            Budget::new(60, 10),
            10,
        )?;
        for (index, candidate) in ['b', 'c'].into_iter().enumerate() {
            let now = 11 + index as u64;
            let attempt = state.begin("constraint", 1, now)?;
            let observed = assessment(candidate, true, &[("constraint", 5), ("clearance", 5)]);
            assert_eq!(
                state.finish(attempt.token, observed, 1, now)?,
                AttemptOutcome::NoImprovement
            );
        }
        assert_eq!(
            state.finding_status("constraint")?,
            FindingStatus::NoImprovementLimit
        );
        assert!(state.begin("constraint", 1, 13).is_err());
        for (index, candidate) in ['d', 'e', 'f'].into_iter().enumerate() {
            let now = 13 + index as u64;
            let attempt = state.begin("clearance", 1, now)?;
            let observed = assessment(
                candidate,
                true,
                &[("constraint", 5), ("clearance", 4 - index as u32)],
            );
            assert_eq!(
                state.finish(attempt.token, observed, 1, now)?,
                AttemptOutcome::Improved
            );
        }
        assert_eq!(
            state.finding_status("clearance")?,
            FindingStatus::AttemptLimit
        );
        assert_eq!(state.stop_reason(16), Some(StopReason::FindingsExhausted));
        assert_eq!(state.unresolved()["constraint"], score(5));
        assert_eq!(state.unresolved()["clearance"], score(2));
        Ok(())
    }

    #[test]
    fn regression_failure_and_other_finding_worsening_keep_the_previous_best() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let ledger = RepairLedger::open(dir.path())?;
        let baseline = assessment('a', true, &[("clearance", 5), ("lamps", 2)]);
        ledger.initialize(
            &tasks(),
            vec![
                finding("clearance", "ramp", &[]),
                finding("lamps", "inserts", &[]),
            ],
            baseline.clone(),
            Budget::new(60, 10),
            10,
        )?;
        let first = ledger.begin("clearance", 1, 11)?;
        let invalid = assessment('b', false, &[("clearance", 0), ("lamps", 2)]);
        assert_eq!(
            ledger.finish(first.token, invalid.clone(), 1, 12)?,
            AttemptOutcome::RegressionFailed
        );
        let retry = ledger.begin("clearance", 1, 13)?;
        assert_eq!(retry.base_candidate_sha256, baseline.candidate_sha256);
        let other_regression = assessment('c', true, &[("clearance", 0), ("lamps", 3)]);
        assert_eq!(
            ledger.finish(retry.token, other_regression, 1, 14)?,
            AttemptOutcome::FindingRegressed
        );
        let state = ledger.read()?;
        assert_eq!(state.best, baseline);
        assert_eq!(state.attempts[0].assessment, Some(invalid));
        assert_eq!(
            state.finding_status("clearance")?,
            FindingStatus::NoImprovementLimit
        );
        Ok(())
    }

    #[test]
    fn restart_preserves_pending_reservation_and_absolute_deadline() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let ledger = RepairLedger::open(dir.path())?;
        let baseline = assessment('a', true, &[("clearance", 5)]);
        ledger.initialize(
            &tasks(),
            vec![finding("clearance", "ramp", &[])],
            baseline.clone(),
            Budget::new(10, 3),
            100,
        )?;
        let pending = ledger.begin("clearance", 2, 102)?;
        let mut interrupted = tempfile::NamedTempFile::new_in(dir.path())?;
        interrupted.write_all(b"incomplete repair ledger")?;
        let _incomplete = interrupted.keep()?;
        let resumed = RepairLedger::open(dir.path())?;
        assert_eq!(resumed.read()?.pending, Some(pending.clone()));
        assert!(resumed.begin("clearance", 1, 103).is_err());
        assert_eq!(
            resumed.abandon(pending.token, 104)?,
            AttemptOutcome::Abandoned
        );
        assert!(resumed.begin("clearance", 2, 105).is_err());
        let retry = resumed.begin("clearance", 1, 106)?;
        assert!(retry.token > pending.token);
        assert_eq!(retry.deadline_at, 110);
        assert!(
            resumed
                .finish(
                    pending.token,
                    assessment('b', true, &[("clearance", 0)]),
                    1,
                    109
                )
                .is_err()
        );
        let late = assessment('c', true, &[("clearance", 0)]);
        assert_eq!(
            resumed.finish(retry.token, late, 1, 110)?,
            AttemptOutcome::WallTimeExceeded
        );
        let state = resumed.read()?;
        assert_eq!(state.best, baseline);
        assert_eq!(state.charged_units, 3);
        assert_eq!(state.stop_reason(110), Some(StopReason::WallTime));
        Ok(())
    }

    #[test]
    fn unexpected_resource_consumption_stops_promotion_and_further_attempts() -> Result<()> {
        let baseline = assessment('a', true, &[("clearance", 5)]);
        let mut state = RepairState::new(
            &tasks(),
            vec![finding("clearance", "ramp", &[])],
            baseline.clone(),
            Budget::new(60, 3),
            10,
        )?;
        let attempt = state.begin("clearance", 1, 11)?;
        let done = assessment('b', true, &[("clearance", 0)]);
        assert_eq!(
            state.finish(attempt.token, done, 4, 12)?,
            AttemptOutcome::ResourceBudgetExceeded
        );
        assert_eq!(state.best, baseline);
        assert_eq!(state.charged_units, 4);
        assert_eq!(state.stop_reason(13), Some(StopReason::ResourceBudget));
        assert!(state.begin("clearance", 1, 13).is_err());
        Ok(())
    }
}
