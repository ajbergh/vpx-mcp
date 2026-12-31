//! Durable task state under a trusted, local Studio run root.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::project::is_reparse;

use super::{
    graph::{self, TaskSpec},
    model::{Proposal, Snapshot},
};

const VERSION: u32 = 1;
const LOCK_NAME: &str = "task-journal.lock";
const JOURNAL_NAME: &str = "task-journal.json";
const MAX_JOURNAL_BYTES: u64 = 32 * 1024 * 1024;
const MAX_PROPOSAL_BYTES: usize = 1024 * 1024;
const MAX_LABEL_BYTES: usize = 128;

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Blocked,
    Ready,
    Claimed,
    Submitted,
    Validated,
    Integrated,
    Rejected,
    Expired,
    Invalidated,
}

impl TaskStatus {
    fn has_lease(self) -> bool {
        matches!(self, Self::Claimed | Self::Submitted | Self::Validated)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lease {
    pub token: u64,
    pub attempt: u32,
    pub worker: String,
    pub claimed_at: u64,
    pub expires_at: u64,
    pub base_revision: String,
    pub input_digests: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Submission {
    pub id: String,
    pub proposal: Proposal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttemptEvent {
    pub status: TaskStatus,
    pub at: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attempt {
    pub lease: Lease,
    pub submission: Option<Submission>,
    pub events: Vec<AttemptEvent>,
}

impl Attempt {
    fn record(&mut self, status: TaskStatus, at: u64) {
        self.events.push(AttemptEvent { status, at });
    }

    fn status(&self) -> TaskStatus {
        self.events
            .last()
            .map_or(TaskStatus::Claimed, |event| event.status)
    }

    fn last_event_at(&self) -> u64 {
        self.events
            .last()
            .map_or(self.lease.claimed_at, |event| event.at)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskRecord {
    pub spec: TaskSpec,
    pub status: TaskStatus,
    pub attempts: Vec<Attempt>,
    pub attempts_used: u32,
    pub blocked_by: Vec<String>,
    pub missing_inputs: Vec<String>,
}

impl TaskRecord {
    fn current(&self) -> Option<&Attempt> {
        self.attempts.last().filter(|_| self.attempts_used > 0)
    }

    fn current_mut(&mut self) -> Option<&mut Attempt> {
        self.attempts.last_mut().filter(|_| self.attempts_used > 0)
    }

    fn fenced_attempt(&mut self, token: u64, now: u64) -> Result<&mut Attempt> {
        let attempt = self.current_mut().context("task has no active attempt")?;
        ensure!(attempt.lease.token == token, "stale fencing token");
        ensure!(
            now >= attempt.last_event_at(),
            "operation time precedes the latest attempt event"
        );
        ensure!(
            attempt.status() != TaskStatus::Expired,
            "task lease expired at {}",
            attempt.lease.expires_at
        );
        Ok(attempt)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JournalState {
    pub schema_version: u32,
    pub revision: String,
    pub input_digests: BTreeMap<String, String>,
    pub tasks: BTreeMap<String, TaskRecord>,
    last_token: u64,
}

impl JournalState {
    fn task_mut(&mut self, task: &str) -> Result<&mut TaskRecord> {
        self.tasks
            .get_mut(task)
            .with_context(|| format!("unknown task {task:?}"))
    }

    fn expire(&mut self, now: u64) -> bool {
        let mut changed = false;
        for task in self.tasks.values_mut() {
            if let Some(attempt) = task.current_mut()
                && attempt.status().has_lease()
                && attempt.lease.expires_at <= now
            {
                attempt.record(TaskStatus::Expired, now);
                task.status = TaskStatus::Expired;
                changed = true;
            }
        }
        changed
    }

    fn update_readiness(&mut self) {
        let integrated = self
            .tasks
            .iter()
            .filter_map(|(id, task)| {
                (task.current().map(Attempt::status) == Some(TaskStatus::Integrated))
                    .then_some(id.clone())
            })
            .collect();
        for task in self.tasks.values_mut() {
            task.blocked_by = graph::ready_or_blocked(&task.spec, &integrated);
            task.missing_inputs = task
                .spec
                .inputs
                .iter()
                .filter(|key| !self.input_digests.contains_key(*key))
                .cloned()
                .collect();
            task.missing_inputs.sort();
            task.status = if task.blocked_by.is_empty() && task.missing_inputs.is_empty() {
                task.current().map_or(TaskStatus::Ready, Attempt::status)
            } else {
                TaskStatus::Blocked
            };
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize)]
pub struct SubmissionResult {
    pub status: TaskStatus,
    pub replayed: bool,
}

/// Mutations take the same stable lock before accessing state.
pub struct Journal {
    root: PathBuf,
}

impl Journal {
    pub fn open(run_root: &Path) -> Result<Self> {
        fs::create_dir_all(run_root).context("create Studio run root")?;
        require_directory(run_root)?;
        let root = fs::canonicalize(run_root).context("resolve Studio run root")?;
        Ok(Self { root })
    }

    pub fn initialize(&self, tasks: Vec<TaskSpec>, snapshot: &Snapshot) -> Result<JournalState> {
        graph::validate(&tasks)?;
        for task in &tasks {
            for key in &task.inputs {
                ensure!(
                    snapshot.input_digests.contains_key(key),
                    "task {:?} declares missing input {key:?}",
                    task.id
                );
            }
        }
        let _lock = self.lock()?;
        ensure!(
            !regular_file_exists(&self.root.join(JOURNAL_NAME))?,
            "Studio task journal already initialized"
        );
        let mut state = JournalState {
            schema_version: VERSION,
            revision: snapshot.revision.clone(),
            input_digests: snapshot.input_digests.clone(),
            tasks: tasks
                .into_iter()
                .map(|spec| {
                    let id = spec.id.clone();
                    let task = TaskRecord {
                        spec,
                        status: TaskStatus::Ready,
                        attempts: Vec::new(),
                        attempts_used: 0,
                        blocked_by: Vec::new(),
                        missing_inputs: Vec::new(),
                    };
                    (id, task)
                })
                .collect(),
            last_token: 0,
        };
        state.update_readiness();
        self.write(&state)?;
        Ok(state)
    }

    pub fn read(&self) -> Result<JournalState> {
        let _lock = self.lock()?;
        self.load()
    }

    /// Read a complete on-disk state without creating the run root or taking its lock.
    pub fn inspect(run_root: &Path) -> Result<JournalState> {
        require_directory(run_root)?;
        Self {
            root: run_root.to_path_buf(),
        }
        .load()
    }

    pub fn read_at(&self, now: u64) -> Result<JournalState> {
        let _lock = self.lock()?;
        self.load_and_expire(now)
    }

    pub fn claim(&self, task: &str, worker: &str, now: u64, lease_secs: u64) -> Result<Lease> {
        check_label(worker, "worker")?;
        ensure!(lease_secs > 0, "lease duration must be positive");
        let expires_at = now
            .checked_add(lease_secs)
            .context("lease expiry overflow")?;
        let _lock = self.lock()?;
        let mut state = self.load_and_expire(now)?;
        let record = state
            .tasks
            .get(task)
            .with_context(|| format!("unknown task {task:?}"))?;
        ensure!(
            matches!(
                record.status,
                TaskStatus::Ready | TaskStatus::Rejected | TaskStatus::Expired
            ),
            "task {task:?} cannot be claimed while {:?}",
            record.status
        );
        ensure!(
            record.attempts_used < record.spec.max_attempts,
            "task {task:?} exhausted its {} attempts",
            record.spec.max_attempts
        );
        let token = state
            .last_token
            .checked_add(1)
            .context("fencing token exhausted")?;
        let previous = record.attempts.last();
        ensure!(
            previous.is_none_or(|attempt| now >= attempt.last_event_at()),
            "claim time precedes the latest event for task {task:?}"
        );
        let attempt = previous
            .map_or(Some(1), |attempt| attempt.lease.attempt.checked_add(1))
            .context("attempt number exhausted")?;
        let input_digests = record
            .spec
            .inputs
            .iter()
            .map(|key| {
                let digest = state
                    .input_digests
                    .get(key)
                    .with_context(|| format!("task {task:?} is missing input {key:?}"))?;
                Ok((key.clone(), digest.clone()))
            })
            .collect::<Result<_>>()?;
        let lease = Lease {
            token,
            attempt,
            worker: worker.to_owned(),
            claimed_at: now,
            expires_at,
            base_revision: state.revision.clone(),
            input_digests,
        };
        let record = state.task_mut(task)?;
        record.attempts.push(Attempt {
            lease: lease.clone(),
            submission: None,
            events: vec![AttemptEvent {
                status: TaskStatus::Claimed,
                at: now,
            }],
        });
        record.attempts_used += 1;
        record.status = TaskStatus::Claimed;
        state.last_token = token;
        self.write(&state)?;
        Ok(lease)
    }

    pub fn submit(
        &self,
        task: &str,
        token: u64,
        submission_id: &str,
        proposal: Proposal,
        now: u64,
    ) -> Result<SubmissionResult> {
        check_label(submission_id, "submission ID")?;
        let proposal_bytes = serde_json::to_vec(&proposal)?;
        ensure!(
            proposal_bytes.len() <= MAX_PROPOSAL_BYTES,
            "proposal exceeds the {MAX_PROPOSAL_BYTES}-byte limit"
        );
        let _lock = self.lock()?;
        let mut state = self.load_and_expire(now)?;
        let record = state.task_mut(task)?;
        let owner = record.spec.owner.clone();
        let prior_token = record.attempts.iter().find_map(|attempt| {
            attempt
                .submission
                .as_ref()
                .filter(|submission| submission.id == submission_id)
                .map(|_| attempt.lease.token)
        });
        let attempt = record.fenced_attempt(token, now)?;
        if let Some(prior_token) = prior_token {
            ensure!(
                prior_token == token,
                "submission ID belongs to a prior attempt"
            );
            let prior = attempt
                .submission
                .as_ref()
                .context("missing recorded submission")?;
            ensure!(
                serde_json::to_vec(&prior.proposal)? == proposal_bytes,
                "submission ID was already used with different proposal content"
            );
            return Ok(SubmissionResult {
                status: attempt.status(),
                replayed: true,
            });
        }
        ensure!(
            attempt.status() == TaskStatus::Claimed,
            "task is not claimed"
        );
        ensure!(
            proposal.schema_version == VERSION
                && proposal.task_id == task
                && proposal.owner == owner
                && proposal.attempt == attempt.lease.attempt
                && proposal.base_revision == attempt.lease.base_revision,
            "proposal does not match the task, owner, attempt, or base revision of this lease"
        );
        ensure!(
            proposal.read_dependencies == attempt.lease.input_digests,
            "proposal read dependencies differ from the leased task inputs"
        );
        attempt.submission = Some(Submission {
            id: submission_id.to_owned(),
            proposal,
        });
        attempt.record(TaskStatus::Submitted, now);
        record.status = TaskStatus::Submitted;
        self.write(&state)?;
        Ok(SubmissionResult {
            status: TaskStatus::Submitted,
            replayed: false,
        })
    }

    pub fn validate_submission(
        &self,
        task: &str,
        token: u64,
        accepted: bool,
        now: u64,
    ) -> Result<TaskStatus> {
        let status = if accepted {
            TaskStatus::Validated
        } else {
            TaskStatus::Rejected
        };
        self.transition(task, token, now, TaskStatus::Submitted, status)
    }

    pub fn integrate(&self, task: &str, token: u64, now: u64) -> Result<TaskStatus> {
        self.transition(
            task,
            token,
            now,
            TaskStatus::Validated,
            TaskStatus::Integrated,
        )
    }

    fn transition(
        &self,
        task: &str,
        token: u64,
        now: u64,
        from: TaskStatus,
        to: TaskStatus,
    ) -> Result<TaskStatus> {
        let _lock = self.lock()?;
        let mut state = self.load_and_expire(now)?;
        let record = state.task_mut(task)?;
        let attempt = record.fenced_attempt(token, now)?;
        ensure!(
            attempt.status() == from,
            "task {task:?} cannot transition from {:?} to {to:?}; expected {from:?}",
            attempt.status()
        );
        attempt.record(to, now);
        record.status = to;
        if to == TaskStatus::Integrated {
            state.update_readiness();
        }
        self.write(&state)?;
        Ok(to)
    }

    pub fn refresh(&self, snapshot: &Snapshot, now: u64) -> Result<Vec<String>> {
        let _lock = self.lock()?;
        let mut state = self.load_and_expire(now)?;
        let changed = state
            .input_digests
            .keys()
            .chain(snapshot.input_digests.keys())
            .filter(|key| state.input_digests.get(*key) != snapshot.input_digests.get(*key))
            .cloned()
            .collect::<BTreeSet<_>>();
        if changed.is_empty() && state.revision == snapshot.revision {
            return Ok(Vec::new());
        }
        let specs = state
            .tasks
            .values()
            .map(|task| task.spec.clone())
            .collect::<Vec<_>>();
        let affected = graph::affected(&specs, &changed);
        for id in &affected {
            let task = state.task_mut(id)?;
            if let Some(attempt) = task.current_mut() {
                ensure!(
                    now >= attempt.last_event_at(),
                    "refresh time precedes the latest event for task {id:?}"
                );
                attempt.record(TaskStatus::Invalidated, now);
            }
            // A changed input generation has its own retry budget. Attempt numbers and
            // fencing tokens remain monotonic, including across changes and restarts.
            task.attempts_used = 0;
        }
        state.revision.clone_from(&snapshot.revision);
        state.input_digests.clone_from(&snapshot.input_digests);
        state.update_readiness();
        self.write(&state)?;
        Ok(affected.into_iter().collect())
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
            .context("open Studio journal lock")?;
        lock.lock().context("lock Studio journal")?;
        Ok(lock)
    }

    fn load(&self) -> Result<JournalState> {
        let path = self.root.join(JOURNAL_NAME);
        ensure!(
            regular_file_exists(&path)?,
            "Studio task journal is not initialized"
        );
        let mut contents = Vec::new();
        File::open(path)?
            .take(MAX_JOURNAL_BYTES + 1)
            .read_to_end(&mut contents)?;
        ensure!(
            contents.len() as u64 <= MAX_JOURNAL_BYTES,
            "task journal exceeds byte limit"
        );
        let state: JournalState =
            serde_json::from_slice(&contents).context("parse Studio task journal")?;
        ensure!(
            state.schema_version == VERSION,
            "unsupported Studio task journal version"
        );
        validate_state(&state)?;
        Ok(state)
    }

    fn load_and_expire(&self, now: u64) -> Result<JournalState> {
        let mut state = self.load()?;
        if state.expire(now) {
            self.write(&state)?;
        }
        Ok(state)
    }

    fn write(&self, state: &JournalState) -> Result<()> {
        let contents = serde_json::to_vec(state)?;
        ensure!(
            contents.len() as u64 <= MAX_JOURNAL_BYTES,
            "task journal exceeds byte limit"
        );
        #[cfg(unix)]
        let dir = File::open(&self.root).context("open Studio journal directory for sync")?;
        let mut pending = tempfile::NamedTempFile::new_in(&self.root)?;
        pending.write_all(&contents)?;
        pending.as_file().sync_all()?;
        pending
            .persist(self.root.join(JOURNAL_NAME))
            .map_err(|err| err.error)
            .context("replace Studio task journal")?;
        #[cfg(unix)]
        dir.sync_all()
            .context("sync replaced Studio journal directory")?;
        Ok(())
    }
}

fn require_directory(path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path).context("inspect Studio run root")?;
    ensure!(
        metadata.file_type().is_dir() && !is_reparse(&metadata),
        "Studio run root must be a non-reparse directory"
    );
    Ok(())
}

fn regular_file_exists(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            ensure!(
                metadata.file_type().is_file() && !is_reparse(&metadata),
                "expected regular journal file at {path:?}"
            );
            Ok(true)
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err.into()),
    }
}

fn check_sha256(value: &str, description: &str) -> Result<()> {
    ensure!(
        !value.is_empty() && value.len() <= 256 && !value.chars().any(char::is_control),
        "{description} must be nonempty, bounded, and contain no control characters"
    );
    Ok(())
}

fn check_journal_digests(digests: &BTreeMap<String, String>, label: &str) -> Result<()> {
    ensure!(
        digests.len() <= 10_000,
        "{label} exceeds the input-digest limit"
    );
    for (key, digest) in digests {
        ensure!(
            !key.is_empty() && key.len() <= 256 && !key.chars().any(char::is_control),
            "{label} key is invalid or oversized"
        );
        check_sha256(digest, &format!("{label} digest"))?;
    }
    Ok(())
}

fn validate_state(state: &JournalState) -> Result<()> {
    check_sha256(&state.revision, "task journal revision")?;
    check_journal_digests(&state.input_digests, "task journal")?;
    let specs = state
        .tasks
        .values()
        .map(|record| record.spec.clone())
        .collect::<Vec<_>>();
    graph::validate(&specs)?;
    let mut max_token = 0u64;
    for (key, record) in &state.tasks {
        ensure!(
            record.spec.id == *key,
            "task journal key does not match its task ID"
        );
        ensure!(
            record.attempts_used <= record.spec.max_attempts
                && record.attempts_used as usize <= record.attempts.len(),
            "task journal attempts for {:?} are inconsistent",
            record.spec.id
        );
        ensure!(
            record.blocked_by.len() <= 256 && record.missing_inputs.len() <= 256,
            "task journal lists for {:?} exceed the bounded limit",
            record.spec.id
        );
        for item in record.blocked_by.iter().chain(&record.missing_inputs) {
            ensure!(
                !item.is_empty() && item.len() <= 256 && !item.chars().any(char::is_control),
                "task journal list item is invalid or oversized"
            );
        }
        ensure!(
            record.attempts.len() <= 64,
            "task journal attempts for {:?} exceed the bounded limit",
            record.spec.id
        );
        for attempt in &record.attempts {
            check_label(&attempt.lease.worker, "task journal worker")?;
            check_sha256(
                &attempt.lease.base_revision,
                "task journal lease base revision",
            )?;
            check_journal_digests(&attempt.lease.input_digests, "task journal lease")?;
            ensure!(
                attempt.lease.expires_at >= attempt.lease.claimed_at && attempt.events.len() <= 64,
                "task journal lease for {:?} is invalid or oversized",
                record.spec.id
            );
            let mut last_at = attempt.lease.claimed_at;
            for event in &attempt.events {
                ensure!(
                    event.at >= last_at,
                    "task journal event times for {:?} are not monotonic",
                    record.spec.id
                );
                last_at = event.at;
            }
            if let Some(submission) = &attempt.submission {
                check_label(&submission.id, "task journal submission ID")?;
            }
            max_token = max_token.max(attempt.lease.token);
        }
    }
    ensure!(
        state.last_token >= max_token,
        "task journal fencing token counter is inconsistent"
    );
    Ok(())
}

fn check_label(value: &str, description: &str) -> Result<()> {
    ensure!(
        !value.is_empty() && value.len() <= MAX_LABEL_BYTES && !value.chars().any(char::is_control),
        "{description} must be nonempty, at most {MAX_LABEL_BYTES} bytes, and contain no control characters"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Barrier;

    use serde_json::json;

    use super::*;
    use crate::studio::model::StudioManifest;

    fn snapshot(revision: &str, inputs: &[(&str, &str)]) -> Snapshot {
        Snapshot {
            manifest: StudioManifest {
                schema_version: 1,
                layout: "layout.json".into(),
                components: BTreeMap::new(),
                assets: BTreeMap::new(),
                scenarios: BTreeMap::new(),
                run_root: "run".into(),
            },
            layout: json!({}),
            components: BTreeMap::new(),
            input_digests: inputs
                .iter()
                .map(|(key, digest)| ((*key).into(), (*digest).into()))
                .collect(),
            revision: revision.into(),
        }
    }

    fn task(id: &str, dependencies: &[&str], inputs: &[&str], max_attempts: u32) -> TaskSpec {
        TaskSpec {
            id: id.into(),
            owner: id.into(),
            dependencies: dependencies.iter().map(|value| (*value).into()).collect(),
            inputs: inputs.iter().map(|value| (*value).into()).collect(),
            max_attempts,
        }
    }

    fn proposal(task: &str, lease: &Lease) -> Proposal {
        Proposal {
            schema_version: 1,
            task_id: task.into(),
            owner: task.into(),
            attempt: lease.attempt,
            base_revision: lease.base_revision.clone(),
            read_dependencies: lease.input_digests.clone(),
            owned_ids: Vec::new(),
            changes: Vec::new(),
            asset_digests: BTreeMap::new(),
            checks: Vec::new(),
            assumptions: Vec::new(),
        }
    }

    fn finish(journal: &Journal, task: &str, lease: &Lease, now: u64) -> Result<()> {
        journal.submit(task, lease.token, "done", proposal(task, lease), now)?;
        journal.validate_submission(task, lease.token, true, now)?;
        journal.integrate(task, lease.token, now)?;
        Ok(())
    }

    #[test]
    fn concurrent_claim_has_one_winner_and_reclaim_fences_old_worker() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let journal = Journal::open(dir.path())?;
        journal.initialize(vec![task("ramp", &[], &[], 2)], &snapshot("one", &[]))?;
        let start = Barrier::new(2);
        let (first, second) = std::thread::scope(|scope| {
            let first = scope.spawn(|| {
                start.wait();
                Journal::open(dir.path())?.claim("ramp", "first", 10, 5)
            });
            let second = scope.spawn(|| {
                start.wait();
                Journal::open(dir.path())?.claim("ramp", "second", 10, 5)
            });
            (first.join().unwrap(), second.join().unwrap())
        });
        assert_ne!(first.is_ok(), second.is_ok());
        let old = first.or(second)?;
        assert_eq!(journal.read()?.tasks["ramp"].attempts.len(), 1);
        assert!(journal.claim("ramp", "third", 14, 5).is_err());
        assert_eq!(
            journal.read_at(15)?.tasks["ramp"].status,
            TaskStatus::Expired
        );
        let fresh = journal.claim("ramp", "third", 15, 5)?;
        assert_eq!(fresh.attempt, 2);
        assert!(fresh.token > old.token);
        let stale = journal
            .submit("ramp", old.token, "obsolete", proposal("ramp", &old), 16)
            .unwrap_err();
        assert!(stale.to_string().contains("stale fencing token"));
        assert!(
            journal
                .validate_submission("ramp", old.token, true, 16)
                .is_err()
        );
        assert!(journal.integrate("ramp", old.token, 16).is_err());
        assert!(journal.claim("ramp", "fourth", 20, 5).is_err());
        let state = journal.read()?;
        assert_eq!(state.tasks["ramp"].status, TaskStatus::Expired);
        assert_eq!(
            state.tasks["ramp"].attempts[0].status(),
            TaskStatus::Expired
        );
        assert_eq!(state.tasks["ramp"].attempts.len(), 2);
        Ok(())
    }

    #[test]
    fn restart_ignores_an_incomplete_write_and_identical_submission_replays() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let journal = Journal::open(dir.path())?;
        let inputs = snapshot("one", &[("layout", "layout-digest")]);
        journal.initialize(vec![task("ramp", &[], &["layout"], 1)], &inputs)?;
        let lease = journal.claim("ramp", "worker", 10, 20)?;
        let mut submitted = proposal("ramp", &lease);
        submitted.checks.push("checked".into());
        assert!(
            !journal
                .submit("ramp", lease.token, "proposal", submitted.clone(), 11)?
                .replayed
        );
        assert!(journal.integrate("ramp", lease.token, 11).is_err());
        let mut interrupted = tempfile::NamedTempFile::new_in(dir.path())?;
        interrupted.write_all(b"{\"schema_version\":1,")?;
        // A process interrupted before replacement can leave adjacent temporary files.
        let _unfinished = interrupted.keep()?;
        let restarted = Journal::open(dir.path())?;
        assert!(
            restarted
                .initialize(vec![task("ramp", &[], &[], 1)], &inputs)
                .is_err()
        );
        assert!(
            restarted
                .submit("ramp", lease.token, "proposal", submitted.clone(), 12)?
                .replayed
        );
        let mut changed = submitted.clone();
        changed.checks.push("changed".into());
        let conflict = restarted
            .submit("ramp", lease.token, "proposal", changed, 12)
            .unwrap_err();
        assert!(conflict.to_string().contains("different proposal content"));
        assert!(
            restarted
                .submit("ramp", lease.token, "another", submitted.clone(), 12)
                .is_err()
        );
        restarted.validate_submission("ramp", lease.token, true, 13)?;
        restarted.integrate("ramp", lease.token, 14)?;
        let replay = restarted.submit("ramp", lease.token, "proposal", submitted, 40)?;
        assert_eq!(
            replay,
            SubmissionResult {
                status: TaskStatus::Integrated,
                replayed: true
            }
        );
        let state = restarted.read()?;
        assert_eq!(state.tasks["ramp"].attempts.len(), 1);
        assert_eq!(state.tasks["ramp"].attempts[0].events.len(), 4);
        Ok(())
    }

    #[test]
    fn invalid_lock_path_leaves_journal_untouched() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let journal = Journal::open(dir.path())?;
        journal.initialize(vec![task("ramp", &[], &[], 1)], &snapshot("one", &[]))?;
        let journal_path = dir.path().join(JOURNAL_NAME);
        let original = fs::read(&journal_path)?;
        let lock_path = dir.path().join(LOCK_NAME);
        fs::remove_file(&lock_path)?;
        fs::create_dir(&lock_path)?;
        assert!(journal.claim("ramp", "worker", 10, 20).is_err());
        assert_eq!(fs::read(&journal_path)?, original);
        fs::remove_dir(&lock_path)?;
        assert_eq!(journal.claim("ramp", "worker", 10, 20)?.attempt, 1);
        Ok(())
    }

    #[test]
    fn inspection_never_creates_the_root_or_uses_the_lock_file() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("run");
        assert!(Journal::inspect(&path).is_err());
        assert!(!path.exists());
        let journal = Journal::open(&path)?;
        assert!(Journal::inspect(&path).is_err());
        assert!(!path.join(LOCK_NAME).exists());
        let initialized =
            journal.initialize(vec![task("ramp", &[], &[], 1)], &snapshot("one", &[]))?;
        let lock_path = path.join(LOCK_NAME);
        fs::remove_file(&lock_path)?;
        assert_eq!(Journal::inspect(&path)?, initialized);
        assert!(!lock_path.exists());
        fs::create_dir(&lock_path)?;
        assert_eq!(Journal::inspect(&path)?, initialized);
        Ok(())
    }

    #[test]
    fn upstream_change_reassigns_transitive_dependents_and_preserves_disjoint_work() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let journal = Journal::open(dir.path())?;
        let first = snapshot("one", &[("layout", "old"), ("asset:light", "same")]);
        let tasks = vec![
            task("ramp", &[], &["layout"], 1),
            task("flippers", &["ramp"], &[], 1),
            task("inserts", &["flippers"], &[], 1),
            task("gi", &[], &["asset:light"], 1),
        ];
        let state = journal.initialize(tasks, &first)?;
        assert_eq!(state.tasks["flippers"].blocked_by, ["ramp"]);
        assert!(journal.claim("flippers", "worker", 10, 30).is_err());
        let ramp = journal.claim("ramp", "worker", 10, 30)?;
        let gi = journal.claim("gi", "worker", 10, 30)?;
        finish(&journal, "ramp", &ramp, 11)?;
        let flippers = journal.claim("flippers", "worker", 12, 30)?;
        finish(&journal, "flippers", &flippers, 13)?;
        let inserts = journal.claim("inserts", "worker", 14, 30)?;
        journal.submit(
            "inserts",
            inserts.token,
            "old",
            proposal("inserts", &inserts),
            15,
        )?;
        journal.validate_submission("inserts", inserts.token, true, 16)?;

        let updated = snapshot("two", &[("layout", "new"), ("asset:light", "same")]);
        assert_eq!(
            journal.refresh(&updated, 17)?,
            ["flippers", "inserts", "ramp"]
        );
        let state = journal.read()?;
        assert_eq!(state.tasks["ramp"].status, TaskStatus::Ready);
        assert_eq!(state.tasks["flippers"].status, TaskStatus::Blocked);
        assert_eq!(state.tasks["inserts"].status, TaskStatus::Blocked);
        assert_eq!(
            state.tasks["inserts"].attempts[0].status(),
            TaskStatus::Invalidated
        );
        assert!(journal.integrate("inserts", inserts.token, 18).is_err());
        finish(&journal, "gi", &gi, 18)?;
        let new_ramp = journal.claim("ramp", "worker", 18, 30)?;
        assert_eq!(new_ramp.attempt, 2);
        assert_eq!(new_ramp.base_revision, updated.revision);
        assert_eq!(new_ramp.input_digests["layout"], "new");
        assert_eq!(journal.read()?.tasks["gi"].status, TaskStatus::Integrated);
        Ok(())
    }

    #[test]
    fn missing_inputs_block_until_restored_and_rejected_attempt_consumes_retry() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let journal = Journal::open(dir.path())?;
        let initial = snapshot("one", &[("layout", "old")]);
        journal.initialize(vec![task("ramp", &[], &["layout"], 2)], &initial)?;
        let first = journal.claim("ramp", "worker", 10, 20)?;
        let mut bad = proposal("ramp", &first);
        bad.read_dependencies.clear();
        assert!(
            journal
                .submit("ramp", first.token, "wrong", bad, 11)
                .is_err()
        );
        journal.submit("ramp", first.token, "used", proposal("ramp", &first), 11)?;
        assert_eq!(
            journal.validate_submission("ramp", first.token, false, 12)?,
            TaskStatus::Rejected
        );
        let retry = journal.claim("ramp", "worker", 13, 20)?;
        assert_eq!(retry.attempt, 2);
        assert!(
            journal
                .submit("ramp", retry.token, "used", proposal("ramp", &retry), 13)
                .is_err()
        );
        assert_eq!(journal.refresh(&snapshot("two", &[]), 14)?, ["ramp"]);
        assert!(journal.claim("ramp", "worker", 15, 20).is_err());
        assert_eq!(journal.read()?.tasks["ramp"].missing_inputs, ["layout"]);
        assert_eq!(journal.refresh(&initial, 16)?, ["ramp"]);
        assert_eq!(journal.claim("ramp", "worker", 17, 20)?.attempt, 3);
        Ok(())
    }
    #[test]
    fn inspect_rejects_malformed_journal_fields() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let run = temp.path();
        let invalid = json!({
            "schema_version": 1,
            "revision": "bad\nrevision",
            "input_digests": {},
            "tasks": {},
            "last_token": 0,
        });
        std::fs::write(run.join("task-journal.json"), serde_json::to_vec(&invalid)?)?;
        assert!(Journal::inspect(run).is_err());

        let valid = json!({
            "schema_version": 1,
            "revision": "a".repeat(64),
            "input_digests": {"layout": "b".repeat(64)},
            "tasks": {},
            "last_token": 0,
        });
        std::fs::write(run.join("task-journal.json"), serde_json::to_vec(&valid)?)?;
        assert!(Journal::inspect(run).is_err());
        Ok(())
    }
}
