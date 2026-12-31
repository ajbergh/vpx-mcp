//! Bounded, deterministic task dependency graph for Studio proposals.
//!
//! This module validates task identities and dependencies without filesystem
//! access. It deliberately does not implement claims, leases, or task state.

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const MAX_TASKS: usize = 4096;
const MAX_REFERENCES: usize = 32_768;
const MAX_ATTEMPTS: u32 = 32;
const MAX_ID_BYTES: usize = 64;
const MAX_INPUT_KEY_BYTES: usize = 256;

/// One proposed unit of work and the inputs/task results it reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskSpec {
    pub id: String,
    pub owner: String,
    #[serde(default)]
    pub dependencies: Vec<String>,
    #[serde(default)]
    pub inputs: Vec<String>,
    pub max_attempts: u32,
}

/// Validate canonical task and owner IDs, references, bounds, and acyclicity.
pub fn validate(tasks: &[TaskSpec]) -> Result<()> {
    if tasks.is_empty() {
        bail!("task graph must contain at least one task");
    }
    if tasks.len() > MAX_TASKS {
        bail!("task graph exceeds the {MAX_TASKS}-task limit");
    }

    let mut by_id = BTreeMap::new();
    let mut total_references = 0usize;
    for (index, task) in tasks.iter().enumerate() {
        validate_id(&task.id, "task ID")?;
        validate_id(&task.owner, "owner ID")?;
        if by_id.insert(task.id.as_str(), index).is_some() {
            bail!("duplicate task ID {:?}", task.id);
        }
        if task.max_attempts == 0 || task.max_attempts > MAX_ATTEMPTS {
            bail!(
                "task {:?} max_attempts must be between 1 and {MAX_ATTEMPTS}",
                task.id
            );
        }
        total_references = total_references
            .checked_add(task.dependencies.len())
            .and_then(|sum| sum.checked_add(task.inputs.len()))
            .ok_or_else(|| anyhow::anyhow!("task graph reference count overflow"))?;
        if total_references > MAX_REFERENCES {
            bail!("task graph exceeds the {MAX_REFERENCES}-reference limit");
        }

        let mut dependencies = BTreeSet::new();
        for dependency in &task.dependencies {
            validate_id(dependency, "dependency task ID")?;
            if dependency == &task.id {
                bail!("task {:?} cannot depend on itself", task.id);
            }
            if !dependencies.insert(dependency.as_str()) {
                bail!("task {:?} repeats dependency {:?}", task.id, dependency);
            }
        }

        let mut inputs = BTreeSet::new();
        for input in &task.inputs {
            validate_input_key(input)?;
            if !inputs.insert(input.as_str()) {
                bail!("task {:?} repeats input key {:?}", task.id, input);
            }
        }
    }

    let mut reverse_edges: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut remaining_dependencies: BTreeMap<&str, usize> = BTreeMap::new();
    for task in tasks {
        remaining_dependencies.insert(&task.id, task.dependencies.len());
        for dependency in &task.dependencies {
            if !by_id.contains_key(dependency.as_str()) {
                bail!(
                    "task {:?} depends on missing task {:?}",
                    task.id,
                    dependency
                );
            }
            reverse_edges
                .entry(dependency.as_str())
                .or_default()
                .push(&task.id);
        }
    }

    let mut ready = remaining_dependencies
        .iter()
        .filter_map(|(id, count)| (*count == 0).then_some(*id))
        .collect::<BTreeSet<_>>();
    let mut visited = 0usize;
    while let Some(id) = ready.pop_first() {
        visited += 1;
        if let Some(dependents) = reverse_edges.get(id) {
            for dependent in dependents {
                let count = remaining_dependencies
                    .get_mut(dependent)
                    .expect("reverse edge has a known dependent");
                *count -= 1;
                if *count == 0 {
                    ready.insert(dependent);
                }
            }
        }
    }
    if visited != tasks.len() {
        bail!("task graph contains a dependency cycle");
    }
    Ok(())
}

