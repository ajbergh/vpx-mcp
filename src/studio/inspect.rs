//! Bounded read-only Studio workspace reports.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::ErrorKind,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, ensure};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{
    build::Published,
    journal::{Journal, JournalState, TaskRecord, TaskStatus},
    model::{Proposal, Snapshot},
    reduce, snapshot,
};

pub(crate) const DEFAULT_LIMIT: usize = 50;
const MAX_PAGE: usize = 100;
const MAX_DETAILS: usize = 16;
const MAX_PROPOSAL_BYTES: u64 = 64 * 1024;
const MAX_POINTER_BYTES: u64 = 8 * 1024;
const MANIFEST: &str = "studio.json";
const JOURNAL: &str = "task-journal.json";

#[derive(Debug, Copy, Clone, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum View {
    #[default]
    Status,
    Snapshot,
    Tasks,
    ValidateProposal,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum WorkspaceStatus {
    Ready,
    Incomplete,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum JournalStatus {
    Uninitialized,
    Current,
    Stale,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(tag = "view", rename_all = "snake_case")]
pub(crate) enum Report {
    Status {
        revision: String,
        status: WorkspaceStatus,
        total_inputs: usize,
        total_tasks: usize,
        journal_status: JournalStatus,
        journal_revision: Option<String>,
        state_counts: BTreeMap<&'static str, usize>,
        active_owners: Vec<String>,
        total_active_owners: usize,
        candidate: Option<Box<CandidateRecord>>,
    },
    Snapshot {
        revision: String,
        inputs: Vec<InputRow>,
        total: usize,
        next_offset: Option<usize>,
    },
    Tasks {
        revision: String,
        status: JournalStatus,
        journal_revision: Option<String>,
        tasks: Vec<TaskRow>,
        total: usize,
        next_offset: Option<usize>,
    },
    ValidateProposal {
        revision: String,
        owner: String,
        valid: bool,
        normalized_design_sha256: String,
    },
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct InputRow {
    key: String,
    sha256: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct TaskRow {
    id: String,
    owner: String,
    status: TaskStatus,
    attempts_used: u32,
    max_attempts: u32,
    blocked_by: Vec<String>,
    total_blocked_by: usize,
    missing_inputs: Vec<String>,
    total_missing_inputs: usize,
}

/// Information recorded by the static publication step. No candidate file is opened.
#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct CandidateRecord {
    evidence: &'static str,
    matches_snapshot: bool,
    #[serde(flatten)]
    publication: Published,
}

pub(crate) fn read(
    root: &Path,
    view: View,
    file: Option<&str>,
    offset: usize,
    limit: usize,
) -> Result<Report> {
    ensure!(
        (1..=MAX_PAGE).contains(&limit),
        "Studio page limit must be between 1 and {MAX_PAGE}"
    );
    if matches!(view, View::Status | View::ValidateProposal) {
        ensure!(
            offset == 0 && limit == DEFAULT_LIMIT,
            "pagination applies only to snapshot and tasks"
        );
    }
    if !matches!(view, View::ValidateProposal) {
        ensure!(
            file.is_none(),
            "proposal_file applies only to validate_proposal"
        );
    }
    let snapshot = snapshot::load(root, MANIFEST)?;
    match view {
        View::Status => status(root, snapshot),
        View::Snapshot => {
            let total = snapshot.input_digests.len();
            let inputs = snapshot
                .input_digests
                .into_iter()
                .skip(offset)
                .take(limit)
                .map(|(key, sha256)| InputRow { key, sha256 })
                .collect::<Vec<_>>();
            Ok(Report::Snapshot {
                revision: snapshot.revision,
                next_offset: next_offset(offset, inputs.len(), total),
                inputs,
                total,
            })
        }
        View::Tasks => tasks(root, snapshot, offset, limit),
        View::ValidateProposal => {
            let file = file.context("validate_proposal requires proposal_file")?;
            let bytes = snapshot::read_document(root, file, MAX_PROPOSAL_BYTES)?;
            let proposal: Proposal =
                serde_json::from_slice(&bytes).context("invalid Studio proposal JSON")?;
            let normalized = reduce::reduce(&snapshot, std::slice::from_ref(&proposal))?;
            Ok(Report::ValidateProposal {
                revision: snapshot.revision,
                owner: proposal.owner,
                valid: true,
                normalized_design_sha256: crate::change_plan::sha(&serde_json::to_vec_pretty(
                    &normalized,
                )?),
            })
        }
    }
}

fn status(root: &Path, snapshot: Snapshot) -> Result<Report> {
    let journal = optional_journal(root, &snapshot)?;
    let candidate = candidate_record(root, &snapshot)?;
    let now = unix_now()?;
    let mut state_counts = BTreeMap::new();
    let mut active_owners = BTreeSet::new();
    let mut total_tasks = 0;
    if let Some(state) = &journal {
        total_tasks = state.tasks.len();
        for task in state.tasks.values() {
            let status = effective_status(task, now);
            *state_counts.entry(status_name(status)).or_insert(0) += 1;
            if lease_in_progress(status) {
                active_owners.insert(task.spec.owner.clone());
            }
        }
    }
    let journal_status = journal_status(journal.as_ref(), &snapshot.revision);
    let workspace_status = if candidate
        .as_ref()
        .is_some_and(|record| record.matches_snapshot)
        && !matches!(journal_status, JournalStatus::Stale)
        && state_counts.get("integrated").copied().unwrap_or(0) == total_tasks
    {
        WorkspaceStatus::Ready
    } else {
        WorkspaceStatus::Incomplete
    };
    Ok(Report::Status {
        revision: snapshot.revision,
        status: workspace_status,
        total_inputs: snapshot.input_digests.len(),
        total_tasks,
        journal_status,
        journal_revision: journal.map(|state| state.revision),
        state_counts,
        total_active_owners: active_owners.len(),
        active_owners: active_owners.into_iter().take(MAX_PAGE).collect(),
        candidate: candidate.map(Box::new),
    })
}

fn tasks(root: &Path, snapshot: Snapshot, offset: usize, limit: usize) -> Result<Report> {
    let journal = optional_journal(root, &snapshot)?;
    let now = unix_now()?;
    let status = journal_status(journal.as_ref(), &snapshot.revision);
    let (rows, total, journal_revision) = match journal {
        Some(state) => {
            let total = state.tasks.len();
            let rows = state
                .tasks
                .into_iter()
                .skip(offset)
                .take(limit)
                .map(|(id, task)| TaskRow {
                    id,
                    status: effective_status(&task, now),
                    owner: task.spec.owner,
                    attempts_used: task.attempts_used,
                    max_attempts: task.spec.max_attempts,
                    total_blocked_by: task.blocked_by.len(),
                    blocked_by: task.blocked_by.into_iter().take(MAX_DETAILS).collect(),
                    total_missing_inputs: task.missing_inputs.len(),
                    missing_inputs: task.missing_inputs.into_iter().take(MAX_DETAILS).collect(),
                })
                .collect();
            (rows, total, Some(state.revision))
        }
        None => (Vec::new(), 0, None),
    };
    Ok(Report::Tasks {
        revision: snapshot.revision,
        status,
        journal_revision,
        next_offset: next_offset(offset, rows.len(), total),
        tasks: rows,
        total,
    })
}

fn next_offset(offset: usize, shown: usize, total: usize) -> Option<usize> {
    offset.checked_add(shown).filter(|next| *next < total)
}

fn optional_journal(root: &Path, snapshot: &Snapshot) -> Result<Option<JournalState>> {
    let run_root = root.join(&snapshot.manifest.run_root);
    if exists(&run_root.join(JOURNAL))? {
        let state = Journal::inspect(&run_root)?;
        ensure!(
            state.revision != snapshot.revision || state.input_digests == snapshot.input_digests,
            "Studio task journal revision digests do not match the current snapshot"
        );
        return Ok(Some(state));
    }
    Ok(None)
}

fn journal_status(journal: Option<&JournalState>, revision: &str) -> JournalStatus {
    match journal {
        Some(state) if state.revision == revision => JournalStatus::Current,
        Some(_) => JournalStatus::Stale,
        None => JournalStatus::Uninitialized,
    }
}

fn candidate_record(root: &Path, snapshot: &Snapshot) -> Result<Option<CandidateRecord>> {
    let relative = format!("{}/current.json", snapshot.manifest.run_root);
    if !exists(&root.join(&relative))? {
        return Ok(None);
    }
    let bytes = snapshot::read_document(root, &relative, MAX_POINTER_BYTES)?;
    let publication: Published =
        serde_json::from_slice(&bytes).context("invalid Studio current publication record")?;
    let valid_run = publication.run.starts_with("run-")
        && (5..=128).contains(&publication.run.len())
        && publication
            .run
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_');
    ensure!(
        publication.schema_version == 1 && valid_run,
        "invalid Studio current publication shape"
    );
    for digest in [
        &publication.snapshot_revision,
        &publication.normalized_design_sha256,
        &publication.semantic_snapshot_sha256,
        &publication.candidate_sha256,
        &publication.tool_sha256,
        &publication.receipt_sha256,
    ] {
        ensure!(
            digest.len() == 64
                && digest
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
            "invalid Studio current publication digest"
        );
    }
    Ok(Some(CandidateRecord {
        evidence: "publication_record",
        matches_snapshot: publication.snapshot_revision == snapshot.revision,
        publication,
    }))
}

fn exists(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn unix_now() -> Result<u64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

fn lease_in_progress(status: TaskStatus) -> bool {
    matches!(
        status,
        TaskStatus::Claimed | TaskStatus::Submitted | TaskStatus::Validated
    )
}

fn effective_status(task: &TaskRecord, now: u64) -> TaskStatus {
    if lease_in_progress(task.status)
        && task
            .attempts
            .last()
            .is_some_and(|attempt| attempt.lease.expires_at <= now)
    {
        return TaskStatus::Expired;
    }
    task.status
}

fn status_name(status: TaskStatus) -> &'static str {
    match status {
        TaskStatus::Blocked => "blocked",
        TaskStatus::Ready => "ready",
        TaskStatus::Claimed => "claimed",
        TaskStatus::Submitted => "submitted",
        TaskStatus::Validated => "validated",
        TaskStatus::Integrated => "integrated",
        TaskStatus::Rejected => "rejected",
        TaskStatus::Expired => "expired",
        TaskStatus::Invalidated => "invalidated",
    }
}
