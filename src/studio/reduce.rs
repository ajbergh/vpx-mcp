//! Deterministic reduction of component device proposals into a layout.

use super::model::{Component, Proposal, Snapshot};
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const MAX_CHECKS: usize = 64;
const MAX_CHECK_BYTES: usize = 512;

/// Reduces component device sets into a normalized machine design JSON value.
///
/// Director-owned layout devices retain their original relative order.
/// Component devices follow in component-ID and device-ID order.
pub(crate) fn reduce(snapshot: &Snapshot, proposals: &[Proposal]) -> Result<Value> {
    require_digest(&snapshot.revision, "snapshot revision")?;

    let layout_bytes = serde_json::to_vec(&snapshot.layout)?;
    let machine = crate::design::parse(&layout_bytes)
        .context("snapshot layout is not a valid machine design")?;
    let manifest_component_ids = snapshot
        .manifest
        .components
        .keys()
        .cloned()
        .collect::<BTreeSet<_>>();
    let snapshot_component_ids = snapshot.components.keys().cloned().collect::<BTreeSet<_>>();
    if manifest_component_ids != snapshot_component_ids {
        bail!("snapshot component set does not match its manifest");
    }

    let mut proposal_by_component = BTreeMap::new();
    for proposal in proposals {
        if proposal.schema_version != 1 {
            bail!(
                "unsupported proposal schema_version {}",
                proposal.schema_version
            );
        }
        if proposal.task_id != proposal.owner {
            bail!("proposal owner must equal its component task_id");
        }
        if proposal.attempt == 0 {
            bail!("proposal attempt must be positive");
        }
        if proposal.checks.len() > MAX_CHECKS
            || proposal.assumptions.len() > MAX_CHECKS
            || proposal
                .checks
                .iter()
                .chain(&proposal.assumptions)
                .any(|check| check.len() > MAX_CHECK_BYTES || check.chars().any(char::is_control))
        {
            bail!("proposal check messages or assumptions exceed the supported bounds");
        }
        require_digest(&proposal.base_revision, "proposal base_revision")?;
        let component_id = proposal.task_id.as_str();
        if !snapshot.components.contains_key(component_id) {
            bail!("proposal names unknown component {component_id}");
        }
        if proposal_by_component
            .insert(component_id, proposal)
            .is_some()
        {
            bail!("more than one proposal targets component {component_id}");
        }
    }

    let mut all_devices = machine.devices.clone();
    let mut seen_ids = BTreeSet::new();
    let mut seen_native_names = BTreeMap::<String, String>::new();
    for device in &all_devices {
        register_device(device, "layout", &mut seen_ids, &mut seen_native_names)?;
    }

    for (component_id, component) in &snapshot.components {
        validate_component(component_id, component, snapshot)?;
        let devices = if let Some(proposal) = proposal_by_component.get(component_id.as_str()) {
            validate_proposal(component_id, component, proposal, snapshot)?
        } else {
            parse_component_devices(component_id, component)?
        };

        let mut component_devices = devices;
        component_devices.sort_by(|left, right| left.id().cmp(right.id()));
        for device in &component_devices {
            register_device(device, component_id, &mut seen_ids, &mut seen_native_names)?;
        }
        all_devices.extend(component_devices);
    }

    let mut reduced = snapshot.layout.clone();
    let object = reduced
        .as_object_mut()
        .context("snapshot layout must be a JSON object")?;
    object.insert("devices".to_owned(), serde_json::to_value(all_devices)?);
    crate::design::parse(&serde_json::to_vec(&reduced)?)
        .context("reduced design failed typed design validation")?;
    Ok(reduced)
}

fn validate_component(
    component_id: &str,
    component: &Component,
    snapshot: &Snapshot,
) -> Result<()> {
    if component.schema_version != 1 {
        bail!(
            "unsupported component {component_id} schema_version {}",
            component.schema_version
        );
    }

    let mut declared_reads = BTreeSet::new();
    for dependency in &component.reads {
        if !declared_reads.insert(dependency.as_str()) {
            bail!("component {component_id} declares duplicate read {dependency}");
        }
        if dependency == &format!("component:{component_id}") {
            bail!("component {component_id} cannot read its own digest");
        }
        if !snapshot.input_digests.contains_key(dependency) {
            bail!("component {component_id} reads missing dependency {dependency}");
        }
    }

    let key = format!("component:{component_id}");
    let digest = snapshot
        .input_digests
        .get(&key)
        .with_context(|| format!("snapshot is missing {key}"))?;
    require_digest(digest, &key)?;
    let devices = parse_component_devices(component_id, component)?;
    let declared = exact_id_set(&component.owns, component_id, "owns")?;
    let actual = devices
        .iter()
        .map(|device| device.id().to_owned())
        .collect::<BTreeSet<_>>();
    if declared != actual {
        bail!("component {component_id} owns must match its device IDs exactly");
    }
    Ok(())
}