/// Return sorted distinct dependencies that have not yet been integrated.
/// An empty result means this task is ready, assuming the graph was validated.
pub fn ready_or_blocked(task: &TaskSpec, integrated: &BTreeSet<String>) -> Vec<String> {
    task.dependencies
        .iter()
        .filter(|dependency| !integrated.contains(*dependency))
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Return tasks that read changed inputs, plus all transitive dependents.
pub fn affected(tasks: &[TaskSpec], changed_inputs: &BTreeSet<String>) -> BTreeSet<String> {
    let mut reverse_edges: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut affected = BTreeSet::new();
    for task in tasks {
        if task
            .inputs
            .iter()
            .any(|input| changed_inputs.contains(input))
        {
            affected.insert(task.id.clone());
        }
        for dependency in &task.dependencies {
            reverse_edges
                .entry(dependency.as_str())
                .or_default()
                .push(&task.id);
        }
    }

    let mut pending = affected.iter().cloned().collect::<VecDeque<_>>();
    while let Some(changed_task) = pending.pop_front() {
        if let Some(dependents) = reverse_edges.get(changed_task.as_str()) {
            for dependent in dependents {
                if affected.insert((*dependent).to_owned()) {
                    pending.push_back((*dependent).to_owned());
                }
            }
        }
    }
    affected
}

fn validate_id(id: &str, label: &str) -> Result<()> {
    let bytes = id.as_bytes();
    if bytes.is_empty()
        || bytes.len() > MAX_ID_BYTES
        || !bytes[0].is_ascii_lowercase()
        || !bytes
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"._-".contains(byte))
    {
        bail!(
            "{label} must be canonical ASCII lowercase, start with a letter, and contain only lowercase letters, digits, '.', '_' or '-' (max {MAX_ID_BYTES} bytes)"
        );
    }
    Ok(())
}

fn validate_input_key(key: &str) -> Result<()> {
    let bytes = key.as_bytes();
    if bytes.is_empty()
        || bytes.len() > MAX_INPUT_KEY_BYTES
        || !bytes[0].is_ascii_alphanumeric()
        || !bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._:-".contains(byte))
    {
        bail!(
            "input key must be bounded ASCII and contain only letters, digits, '.', '_', ':' or '-'"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn task(id: &str, dependencies: &[&str], inputs: &[&str]) -> TaskSpec {
        TaskSpec {
            id: id.to_owned(),
            owner: "worker_a".to_owned(),
            dependencies: dependencies
                .iter()
                .map(|value| (*value).to_owned())
                .collect(),
            inputs: inputs.iter().map(|value| (*value).to_owned()).collect(),
            max_attempts: 3,
        }
    }

    #[test]
    fn strict_deserialization_rejects_unknown_fields() {
        let parsed = serde_json::from_value::<TaskSpec>(json!({
            "id": "layout",
            "owner": "director",
            "dependencies": [],
            "inputs": ["layout"],
            "max_attempts": 3,
            "extra": true
        }));
        assert!(parsed.is_err());
    }

    #[test]
    fn validates_a_deterministic_dag_and_rejects_bad_references() -> Result<()> {
        let tasks = vec![
            task("assemble", &["ramp", "art"], &["layout"]),
            task("art", &[], &["asset:playfield"]),
            task("ramp", &[], &["layout"]),
        ];
        validate(&tasks)?;

        assert!(validate(&[task("same", &[], &[]), task("same", &[], &[])]).is_err());
        assert!(validate(&[task("self", &["self"], &[])]).is_err());
        assert!(validate(&[task("child", &["absent"], &[])]).is_err());
        assert!(
            validate(&[
                task("first", &["second"], &[]),
                task("second", &["first"], &[]),
            ])
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn rejects_noncanonical_ids_duplicate_refs_and_unbounded_attempts() {
        assert!(validate(&[task("UPPER", &[], &[])]).is_err());
        assert!(
            validate(
                &[task("worker", &[], &[])]
                    .into_iter()
                    .map(|mut item| {
                        item.owner = "bad owner".to_owned();
                        item
                    })
                    .collect::<Vec<_>>()
            )
            .is_err()
        );
        assert!(validate(&[task("task", &["root", "root"], &[]), task("root", &[], &[])]).is_err());
        assert!(validate(&[task("task", &[], &["layout", "layout"])]).is_err());
        let mut attempts = task("task", &[], &[]);
        attempts.max_attempts = MAX_ATTEMPTS + 1;
        assert!(validate(&[attempts]).is_err());
    }

    #[test]
    fn returns_sorted_outstanding_tasks_and_transitive_input_impact() -> Result<()> {
        let tasks = vec![
            task("mesh", &["ramp"], &["layout"]),
            task("qa", &["mesh", "art"], &["scenario:shot"]),
            task("art", &[], &["asset:texture"]),
            task("ramp", &[], &["layout"]),
        ];
        validate(&tasks)?;

        let blocked = ready_or_blocked(&tasks[1], &BTreeSet::from(["art".to_owned()]));
        assert_eq!(blocked, vec!["mesh"]);
        assert!(ready_or_blocked(&tasks[2], &BTreeSet::new()).is_empty());

        let affected = affected(&tasks, &BTreeSet::from(["asset:texture".to_owned()]));
        assert_eq!(
            affected,
            BTreeSet::from(["art".to_owned(), "qa".to_owned()])
        );
        Ok(())
    }

    #[test]
    fn rejects_graph_bounds_and_invalid_input_keys() {
        let too_many = (0..=MAX_TASKS)
            .map(|index| task(&format!("task{index}"), &[], &[]))
            .collect::<Vec<_>>();
        assert!(validate(&too_many).is_err());
        assert!(validate(&[task("task", &[], &["bad input"])]).is_err());
    }
}
