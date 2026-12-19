//! Reviewed collection append and canonical replacement. Never rewrite other
//! collection streams or script, and do not infer runtime event semantics.
use crate::{
    apply_plan,
    change_plan::{self, Fingerprint, PlanValidation},
    structured_audit::{self, AuditQuery, ScriptParseStatus},
    table_plan,
    workspace::Workspace,
};
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use vpin::vpx::{
    self,
    collection::{self, Collection},
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    pub name: String,
    pub items: Vec<String>,
    pub fire_events: bool,
    pub stop_single_events: bool,
    pub group_elements: bool,
}
impl Spec {
    fn native(&self) -> Collection {
        Collection {
            name: self.name.clone(),
            items: self.items.clone(),
            fire_events: self.fire_events,
            stop_single_events: self.stop_single_events,
            group_elements: self.group_elements,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub expected_source_sha256: String,
    /// Omit to append; otherwise replace the exact old ordered collection.
    #[serde(default)]
    pub expected_collection: Option<Spec>,
    pub collection: Spec,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub schema_version: u32,
    pub operation: String,
    pub plan_id: String,
    pub source_path: String,
    pub source: Fingerprint,
    pub edit: Edit,
    pub index: usize,
    pub version: u32,
    pub original_count: u32,
    pub proposed_count: u32,
    pub original_stream_sha256: Option<String>,
    pub proposed_stream_sha256: String,
    pub original_gamedata_sha256: String,
    pub proposed_gamedata_sha256: String,
    pub apply_enabled: bool,
}
pub(crate) fn stream_path(index: usize) -> PathBuf {
    PathBuf::from(std::path::MAIN_SEPARATOR_STR)
        .join("GameStg")
        .join(format!("Collection{index}"))
}
fn raw_collection(path: &Path, index: usize) -> Result<Vec<u8>> {
    let mut c = cfb::open(path)?;
    let mut bytes = Vec::new();
    c.open_stream(stream_path(index))?.read_to_end(&mut bytes)?;
    Ok(bytes)
}
fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 31
        && s.as_bytes()[0].is_ascii_alphabetic()
        && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}
fn validate_spec(s: &Spec) -> Result<()> {
    if !valid_name(&s.name) || s.items.len() > 1024 || s.items.iter().any(|n| !valid_name(n)) {
        bail!("Invalid collection or member names/count");
    }
    let mut seen = HashSet::new();
    if s.items.iter().any(|n| !seen.insert(n.to_ascii_lowercase())) {
        bail!("Duplicate collection member");
    }
    if s.stop_single_events && !s.fire_events {
        bail!("Suppressing single events requires collection events enabled");
    }
    Ok(())
}
pub(crate) fn generate(s: &Spec) -> Result<Vec<u8>> {
    validate_spec(s)?;
    let native = s.native();
    let raw = collection::write(&native);
    if collection::read(&raw)? != native {
        bail!("Generated collection readback mismatch");
    }
    Ok(raw)
}
pub fn plan(path: &Path, relative: &str, e: &Edit) -> Result<Plan> {
    let source = change_plan::fingerprint(path)?;
    if source.sha256 != e.expected_source_sha256 {
        bail!("Source fingerprint mismatch");
    }
    let mut f = vpx::open(path)?;
    let version = f.read_version()?.u32();
    if version != 1072 && version != 1080 {
        bail!("Unsupported collection authoring format");
    }
    let d = f.read_gamedata()?;
    if d.locked.unwrap_or(0) & 1 != 0 {
        bail!("Table editor-locked");
    }
    // Membership order and event flags affect script behavior. No claim
    // that lexical analysis can prove absence of dynamic references.
    if !d.code.string.trim().is_empty() {
        bail!("Initial collection authoring requires an empty script");
    }
    let count = d.collections_size;
    if count >= 10000 || d.gameitems_size >= 10000 {
        bail!("Catalog exceeds authoring limits");
    }
    let all = f.read_collections()?;
    let items = f.read_gameitems()?;
    if all.len() != count as usize || items.len() != d.gameitems_size as usize {
        bail!("Catalog count mismatch");
    }
    let new = generate(&e.collection)?;
    if items
        .iter()
        .any(|i| i.name().eq_ignore_ascii_case(&e.collection.name))
    {
        bail!("Collection name collides with object");
    }
    for name in &e.collection.items {
        let mut found = items.iter().filter(|i| i.name().eq_ignore_ascii_case(name));
        let item = found.next().context("Collection member missing")?;
        if found.next().is_some() || item.name() != name || item.is_locked() != Some(false) {
            bail!("Member identity ambiguous, case mismatch or locked");
        }
    }
    let (raw, streams) = apply_plan::snapshot(path)?;
    let prefix = PathBuf::from(std::path::MAIN_SEPARATOR_STR).join("GameStg");
    let slots = streams
        .keys()
        .filter(|p| {
            p.parent() == Some(prefix.as_path())
                && p.file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.to_ascii_lowercase().starts_with("collection"))
        })
        .count();
    if slots != all.len() || (0..all.len()).any(|i| !streams.contains_key(&stream_path(i))) {
        bail!("Noncanonical collection stream slots");
    }
    let mut names = HashSet::new();
    if all
        .iter()
        .any(|c| !names.insert(c.name.to_ascii_lowercase()))
    {
        bail!("Ambiguous collection catalog names");
    }
    let (index, old_hash, proposed) = if let Some(old) = &e.expected_collection {
        if old.name != e.collection.name || old == &e.collection {
            bail!("Collection rename or no-op refused");
        }
        let index = all
            .iter()
            .position(|c| c.name == old.name)
            .context("Exact original collection absent")?;
        if all[index] != old.native() {
            bail!("Stored collection differs from expected spec");
        }
        let old_raw = raw_collection(path, index)?;
        if old_raw != generate(old)? {
            bail!("Noncanonical target collection; unknown data will not be discarded");
        }
        // Removing a member changes editor grouping too; respect locks on
        // all previous members, including those not in the proposed list.
        for n in &old.items {
            let mut found = items.iter().filter(|i| i.name().eq_ignore_ascii_case(n));
            let item = found.next().context("Original member missing")?;
            if found.next().is_some() || item.name() != n || item.is_locked() != Some(false) {
                bail!("Original member ambiguous or locked");
            }
        }
        (index, Some(change_plan::sha(&old_raw)), count)
    } else {
        if all
            .iter()
            .any(|c| c.name.eq_ignore_ascii_case(&e.collection.name))
        {
            bail!("Collection name already exists");
        }
        (all.len(), None, count + 1)
    };
    let expected = table_plan::patch_u32(&raw, b"SCOL", count, proposed)?;
    let mut p = Plan {
        schema_version: 1,
        operation: if old_hash.is_some() {
            "preview_collection_replace"
        } else {
            "preview_collection_append"
        }
        .into(),
        plan_id: String::new(),
        source_path: relative.into(),
        source,
        edit: e.clone(),
        index,
        version,
        original_count: count,
        proposed_count: proposed,
        original_stream_sha256: old_hash,
        proposed_stream_sha256: change_plan::sha(&new),
        original_gamedata_sha256: change_plan::sha(&raw),
        proposed_gamedata_sha256: change_plan::sha(&expected),
        apply_enabled: false,
    };
    let mut bytes = b"vpx-mcp-collection-edit-v1\0".to_vec();
    bytes.extend(serde_json::to_vec(&p)?);
    p.plan_id = change_plan::sha(&bytes);
    if change_plan::fingerprint(path)? != p.source {
        bail!("Source changed during planning");
    }
    Ok(p)
}
pub fn validate_plan(path: &Path, relative: &str, p: &Plan) -> Result<PlanValidation> {
    let rebuilt = plan(path, relative, &p.edit)?;
    if &rebuilt != p {
        bail!("Collection plan differs from recomputed preview");
    }
    Ok(PlanValidation {
        schema_version: 1,
        plan_id: rebuilt.plan_id,
        source: rebuilt.source,
        status: "matches_current_source_preview_only".into(),
        apply_enabled: false,
    })
}
pub(crate) fn matches_plan(path: &Path, p: &Plan) -> Result<bool> {
    let mut f = vpx::open(path)?;
    if f.read_version()?.u32() != p.version
        || f.read_gamedata()?.collections_size != p.proposed_count
    {
        return Ok(false);
    }
    let all = f.read_collections()?;
    let (raw, _) = apply_plan::snapshot(path)?;
    Ok(all.len() == p.proposed_count as usize
        && all.get(p.index) == Some(&p.edit.collection.native())
        && change_plan::sha(&raw) == p.proposed_gamedata_sha256
        && change_plan::sha(&raw_collection(path, p.index)?) == p.proposed_stream_sha256)
}
pub(crate) fn apply(
    source_root: &Path,
    output_root: &Path,
    name: &str,
    p: &Plan,
    before_publish: impl FnOnce(&Fingerprint) -> Result<()>,
) -> Result<serde_json::Value> {
    let source = Workspace::new(source_root)?.resolve(&p.source_path)?;
    let root = apply_plan::output_directory(source_root, output_root)?;
    let target = apply_plan::output_path(&root, name)?;
    validate_plan(&source, &p.source_path, p)?;
    apply_plan::require_mac(&source)?;
    let mut stage = tempfile::Builder::new()
        .prefix(".vpx-mcp-stage-")
        .suffix(".vpx")
        .tempfile_in(&root)?;
    {
        let mut input = File::open(&source)?;
        io::copy(&mut input, stage.as_file_mut())?;
        stage.as_file_mut().flush()?;
    }
    if change_plan::fingerprint(stage.path())? != p.source {
        bail!("Staging source mismatch");
    }
    let (raw, mut streams) = apply_plan::snapshot(stage.path())?;
    if change_plan::sha(&raw) != p.original_gamedata_sha256 {
        bail!("GameData hash mismatch");
    }
    let expected = table_plan::patch_u32(&raw, b"SCOL", p.original_count, p.proposed_count)?;
    let new = generate(&p.edit.collection)?;
    if change_plan::sha(&new) != p.proposed_stream_sha256
        || change_plan::sha(&expected) != p.proposed_gamedata_sha256
    {
        bail!("Proposed collection bytes differ");
    }
    let slot = stream_path(p.index);
    let old = streams.remove(&slot);
    if old.as_ref().map(|(_, h)| h) != p.original_stream_sha256.as_ref() {
        bail!("Original collection stream mismatch");
    }
    {
        let mut c = cfb::open_rw(stage.path())?;
        if p.original_count != p.proposed_count {
            c.create_stream("/GameStg/GameData")?.write_all(&expected)?;
        }
        if old.is_some() {
            c.create_stream(&slot)?.write_all(&new)?;
        } else {
            c.create_new_stream(&slot)?.write_all(&new)?;
        }
        c.flush()?;
    }
    let mac = vpx::open(stage.path())?.compute_mac()?;
    {
        let mut c = cfb::open_rw(stage.path())?;
        c.create_stream("/GameStg/MAC")?.write_all(&mac)?;
        c.flush()?;
    }
    apply_plan::require_mac(stage.path())?;
    let (after, mut other) = apply_plan::snapshot(stage.path())?;
    if other.remove(&slot) != Some((new.len() as u64, change_plan::sha(&new)))
        || other != streams
        || after != expected
        || !matches_plan(stage.path(), p)?
    {
        bail!("Unexpected collection publication changes");
    }
    let audit = structured_audit::audit(
        stage.path(),
        &AuditQuery {
            limit: Some(1),
            ..Default::default()
        },
    )?;
    if audit.script_parse_status == ScriptParseStatus::ParserErrorReported {
        bail!("Staged script parser error");
    }
    stage.as_file().sync_all()?;
    let output = change_plan::fingerprint(stage.path())?;
    if change_plan::fingerprint(&source)? != p.source {
        bail!("Source changed before publication");
    }
    before_publish(&output)?;
    stage
        .persist_noclobber(&target)
        .map_err(|e| e.error)
        .context("Cannot publish without overwrite")?;
    Ok(
        serde_json::json!({"schema_version":1,"operation":if old.is_some(){"collection_replace"}else{"collection_append"},
        "plan_id":p.plan_id,"output_name":name,"source":p.source,"output":output,"index":p.index,
        "collection":p.edit.collection,"new_collection_count":p.proposed_count,
        "unchanged_other_streams":streams.len(),"script_unchanged":true,"source_unchanged":true,
        "mac_verified":true,"runtime_tested":false}),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    use vpin::vpx::gameitem::{GameItemEnum, flipper::Flipper};
    #[test]
    fn append_and_replace_collection_preserves_unrelated_bytes() -> Result<()> {
        let src = tempfile::tempdir()?;
        let out = tempfile::tempdir()?;
        let next = tempfile::tempdir()?;
        let path = src.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut t = vpx::read(&path)?;
        for name in ["Left", "Right"] {
            let mut v = Flipper::default();
            v.name = name.into();
            t.add_game_item(GameItemEnum::Flipper(v));
        }
        vpx::write(&path, &t)?;
        let before = change_plan::fingerprint(&path)?;
        let s = Spec {
            name: "Flippers".into(),
            items: vec!["Left".into()],
            fire_events: false,
            stop_single_events: false,
            group_elements: false,
        };
        let mut e = Edit {
            expected_source_sha256: before.sha256.clone(),
            expected_collection: None,
            collection: s.clone(),
        };
        e.collection.items.push("Missing".into());
        assert!(plan(&path, "source.vpx", &e).is_err());
        e.collection = s.clone();
        let p = plan(&path, "source.vpx", &e)?;
        apply(src.path(), out.path(), "first.vpx", &p, |_| Ok(()))?;
        let first = out.path().join("first.vpx");
        assert!(matches_plan(&first, &p)?);
        let fp = change_plan::fingerprint(&first)?;
        e.expected_source_sha256 = fp.sha256.clone();
        assert!(plan(&first, "first.vpx", &e).is_err());
        e.expected_collection = Some(s);
        e.collection.items = vec!["Right".into(), "Left".into()];
        e.collection.fire_events = true;
        let q = plan(&first, "first.vpx", &e)?;
        let mut bad = q.clone();
        bad.index += 1;
        assert!(validate_plan(&first, "first.vpx", &bad).is_err());
        apply(out.path(), next.path(), "second.vpx", &q, |_| Ok(()))?;
        let second = next.path().join("second.vpx");
        assert!(matches_plan(&second, &q)?);
        let (a, mut x) = apply_plan::snapshot(&first)?;
        let (b, mut y) = apply_plan::snapshot(&second)?;
        x.remove(&stream_path(0));
        y.remove(&stream_path(0));
        assert_eq!(a, b);
        assert_eq!(x, y);
        assert_eq!(change_plan::fingerprint(&path)?, before);
        assert_eq!(change_plan::fingerprint(&first)?, fp);
        Ok(())
    }
}