fn validate_proposal(
    component_id: &str,
    component: &Component,
    proposal: &Proposal,
    snapshot: &Snapshot,
) -> Result<Vec<crate::strip::Device>> {
    let mut expected_reads = BTreeMap::new();
    for dependency in &component.reads {
        let digest = snapshot
            .input_digests
            .get(dependency)
            .with_context(|| format!("component {component_id} reads missing {dependency}"))?;
        require_digest(digest, dependency)?;
        expected_reads.insert(dependency.clone(), digest.clone());
    }
    let own_key = format!("component:{component_id}");
    let own_digest = snapshot
        .input_digests
        .get(&own_key)
        .with_context(|| format!("snapshot is missing {own_key}"))?;
    expected_reads.insert(own_key, own_digest.clone());
    if proposal.read_dependencies != expected_reads {
        bail!("proposal {component_id} read dependencies do not match the current declared reads");
    }

    let expected_owned = exact_id_set(&component.owns, component_id, "owns")?;
    let proposal_owned = exact_id_set(&proposal.owned_ids, component_id, "proposal owned_ids")?;
    if proposal_owned != expected_owned {
        bail!("proposal {component_id} owned_ids do not match component ownership");
    }

    validate_asset_claims(component_id, component, proposal, snapshot)?;

    let mut devices = Vec::with_capacity(proposal.changes.len());
    let mut changed_ids = BTreeSet::new();
    for value in &proposal.changes {
        let device: crate::strip::Device = serde_json::from_value(value.clone())
            .with_context(|| format!("proposal {component_id} has an invalid typed device"))?;
        if !changed_ids.insert(device.id().to_owned()) {
            bail!("proposal {component_id} repeats device ID {}", device.id());
        }
        devices.push(device);
    }
    if changed_ids != expected_owned {
        bail!("proposal {component_id} changes must match component ownership exactly");
    }
    Ok(devices)
}

fn validate_asset_claims(
    component_id: &str,
    component: &Component,
    proposal: &Proposal,
    snapshot: &Snapshot,
) -> Result<()> {
    let declared_assets = component
        .reads
        .iter()
        .filter_map(|key| key.strip_prefix("asset:"))
        .collect::<BTreeSet<_>>();
    for (asset_id, claimed_digest) in &proposal.asset_digests {
        if !declared_assets.contains(asset_id.as_str()) {
            bail!("proposal {component_id} claims unread asset {asset_id}");
        }
        let key = format!("asset:{asset_id}");
        let actual_digest = snapshot
            .input_digests
            .get(&key)
            .with_context(|| format!("snapshot is missing declared asset {asset_id}"))?;
        require_digest(claimed_digest, &format!("asset claim {asset_id}"))?;
        if claimed_digest != actual_digest {
            bail!("proposal {component_id} asset digest changed for {asset_id}");
        }
    }
    Ok(())
}

fn parse_component_devices(
    component_id: &str,
    component: &Component,
) -> Result<Vec<crate::strip::Device>> {
    component
        .devices
        .iter()
        .map(|value| {
            serde_json::from_value(value.clone())
                .with_context(|| format!("component {component_id} has an invalid typed device"))
        })
        .collect()
}

fn exact_id_set(values: &[String], component_id: &str, label: &str) -> Result<BTreeSet<String>> {
    let mut exact = BTreeSet::new();
    let mut folded = BTreeSet::new();
    for value in values {
        if value.trim().is_empty() || !exact.insert(value.clone()) {
            bail!("{label} for {component_id} contains an empty or duplicate ID");
        }
        if !folded.insert(value.to_lowercase()) {
            bail!("{label} for {component_id} contains a case-folded duplicate ID");
        }
    }
    Ok(exact)
}

fn register_device(
    device: &crate::strip::Device,
    owner: &str,
    seen_ids: &mut BTreeSet<String>,
    seen_native_names: &mut BTreeMap<String, String>,
) -> Result<()> {
    let id = device.id();
    if id.trim().is_empty() {
        bail!("{owner} contains a device with an empty ID");
    }
    if !seen_ids.insert(id.to_lowercase()) {
        bail!("device ID collision for {id}");
    }
    let native = crate::strip::native_name(id);
    let folded_native = native.to_lowercase();
    if let Some(previous) = seen_native_names.insert(folded_native, id.to_owned()) {
        bail!("device IDs {previous} and {id} collide as native name {native}");
    }
    Ok(())
}

fn require_digest(value: &str, label: &str) -> Result<()> {
    if value.len() != 64
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        bail!("{label} must be a lowercase SHA-256 digest");
    }
    Ok(())
}
