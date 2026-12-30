use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};

use super::{
    build::Published,
    graph::TaskSpec,
    journal::{Journal, JournalState, TaskStatus},
    model::{Proposal, Snapshot},
    reduce, snapshot,
};

const MANIFEST: &str = "studio.json";

pub(crate) fn run(args: Vec<OsString>) -> Result<String> {
    let mut args = args.into_iter();
    let action = text_arg(args.next(), "task operation")?;
    let root = PathBuf::from(args.next().context("Studio project root is required")?);
    let operands = args
        .map(|arg| {
            arg.into_string()
                .map_err(|_| anyhow::anyhow!("task operand is not Unicode"))
        })
        .collect::<Result<Vec<_>>>()?;
    if !matches!(
        (action.as_str(), operands.len()),
        ("init" | "refresh" | "status" | "proposals", 0)
            | ("claim", 3)
            | ("submit", 4)
            | ("validate" | "integrate", 2)
    ) {
        bail!(
            "usage: --studio tasks <init|status|claim|submit|validate|proposals|integrate|refresh> <root> [operands]"
        );
    }
    let input = snapshot::load(&root, MANIFEST)?;
    let run = root.join(&input.manifest.run_root);
    if action == "status" && operands.is_empty() {
        return Ok(serde_json::to_string_pretty(&status(&Journal::inspect(
            &run,
        )?))?);
    }
    if action == "proposals" && operands.is_empty() {
        let proposals = proposals(&Journal::inspect(&run)?);
        reduce::reduce(&input, &proposals)?;
        return Ok(serde_json::to_string_pretty(&proposals)?);
    }

    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let journal = Journal::open(&run)?;
    let report = match (action.as_str(), operands.as_slice()) {
        ("init", []) => status(&journal.initialize(task_specs(&input), &input)?),
        ("refresh", []) => json!({"reassigned": journal.refresh(&input, now)?}),
        ("claim", [task, worker, seconds]) => {
            let seconds: u64 = seconds
                .parse()
                .context("lease duration must be an integer")?;
            ensure!(
                (1..=3600).contains(&seconds),
                "lease duration must be 1..=3600 seconds"
            );
            journal.refresh(&input, now)?;
            let mut lease = serde_json::to_value(journal.claim(task, worker, now, seconds)?)?;
            lease["owner"] = json!(task);
            lease
        }
        ("submit", [task, token, submission, file]) => {
            let proposal: Proposal =
                serde_json::from_slice(&snapshot::read_document(&root, file, 1024 * 1024)?)?;
            journal.refresh(&input, now)?;
            serde_json::to_value(journal.submit(
                task,
                token_value(token)?,
                submission,
                proposal,
                now,
            )?)?
        }
        ("validate", [task, token]) => {
            journal.refresh(&input, now)?;
            let state = journal.read_at(now)?;
            let token = token_value(token)?;
            let proposal = submitted(&state, task, token)?;
            match reduce::reduce(&input, &[proposal]) {
                Ok(_) => {
                    serde_json::to_value(journal.validate_submission(task, token, true, now)?)?
                }
                Err(error) => {
                    journal.validate_submission(task, token, false, now)?;
                    return Err(error.context(format!("proposal for {task} was rejected")));
                }
            }
        }
        ("integrate", [task, token]) => {
            journal.refresh(&input, now)?;
            let state = journal.read()?;
            verify_publication(&root, &input, &proposals(&state))?;
            serde_json::to_value(journal.integrate(task, token_value(token)?, now)?)?
        }
        _ => bail!(
            "usage: --studio tasks <init|status|claim|submit|validate|proposals|integrate|refresh> <root> [operands]"
        ),
    };
    Ok(serde_json::to_string_pretty(&report)?)
}

fn task_specs(input: &Snapshot) -> Vec<TaskSpec> {
    input
        .components
        .iter()
        .map(|(id, component)| {
            let mut inputs = component.reads.clone();
            inputs.push(format!("component:{id}"));
            TaskSpec {
                id: id.clone(),
                owner: id.clone(),
                dependencies: component
                    .reads
                    .iter()
                    .filter_map(|key| key.strip_prefix("component:").map(str::to_owned))
                    .collect(),
                inputs,
                max_attempts: 3,
            }
        })
        .collect()
}

pub(crate) fn status(state: &JournalState) -> Value {
    let tasks: Vec<_> = state.tasks.values().map(|task| {
        let lease = task.attempts.last().filter(|_| task.attempts_used > 0).map(|attempt| &attempt.lease);
        json!({
            "id": task.spec.id, "owner": task.spec.owner, "state": task.status,
            "attempts_used": task.attempts_used, "blocked_by": task.blocked_by,
            "missing_inputs": task.missing_inputs,
            "worker": lease.map(|lease| &lease.worker), "lease_expiry": lease.map(|lease| lease.expires_at),
        })
    }).collect();
    json!({"schema_version": 1, "revision": state.revision, "tasks": tasks})
}

fn proposals(state: &JournalState) -> Vec<Proposal> {
    state
        .tasks
        .values()
        .filter(|task| matches!(task.status, TaskStatus::Validated | TaskStatus::Integrated))
        .filter_map(|task| {
            task.attempts
                .last()?
                .submission
                .as_ref()
                .map(|value| value.proposal.clone())
        })
        .collect()
}

fn submitted(state: &JournalState, id: &str, token: u64) -> Result<Proposal> {
    let task = state.tasks.get(id).context("Studio task does not exist")?;
    let attempt = task.attempts.last().context("Studio task has no claim")?;
    ensure!(
        attempt.lease.token == token && task.status == TaskStatus::Submitted,
        "Studio task is not submitted with this token"
    );
    Ok(attempt
        .submission
        .as_ref()
        .context("Studio task has no submission")?
        .proposal
        .clone())
}

fn verify_publication(root: &Path, input: &Snapshot, proposals: &[Proposal]) -> Result<()> {
    let pointer = format!("{}/current.json", input.manifest.run_root);
    let published: Published =
        serde_json::from_slice(&snapshot::read_document(root, &pointer, 16 * 1024)?)?;
    let normalized = serde_json::to_vec_pretty(&reduce::reduce(input, proposals)?)?;
    ensure!(
        published.schema_version == 1
            && published.snapshot_revision == input.revision
            && published.normalized_design_sha256 == crate::change_plan::sha(&normalized),
        "current candidate does not match the validated proposals and snapshot"
    );
    let name = crate::project::safe_relative_path(&published.run, "published Studio run")?;
    ensure!(
        name.components().count() == 1,
        "published Studio run must be a single name"
    );
    let candidate = format!(
        "{}/revisions/{}/build/candidate.vpx",
        input.manifest.run_root, published.run
    );
    let bytes = snapshot::read_document(root, &candidate, 128 * 1024 * 1024)?;
    ensure!(
        crate::change_plan::sha(&bytes) == published.candidate_sha256,
        "current candidate contents differ from the publication record"
    );
    Ok(())
}

fn text_arg(arg: Option<OsString>, label: &str) -> Result<String> {
    arg.with_context(|| format!("missing {label}"))?
        .into_string()
        .map_err(|_| anyhow::anyhow!("{label} is not Unicode"))
}

fn token_value(token: &str) -> Result<u64> {
    token.parse().context("fencing token must be an integer")
}
