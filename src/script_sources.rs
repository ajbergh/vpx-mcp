//! Exact script identities and the pinned players' top-level override search.
//! Only the table directory and operator-configured aliases may be probed.

use crate::{
    change_plan::{Fingerprint, fingerprint, sha},
    gamedata_records,
    project::{is_reparse, read_regular},
};
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Read},
    path::{Component, Path, PathBuf},
};

const MAX_SCRIPT: u64 = 8 * 1024 * 1024;
const MAX_GAMEDATA: u64 = 32 * 1024 * 1024;
const MAX_ENTRIES: usize = 10_000;
const MAX_ROOT_DEPTH: usize = 16;
const MAX_ROOT_SCRIPTS: usize = 2_048;
const MAX_ROOT_SCRIPT_BYTES: u64 = 64 * 1024 * 1024;
const RULESET: &str = "vpx-script-locator-v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    Windows,
    Linux,
    Macos,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub id: String,
    pub player_build: u32,
    pub platform: Platform,
    /// Alias defined by the operator in VPX_SCRIPT_ROOTS.
    pub application_root: Option<String>,
    /// The resolved 7328 preference directory, provided as a configured alias.
    pub preferences_root: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Embedded,
    TableName,
    FolderName,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Identity {
    pub sha256: String,
    pub bytes: usize,
    pub utf8: bool,
}

impl Identity {
    fn of(bytes: &[u8]) -> Self {
        Self {
            sha256: sha(bytes),
            bytes: bytes.len(),
            utf8: std::str::from_utf8(bytes).is_ok(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SelectedScript {
    pub origin: Origin,
    pub candidate_index: Option<usize>,
    pub location: Option<ScriptLocation>,
    pub identity: Identity,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScriptLocation {
    pub search_step: String,
    pub root_alias: Option<String>,
    pub relative_file: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum ProbeStatus {
    Present,
    Missing,
    ObservedEmpty,
    UnconfiguredRoot,
    MissingRoot,
    Inaccessible,
    Ambiguous,
    LimitExceeded,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Candidate {
    origin: Origin,
    search_step: String,
    root_alias: Option<String>,
    requested_filename: String,
    matched_filename: Option<String>,
    matched_subdirectory: Option<String>,
    /// Null means this observation is inventory only for the requested player.
    precedence: Option<usize>,
    status: ProbeStatus,
    identity: Option<Identity>,
    colliding_names: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct ScriptReport {
    pub schema_version: u32,
    pub ruleset: String,
    pub table: String,
    pub table_fingerprint: Fingerprint,
    pub profile: Profile,
    pub search_policy_sha256: String,
    pub inventory_sha256: String,
    pub embedded: Option<Identity>,
    pub candidates: Vec<Candidate>,
    pub root_evidence: Vec<ScriptRootEvidence>,
    pub selected: Option<SelectedScript>,
    pub coverage_complete: bool,
    pub issues: Vec<String>,
    pub sibling_table_count: Option<usize>,
    pub embedded_shadowed: bool,
    pub embedded_differs_from_selected: Option<bool>,
    pub conflicting_overrides: bool,
    pub shared_folder_override: bool,
    pub comparison: Option<ScriptComparison>,
    pub runtime_tested: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RootStatus {
    Observed,
    ObservedEmpty,
    Unconfigured,
    Missing,
    Unavailable,
    LimitExceeded,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScriptRootEvidence {
    pub role: String,
    pub alias: Option<String>,
    pub status: RootStatus,
    pub inventory_sha256: Option<String>,
    pub script_count: Option<usize>,
    pub total_bytes: Option<u64>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PreviousScripts {
    /// Optional for legacy clients. Omission leaves table drift unknown.
    pub table_sha256: Option<String>,
    /// Includes the locator ruleset, player profile and ordered search steps.
    pub search_policy_sha256: Option<String>,
    pub embedded_sha256: String,
    pub inventory_sha256: String,
    pub selected: SelectedScript,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct ScriptComparison {
    pub table_changed: Option<bool>,
    pub search_policy_changed: Option<bool>,
    pub embedded_changed: Option<bool>,
    pub inventory_changed: bool,
    pub effective_bytes_changed: Option<bool>,
    pub selection_changed: Option<bool>,
    pub shadowed_embedded_edit: Option<bool>,
}

impl ScriptReport {
    pub fn compare(&mut self, previous: PreviousScripts) -> Result<()> {
        if [
            &previous.embedded_sha256,
            &previous.inventory_sha256,
            &previous.selected.identity.sha256,
        ]
        .into_iter()
        .chain(previous.table_sha256.as_ref())
        .chain(previous.search_policy_sha256.as_ref())
        .any(|hash| !crate::project_provenance::is_sha256(hash))
        {
            bail!("Previous script identities must use lowercase SHA-256");
        }
        let embedded_changed = self
            .embedded
            .as_ref()
            .map(|embedded| embedded.sha256 != previous.embedded_sha256);
        let effective_bytes_changed = self
            .selected
            .as_ref()
            .map(|selected| selected.identity.sha256 != previous.selected.identity.sha256);
        let selection_changed = self.selected.as_ref().map(|selected| {
            selected.origin != previous.selected.origin
                || selected.location != previous.selected.location
        });
        self.comparison = Some(ScriptComparison {
            table_changed: previous
                .table_sha256
                .map(|hash| hash != self.table_fingerprint.sha256),
            search_policy_changed: previous
                .search_policy_sha256
                .map(|hash| hash != self.search_policy_sha256),
            embedded_changed,
            inventory_changed: self.inventory_sha256 != previous.inventory_sha256,
            effective_bytes_changed,
            selection_changed,
            shadowed_embedded_edit: embedded_changed
                .zip(effective_bytes_changed)
                .map(|(embedded, effective)| self.embedded_shadowed && embedded && !effective),
        });
        Ok(())
    }
}

pub struct Resolution {
    pub report: ScriptReport,
    pub selected_bytes: Option<Vec<u8>>,
}

impl Resolution {
    pub fn selected_text(&self) -> Result<String> {
        if !self.report.coverage_complete {
            bail!("Effective script inspection requires complete search evidence");
        }
        let selected = self
            .report
            .selected
            .as_ref()
            .context("No effective script was resolved")?;
        let bytes = self
            .selected_bytes
            .as_deref()
            .context("Effective script is unavailable")?;
        if bytes.contains(&0) {
            bail!("Effective script contains NUL bytes; text analysis is unsupported");
        }
        let data =
            if selected.origin != Origin::Embedded && self.report.profile.player_build == 7328 {
                bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes)
            } else {
                bytes
            };
        match std::str::from_utf8(data) {
            Ok(text) => Ok(text.to_owned()),
            Err(_)
                if selected.origin != Origin::Embedded
                    && self.report.profile.player_build == 7328 =>
            {
                const CP1252: [char; 32] = [
                    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}',
                    'Ž', '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›',
                    'œ', '\u{9d}', 'ž', 'Ÿ',
                ];
                Ok(data
                    .iter()
                    .map(|&byte| {
                        if (0x80..0xa0).contains(&byte) {
                            CP1252[usize::from(byte - 0x80)]
                        } else {
                            char::from(byte)
                        }
                    })
                    .collect())
            }
            Err(_) => Ok(data.iter().map(|&byte| char::from(byte)).collect()),
        }
    }
}

#[derive(Clone, Copy)]
enum Rules {
    Windows2051,
    Desktop7328,
    Unsupported,
}

impl Rules {
    fn for_profile(profile: &Profile) -> Self {
        match (profile.player_build, profile.platform) {
            (2051, Platform::Windows) => Self::Windows2051,
            (7328, _) => Self::Desktop7328,
            _ => Self::Unsupported,
        }
    }
}

#[derive(Debug, Default)]
pub struct ScriptRoots(BTreeMap<String, PathBuf>);

impl ScriptRoots {
    pub fn from_env() -> Result<Self> {
        let Some(value) = std::env::var_os("VPX_SCRIPT_ROOTS") else {
            return Ok(Self::default());
        };
        let value = value.to_str().context("VPX_SCRIPT_ROOTS must be Unicode")?;
        if value.len() > 16 * 1024 {
            bail!("VPX_SCRIPT_ROOTS exceeds the configuration size limit");
        }
        let roots: BTreeMap<String, PathBuf> = serde_json::from_str(value)
            .context("VPX_SCRIPT_ROOTS must map aliases to absolute directories")?;
        Self::from_map(roots)
    }

    pub(crate) fn from_map(roots: BTreeMap<String, PathBuf>) -> Result<Self> {
        if roots.len() > 16
            || roots
                .iter()
                .any(|(alias, path)| !valid_alias(alias) || !path.is_absolute())
        {
            bail!("VPX_SCRIPT_ROOTS permits up to 16 named absolute directories");
        }
        Ok(Self(roots))
    }

    pub(crate) fn clone_map(&self) -> BTreeMap<String, PathBuf> {
        self.0.clone()
    }
}

fn valid_alias(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

struct SearchStep<'a> {
    kind: &'static str,
    base: Option<&'a Path>,
    alias: Option<&'a str>,
    subdir: &'static str,
    origin: Origin,
    eligible: bool,
}

pub fn resolve(
    table: &Path,
    table_name: &str,
    profile: Profile,
    roots: &ScriptRoots,
) -> Result<Resolution> {
    let source = ScanSource::open(table)?;
    let result = source.resolve(table_name, profile, roots)?;
    source.verify()?;
    Ok(result)
}

/// A single table read shared by all scan profiles. Call verify after
/// rechecking the override inventories and before returning any evidence.
pub(crate) struct ScanSource<'a> {
    table: &'a Path,
    identity: Fingerprint,
    embedded: Option<Vec<u8>>,
}
impl<'a> ScanSource<'a> {
    pub(crate) fn open(table: &'a Path) -> Result<Self> {
        check_path(table, false)?;
        let metadata = fs::symlink_metadata(table)?;
        if !metadata.is_file() || metadata.len() > 16 * 1024 * 1024 * 1024 {
            bail!("Expected a bounded regular VPX file");
        }

        Ok(Self {
            table,
            identity: fingerprint(table)?,
            embedded: embedded_code(table).ok(),
        })
    }
    pub(crate) fn resolve(
        &self,
        table_name: &str,
        profile: Profile,
        roots: &ScriptRoots,
    ) -> Result<Resolution> {
        if !valid_alias(&profile.id)
            || [&profile.application_root, &profile.preferences_root]
                .into_iter()
                .flatten()
                .any(|alias| !valid_alias(alias))
            || table_name.len() > 1024
        {
            bail!("Invalid script profile ID, root alias or table path length");
        }
        check_path(self.table, false)?;
        inspect_sources(
            self.table,
            table_name,
            profile,
            roots,
            self.identity.clone(),
            self.embedded.clone(),
        )
    }
    pub(crate) fn verify(&self) -> Result<()> {
        check_path(self.table, false)?;
        if fingerprint(self.table)? != self.identity {
            bail!("Table changed during script inspection");
        }
        Ok(())
    }
}

// Recheck after the potentially long build validation. A previously missing
// higher-priority override is just as significant as changed selected bytes.
pub(crate) fn deployment_stable(table: &Path, roots: &ScriptRoots, report: &ScriptReport) -> bool {
    check_path(table, false).is_ok()
        && fs::symlink_metadata(table).is_ok_and(|metadata| {
            metadata.is_file() && metadata.len() == report.table_fingerprint.bytes
        })
        && inspect_sources(
            table,
            &report.table,
            report.profile.clone(),
            roots,
            report.table_fingerprint.clone(),
            embedded_code(table).ok(),
        )
        .is_ok_and(|current| {
            current.report.coverage_complete
                && current.report.inventory_sha256 == report.inventory_sha256
                && current.report.selected == report.selected
                && fingerprint(table).is_ok_and(|f| f == report.table_fingerprint)
        })
}

fn inspect_sources(
    table: &Path,
    table_name: &str,
    profile: Profile,
    roots: &ScriptRoots,
    table_fingerprint: Fingerprint,
    embedded_bytes: Option<Vec<u8>>,
) -> Result<Resolution> {
    let embedded = embedded_bytes.as_deref().map(Identity::of);
    let parent = table.parent().context("Missing table directory")?;
    let stem = table
        .file_stem()
        .and_then(|name| name.to_str())
        .context("Invalid table filename")?;
    let stem = format!("{stem}.vbs");
    let folder = parent
        .file_name()
        .and_then(|name| name.to_str())
        .map(|name| format!("{name}.vbs"));
    let rules = Rules::for_profile(&profile);

    let steps = search_steps(parent, &profile, roots, rules);
    let root_evidence = [
        ("application", profile.application_root.as_deref()),
        ("preferences", profile.preferences_root.as_deref()),
    ]
    .into_iter()
    .map(|(role, alias)| root_snapshot(roots, role, alias))
    .collect::<Vec<_>>();
    let policy: Vec<_> = steps
        .iter()
        .map(|step| (step.kind, step.alias, step.subdir, step.eligible))
        .collect();
    let search_policy_sha256 = sha(&serde_json::to_vec(&(RULESET, &profile, policy))?);
    let mut candidates = Vec::with_capacity(steps.len());
    let mut selected = None;
    let mut selected_bytes = None;
    let mut selection_blocked = false;
    let mut issues = BTreeSet::new();
    if matches!(rules, Rules::Unsupported) {
        issues.insert("unsupported_player_profile");
        selection_blocked = true;
    }
    if embedded.is_none() {
        issues.insert("embedded_code_unavailable");
    }
    for (index, step) in steps.iter().enumerate() {
        let requested = if step.origin == Origin::FolderName {
            folder.as_deref()
        } else {
            Some(stem.as_str())
        };
        let Some(requested) = requested else {
            continue;
        };
        let (candidate, bytes) = probe(step, requested, index, profile.platform);
        if step.eligible {
            if !candidate.colliding_names.is_empty() {
                issues.insert("case_collision");
            }
            match candidate.status {
                ProbeStatus::Missing | ProbeStatus::ObservedEmpty | ProbeStatus::Present => {}
                status => {
                    issues.insert(match status {
                        ProbeStatus::Ambiguous => "case_collision",
                        ProbeStatus::UnconfiguredRoot => "unconfigured_search_root",
                        ProbeStatus::MissingRoot => "missing_search_root",
                        ProbeStatus::LimitExceeded => "script_search_budget_exceeded",
                        _ => "inaccessible_candidate",
                    });
                    if selected.is_none() {
                        selection_blocked = true;
                    }
                }
            }
            if !selection_blocked
                && selected.is_none()
                && let Some(identity) = &candidate.identity
            {
                selected = Some(SelectedScript {
                    origin: candidate.origin,
                    candidate_index: Some(candidates.len()),
                    location: candidate
                        .matched_filename
                        .as_ref()
                        .map(|name| ScriptLocation {
                            search_step: candidate.search_step.clone(),
                            root_alias: candidate.root_alias.clone(),
                            relative_file: candidate.matched_subdirectory.as_ref().map_or_else(
                                || name.clone(),
                                |directory| format!("{directory}/{name}"),
                            ),
                        }),
                    identity: identity.clone(),
                });
                selected_bytes = bytes;
            }
        }
        candidates.push(candidate);
    }
    if !selection_blocked && selected.is_none() {
        selected = embedded.clone().map(|identity| SelectedScript {
            origin: Origin::Embedded,
            candidate_index: None,
            location: None,
            identity,
        });
        selected_bytes = embedded_bytes;
    }
    let siblings = sibling_tables(parent, table);
    let sibling_table_count = siblings.as_ref().map(Vec::len);
    let folder_override = candidates.iter().any(|row| {
        row.origin == Origin::FolderName && row.precedence.is_some() && row.identity.is_some()
    });
    if siblings.is_none() {
        issues.insert("sibling_inventory_incomplete");
    }
    let shared_folder_override =
        folder_override && sibling_table_count.is_some_and(|count| count > 0);
    let external_hashes: BTreeSet<_> = candidates
        .iter()
        .filter(|row| row.precedence.is_some())
        .filter_map(|row| row.identity.as_ref().map(|identity| &identity.sha256))
        .collect();
    let conflicting_overrides = external_hashes.len() > 1;
    let embedded_shadowed = selected
        .as_ref()
        .is_some_and(|value| value.origin != Origin::Embedded);
    let embedded_differs_from_selected = embedded
        .as_ref()
        .zip(selected.as_ref())
        .map(|(original, selected)| original != &selected.identity);
    // Only a folder override can affect other tables. Bind potential recipients
    // by name, so even a same-count replacement invalidates reviewed scope.
    let inventory_sha256 = if folder_override {
        sha(&serde_json::to_vec(&(
            &embedded,
            &candidates,
            &siblings,
            &root_evidence,
        ))?)
    } else {
        sha(&serde_json::to_vec(&(
            &embedded,
            &candidates,
            &root_evidence,
        ))?)
    };
    Ok(Resolution {
        report: ScriptReport {
            schema_version: 1,
            ruleset: RULESET.into(),
            table: table_name.replace('\\', "/"),
            table_fingerprint,
            profile,
            search_policy_sha256,
            inventory_sha256,
            embedded,
            candidates,
            root_evidence,
            selected,
            coverage_complete: issues.is_empty(),
            issues: issues.into_iter().map(str::to_owned).collect(),
            sibling_table_count,
            embedded_shadowed,
            embedded_differs_from_selected,
            conflicting_overrides,
            shared_folder_override,
            comparison: None,
            runtime_tested: false,
        },
        selected_bytes,
    })
}

fn root_snapshot(roots: &ScriptRoots, role: &str, alias: Option<&str>) -> ScriptRootEvidence {
    let mut evidence = ScriptRootEvidence {
        role: role.into(),
        alias: alias.map(str::to_owned),
        status: RootStatus::Unconfigured,
        inventory_sha256: None,
        script_count: None,
        total_bytes: None,
    };
    let Some(alias) = alias else {
        return evidence;
    };
    let Some(root) = roots.0.get(alias) else {
        return evidence;
    };
    match inventory_root_scripts(root) {
        Ok((inventory_sha256, script_count, total_bytes)) => {
            evidence.status = if script_count == 0 {
                RootStatus::ObservedEmpty
            } else {
                RootStatus::Observed
            };
            evidence.inventory_sha256 = Some(inventory_sha256);
            evidence.script_count = Some(script_count);
            evidence.total_bytes = Some(total_bytes);
        }
        Err(status) => {
            evidence.status = status;
        }
    }
    evidence
}

fn inventory_root_scripts(root: &Path) -> std::result::Result<(String, usize, u64), RootStatus> {
    let metadata = fs::symlink_metadata(root).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            RootStatus::Missing
        } else {
            RootStatus::Unavailable
        }
    })?;
    if is_reparse(&metadata) || !metadata.is_dir() || check_path(root, true).is_err() {
        return Err(RootStatus::Unavailable);
    }
    let mut rows = Vec::new();
    let mut entries_seen = 0usize;
    let mut total_bytes = 0u64;
    collect_root_scripts(
        root,
        root,
        0,
        &mut entries_seen,
        &mut total_bytes,
        &mut rows,
    )?;
    rows.sort_unstable_by(|left: &(String, usize, String), right| left.0.cmp(&right.0));
    let mut encoded = Vec::new();
    for (relative, bytes, digest) in &rows {
        encoded.extend_from_slice(relative.as_bytes());
        encoded.push(0);
        encoded.extend_from_slice(bytes.to_string().as_bytes());
        encoded.push(0);
        encoded.extend_from_slice(digest.as_bytes());
        encoded.push(b'\n');
    }
    Ok((sha(&encoded), rows.len(), total_bytes))
}

fn collect_root_scripts(
    root: &Path,
    directory: &Path,
    depth: usize,
    entries_seen: &mut usize,
    total_bytes: &mut u64,
    rows: &mut Vec<(String, usize, String)>,
) -> std::result::Result<(), RootStatus> {
    if depth > MAX_ROOT_DEPTH || check_path(directory, true).is_err() {
        return Err(if depth > MAX_ROOT_DEPTH {
            RootStatus::LimitExceeded
        } else {
            RootStatus::Unavailable
        });
    }
    let entries = fs::read_dir(directory).map_err(|_| RootStatus::Unavailable)?;
    for entry in entries {
        *entries_seen = entries_seen
            .checked_add(1)
            .ok_or(RootStatus::LimitExceeded)?;
        if *entries_seen > MAX_ENTRIES {
            return Err(RootStatus::LimitExceeded);
        }
        let entry = entry.map_err(|_| RootStatus::Unavailable)?;
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path).map_err(|_| RootStatus::Unavailable)?;
        if is_reparse(&metadata) {
            return Err(RootStatus::Unavailable);
        }
        if metadata.is_dir() {
            collect_root_scripts(root, &path, depth + 1, entries_seen, total_bytes, rows)?;
        } else if metadata.is_file()
            && path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("vbs"))
        {
            if metadata.len() > MAX_SCRIPT || rows.len() >= MAX_ROOT_SCRIPTS {
                return Err(RootStatus::LimitExceeded);
            }
            *total_bytes = total_bytes
                .checked_add(metadata.len())
                .ok_or(RootStatus::LimitExceeded)?;
            if *total_bytes > MAX_ROOT_SCRIPT_BYTES {
                return Err(RootStatus::LimitExceeded);
            }
            let bytes = read_regular(&path, MAX_SCRIPT).map_err(|_| RootStatus::Unavailable)?;
            let relative = path
                .strip_prefix(root)
                .map_err(|_| RootStatus::Unavailable)?
                .to_str()
                .ok_or(RootStatus::Unavailable)?
                .replace('\\', "/");
            rows.push((relative, bytes.len(), sha(&bytes)));
        }
    }
    Ok(())
}

fn search_steps<'a>(
    parent: &'a Path,
    profile: &'a Profile,
    roots: &'a ScriptRoots,
    rules: Rules,
) -> Vec<SearchStep<'a>> {
    let supported = !matches!(rules, Rules::Unsupported);
    let mut steps = vec![SearchStep {
        kind: "table_directory",
        base: Some(parent),
        alias: None,
        subdir: "",
        origin: Origin::TableName,
        eligible: supported,
    }];
    let application = profile.application_root.as_deref();
    let preferences = profile.preferences_root.as_deref();
    let locations: &[(&str, Option<&Path>, Option<&str>, &str)] = match rules {
        Rules::Windows2051 => &[(
            "application_scripts",
            lookup_root(roots, application),
            application,
            "scripts",
        )],
        Rules::Desktop7328 => &[
            ("table_user", Some(parent), None, "user"),
            ("table_scripts", Some(parent), None, "scripts"),
            (
                "application",
                lookup_root(roots, application),
                application,
                "",
            ),
            (
                "application_user",
                lookup_root(roots, application),
                application,
                "user",
            ),
            (
                "application_scripts",
                lookup_root(roots, application),
                application,
                "scripts",
            ),
            (
                "application_tables",
                lookup_root(roots, application),
                application,
                "tables",
            ),
            (
                "preferences",
                lookup_root(roots, preferences),
                preferences,
                "",
            ),
            (
                "preferences_user",
                lookup_root(roots, preferences),
                preferences,
                "user",
            ),
            (
                "preferences_scripts",
                lookup_root(roots, preferences),
                preferences,
                "scripts",
            ),
        ],
        Rules::Unsupported => &[],
    };
    for &(kind, base, alias, subdir) in locations {
        steps.push(SearchStep {
            kind,
            base,
            alias,
            subdir,
            origin: Origin::TableName,
            eligible: true,
        });
    }
    steps.push(SearchStep {
        kind: "folder_name",
        base: Some(parent),
        alias: None,
        subdir: "",
        origin: Origin::FolderName,
        eligible: matches!(rules, Rules::Desktop7328),
    });
    steps
}

fn lookup_root<'a>(roots: &'a ScriptRoots, alias: Option<&str>) -> Option<&'a Path> {
    alias
        .and_then(|alias| roots.0.get(alias))
        .map(PathBuf::as_path)
}

fn probe(
    step: &SearchStep<'_>,
    requested: &str,
    index: usize,
    platform: Platform,
) -> (Candidate, Option<Vec<u8>>) {
    let mut row = Candidate {
        origin: step.origin,
        search_step: step.kind.into(),
        root_alias: step.alias.map(str::to_owned),
        requested_filename: requested.into(),
        matched_filename: None,
        matched_subdirectory: None,
        precedence: step.eligible.then_some(index),
        status: ProbeStatus::Missing,
        identity: None,
        colliding_names: Vec::new(),
    };
    match load_candidate(step, requested, platform, &mut row) {
        Ok(bytes) => {
            row.identity = Some(Identity::of(&bytes));
            row.status = ProbeStatus::Present;
            (row, Some(bytes))
        }
        Err(status) => {
            row.status = status;
            (row, None)
        }
    }
}

fn load_candidate(
    step: &SearchStep<'_>,
    requested: &str,
    platform: Platform,
    row: &mut Candidate,
) -> std::result::Result<Vec<u8>, ProbeStatus> {
    let base = step.base.ok_or(ProbeStatus::UnconfiguredRoot)?;
    check_path(base, true).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            ProbeStatus::MissingRoot
        } else {
            ProbeStatus::Inaccessible
        }
    })?;
    let directory = if step.subdir.is_empty() {
        base.to_owned()
    } else {
        let names = matching_names(base, step.subdir, platform)?;
        let name = choose_name(names, step.subdir, platform, row)?;
        row.matched_subdirectory = name.clone().into_string().ok();
        base.join(name)
    };
    check_path(&directory, true).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            ProbeStatus::Missing
        } else {
            ProbeStatus::Inaccessible
        }
    })?;
    let names = matching_names(&directory, requested, platform)?;
    if names.is_empty() {
        let mut entries = fs::read_dir(&directory).map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                ProbeStatus::Missing
            } else {
                ProbeStatus::Inaccessible
            }
        })?;
        match entries.next() {
            None => return Err(ProbeStatus::ObservedEmpty),
            Some(Ok(_)) => {}
            Some(Err(_)) => return Err(ProbeStatus::Inaccessible),
        }
    }
    let name = choose_name(names, requested, platform, row)?;
    row.matched_filename = name.clone().into_string().ok();
    let path = directory.join(name);
    let metadata = fs::symlink_metadata(&path).map_err(|_| ProbeStatus::Inaccessible)?;
    if metadata.len() > MAX_SCRIPT {
        return Err(ProbeStatus::LimitExceeded);
    }
    let bytes = read_regular(&path, MAX_SCRIPT).map_err(|_| ProbeStatus::Inaccessible)?;
    if !read_regular(&path, MAX_SCRIPT).is_ok_and(|second| second == bytes) {
        return Err(ProbeStatus::Inaccessible);
    }
    Ok(bytes)
}

fn matching_names(
    directory: &Path,
    requested: &str,
    platform: Platform,
) -> std::result::Result<Vec<std::ffi::OsString>, ProbeStatus> {
    let folded = (platform == Platform::Windows).then(|| requested.to_lowercase());
    let mut matches = Vec::new();
    let entries = fs::read_dir(directory).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            ProbeStatus::Missing
        } else {
            ProbeStatus::Inaccessible
        }
    })?;
    for (index, entry) in entries.enumerate() {
        if index >= MAX_ENTRIES {
            return Err(ProbeStatus::LimitExceeded);
        }
        let entry = entry.map_err(|_| ProbeStatus::Inaccessible)?;
        let name = entry.file_name();
        if name.to_str().is_some_and(|name| {
            folded.as_ref().map_or_else(
                || name.eq_ignore_ascii_case(requested),
                |folded| name.to_lowercase() == *folded,
            )
        }) {
            matches.push(name);
            if matches.len() > 32 {
                return Err(ProbeStatus::LimitExceeded);
            }
        }
    }
    matches.sort_unstable();
    Ok(matches)
}

fn choose_name(
    mut matches: Vec<std::ffi::OsString>,
    requested: &str,
    platform: Platform,
    row: &mut Candidate,
) -> std::result::Result<std::ffi::OsString, ProbeStatus> {
    if matches.len() > 1 {
        row.colliding_names.extend(
            matches
                .iter()
                .filter_map(|name| name.to_str().map(str::to_owned)),
        );
        if platform != Platform::Windows {
            // The 7328 locator tests the exact path before scanning the directory.
            if let Some(exact) = matches.iter().position(|name| name == requested) {
                return Ok(matches.swap_remove(exact));
            }
        }
        return Err(ProbeStatus::Ambiguous);
    }
    matches.pop().ok_or(ProbeStatus::Missing)
}

pub(crate) fn check_path(path: &Path, directory: bool) -> io::Result<()> {
    if !path.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Expected an absolute authorized path",
        ));
    }
    let mut current = PathBuf::new();
    for part in path.components() {
        match part {
            Component::Prefix(_) | Component::RootDir => current.push(part),
            Component::Normal(_) => {
                current.push(part);
                let metadata = fs::symlink_metadata(&current)?;
                if is_reparse(&metadata) || (current != path || directory) && !metadata.is_dir() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "Script path contains a link or a non-directory ancestor",
                    ));
                }
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Invalid script path component",
                ));
            }
        }
    }
    Ok(())
}

pub(crate) fn embedded_code(path: &Path) -> Result<Vec<u8>> {
    let mut compound = cfb::open(path)?;
    let stream = compound.open_stream("/GameStg/GameData")?;
    let length = stream.len();
    if length > MAX_GAMEDATA {
        bail!("GameData exceeds script inventory size limit");
    }
    let mut bytes = Vec::new();
    stream.take(MAX_GAMEDATA + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != length {
        bail!("Incomplete GameData");
    }
    let records = gamedata_records::records(&bytes)?;
    let code =
        gamedata_records::unique(&records, b"CODE")?.context("GameData has no CODE record")?;
    let bytes = &bytes[code.payload.start + 4..code.payload.end];
    if bytes.len() as u64 > MAX_SCRIPT {
        bail!("Embedded script exceeds the size limit");
    }
    Ok(bytes.to_vec())
}

fn sibling_tables(parent: &Path, table: &Path) -> Option<Vec<String>> {
    let mut names = Vec::new();
    let table = dunce::canonicalize(table).ok()?;
    for (index, entry) in fs::read_dir(parent).ok()?.enumerate() {
        if index >= MAX_ENTRIES {
            return None;
        }
        let entry = entry.ok()?;
        let path = entry.path();
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("vpx"))
        {
            continue;
        }
        let metadata = fs::symlink_metadata(&path).ok()?;
        if is_reparse(&metadata) {
            return None;
        }
        if metadata.is_file() && path.file_name() != table.file_name() {
            names.push(entry.file_name().into_string().ok()?);
        }
    }
    names.sort_unstable();
    Some(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        _root: tempfile::TempDir,
        table: PathBuf,
        app: PathBuf,
        preferences: PathBuf,
        roots: ScriptRoots,
    }

    impl Fixture {
        fn new() -> Result<Self> {
            let root = tempfile::tempdir()?;
            let canonical = dunce::canonicalize(root.path())?;
            let folder = canonical.join("Variants");
            let app = canonical.join("app");
            let preferences = canonical.join("preferences");
            for path in [&folder, &app, &preferences] {
                fs::create_dir(path)?;
            }
            let table = folder.join("Example.vpx");
            vpin::vpx::new_minimal_vpx(&table)?;
            let roots = ScriptRoots(BTreeMap::from([
                ("app".into(), app.clone()),
                ("preferences".into(), preferences.clone()),
            ]));
            Ok(Self {
                _root: root,
                table,
                app,
                preferences,
                roots,
            })
        }

        fn resolve(&self, build: u32, platform: Platform) -> Result<ScriptReport> {
            let profile = Profile {
                id: "fixture".into(),
                player_build: build,
                platform,
                application_root: Some("app".into()),
                preferences_root: Some("preferences".into()),
            };
            Ok(resolve(&self.table, "Variants/Example.vpx", profile, &self.roots)?.report)
        }
    }

    #[test]
    fn pinned_precedence_exact_hashes_and_shared_fallback() -> Result<()> {
        let fixture = Fixture::new()?;
        let parent = fixture.table.parent().unwrap();
        let sibling = parent.join("Second.vpx");
        fs::copy(&fixture.table, sibling)?;
        let folder = parent.join("Variants.vbs");
        let adjacent = parent.join("Example.VBS");
        let preference = fixture.preferences.join("Example.vbs");
        let application = fixture.app.join("Scripts").join("Example.vbs");
        fs::create_dir(application.parent().unwrap())?;
        fs::write(&folder, b"' folder")?;
        let newer = fixture.resolve(7328, Platform::Linux)?;
        assert!(newer.coverage_complete && newer.shared_folder_override);
        assert_eq!(newer.selected.unwrap().origin, Origin::FolderName);
        assert_eq!(
            fixture
                .resolve(2051, Platform::Windows)?
                .selected
                .unwrap()
                .origin,
            Origin::Embedded
        );
        fs::write(&preference, b"' preference")?;
        let newer = fixture.resolve(7328, Platform::Linux)?;
        assert_eq!(
            newer.selected.unwrap().location.unwrap().search_step,
            "preferences"
        );
        fs::write(&application, b"\x80\r\n\n\r")?;
        let older = fixture.resolve(2051, Platform::Windows)?;
        let installed = older.selected.unwrap();
        assert_eq!(installed.identity.sha256, sha(b"\x80\r\n\n\r"));
        assert!(!installed.identity.utf8);
        fs::write(&adjacent, b"\x80\r\n\n\r")?;
        let older = fixture.resolve(2051, Platform::Windows)?;
        let local = older.selected.unwrap();
        assert_eq!(installed.identity, local.identity);
        assert_ne!(installed.location, local.location);
        assert!(!older.conflicting_overrides);
        fs::write(&adjacent, b"")?;
        let newer = fixture.resolve(7328, Platform::Linux)?;
        assert!(newer.conflicting_overrides && newer.embedded_shadowed);
        assert_eq!(newer.embedded_differs_from_selected, Some(false));
        assert_eq!(newer.selected.unwrap().identity.bytes, 0);
        fs::remove_file(adjacent)?;
        let newer = fixture.resolve(7328, Platform::Linux)?;
        assert_eq!(
            newer.selected.unwrap().location.unwrap().search_step,
            "application_scripts"
        );
        Ok(())
    }

    #[test]
    fn folder_scope_and_profile_drift_are_distinct_from_script_changes() -> Result<()> {
        let fixture = Fixture::new()?;
        let parent = fixture.table.parent().unwrap();
        fs::write(parent.join("Variants.vbs"), b"' shared")?;
        let first = fixture.resolve(7328, Platform::Windows)?;
        assert!(deployment_stable(&fixture.table, &fixture.roots, &first));
        let sibling = parent.join("Other.vpx");
        fs::copy(&fixture.table, &sibling)?;
        assert!(!deployment_stable(&fixture.table, &fixture.roots, &first));
        let second = fixture.resolve(7328, Platform::Windows)?;
        assert_ne!(first.inventory_sha256, second.inventory_sha256);
        fs::rename(sibling, parent.join("Different.vpx"))?;
        let mut third = fixture.resolve(7328, Platform::Linux)?;
        assert_ne!(second.inventory_sha256, third.inventory_sha256);
        fs::write(parent.join("Example.vbs"), b"' shared")?;
        assert!(!deployment_stable(&fixture.table, &fixture.roots, &third));
        let legacy = serde_json::json!({
            "embedded_sha256": second.embedded.unwrap().sha256,
            "selected": second.selected.unwrap(),
            "inventory_sha256": second.inventory_sha256,
        });
        third.compare(serde_json::from_value(legacy.clone())?)?;
        assert_eq!(third.comparison.as_ref().unwrap().table_changed, None);
        let mut previous: PreviousScripts = serde_json::from_value(legacy)?;
        previous.table_sha256 = Some(second.table_fingerprint.sha256);
        previous.search_policy_sha256 = Some(second.search_policy_sha256);
        third.compare(previous)?;
        let change = third.comparison.unwrap();
        assert_eq!(change.table_changed, Some(false));
        assert_eq!(change.search_policy_changed, Some(true));
        assert_eq!(change.effective_bytes_changed, Some(false));
        assert!(change.inventory_changed);
        Ok(())
    }

    #[test]
    fn incomplete_and_unknown_search_is_explicit() -> Result<()> {
        let fixture = Fixture::new()?;
        let unsupported = fixture.resolve(2051, Platform::Linux)?;
        assert!(!unsupported.coverage_complete && unsupported.selected.is_none());
        assert!(unsupported.embedded.is_some());
        fs::remove_dir(&fixture.preferences)?;
        let incomplete = fixture.resolve(7328, Platform::Linux)?;
        assert!(!incomplete.coverage_complete && incomplete.selected.is_none());
        assert!(
            incomplete
                .issues
                .iter()
                .any(|code| code == "missing_search_root")
        );
        let sidecar = fixture.table.with_extension("vbs");
        fs::create_dir(&sidecar)?;
        let blocked = fixture.resolve(7328, Platform::Linux)?;
        assert!(
            blocked
                .issues
                .iter()
                .any(|code| code == "inaccessible_candidate")
        );
        assert!(blocked.selected.is_none());
        Ok(())
    }

    #[test]
    fn empty_script_roots_are_distinct_from_unconfigured_roots() -> Result<()> {
        let fixture = Fixture::new()?;
        let observed_empty = fixture.resolve(7328, Platform::Windows)?;
        let application = observed_empty
            .candidates
            .iter()
            .find(|candidate| candidate.search_step == "application")
            .context("application search step is missing")?;
        assert_eq!(application.status, ProbeStatus::ObservedEmpty);
        assert!(observed_empty.coverage_complete);

        let unconfigured = resolve(
            &fixture.table,
            "Variants/Example.vpx",
            Profile {
                id: "fixture".into(),
                player_build: 7328,
                platform: Platform::Windows,
                application_root: Some("app".into()),
                preferences_root: Some("preferences".into()),
            },
            &ScriptRoots::default(),
        )?
        .report;
        assert!(!unconfigured.coverage_complete);
        assert!(
            unconfigured
                .issues
                .iter()
                .any(|issue| issue == "unconfigured_search_root")
        );
        Ok(())
    }

    #[test]
    fn shadowed_embedded_edits_retain_distinct_exact_code_identity() -> Result<()> {
        let fixture = Fixture::new()?;
        let external = fixture.table.with_extension("vbs");
        fs::write(&external, b"' installed script\r\n")?;
        let initial = fixture.resolve(7328, Platform::Windows)?;
        let previous = PreviousScripts {
            table_sha256: Some(initial.table_fingerprint.sha256),
            search_policy_sha256: Some(initial.search_policy_sha256),
            embedded_sha256: initial.embedded.unwrap().sha256,
            inventory_sha256: initial.inventory_sha256,
            selected: initial.selected.unwrap(),
        };
        let new_code = b"' ==== PAD: inert conversion marker \xe9\r\n";
        let mut changed = vpin::vpx::read(&fixture.table)?;
        changed.gamedata.code = new_code.as_slice().into();
        vpin::vpx::write(&fixture.table, &changed)?;
        let mut current = fixture.resolve(7328, Platform::Windows)?;
        assert_eq!(current.embedded.as_ref().unwrap().sha256, sha(new_code));
        assert!(!current.embedded.as_ref().unwrap().utf8);
        assert!(current.coverage_complete);
        current.compare(previous)?;
        let comparison = current.comparison.unwrap();
        assert_eq!(comparison.table_changed, Some(true));
        assert_eq!(comparison.search_policy_changed, Some(false));
        assert_eq!(comparison.shadowed_embedded_edit, Some(true));
        assert_eq!(comparison.effective_bytes_changed, Some(false));
        assert_eq!(comparison.selection_changed, Some(false));
        assert!(comparison.inventory_changed);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn linked_sibling_leaves_folder_scope_incomplete() -> Result<()> {
        let fixture = Fixture::new()?;
        std::os::unix::fs::symlink(&fixture.table, fixture.table.with_file_name("Alias.vpx"))?;
        let report = fixture.resolve(7328, Platform::Linux)?;
        assert!(!report.coverage_complete);
        assert!(
            report
                .issues
                .iter()
                .any(|issue| issue == "sibling_inventory_incomplete")
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn refuses_linked_candidates_and_reports_case_collisions() -> Result<()> {
        let fixture = Fixture::new()?;
        let primary = fixture.table.with_extension("vbs");
        let other = fixture.table.with_file_name("EXAMPLE.VBS");
        fs::write(&primary, b"one")?;
        fs::write(&other, b"two")?;
        let newer = fixture.resolve(7328, Platform::Linux)?;
        assert!(!newer.coverage_complete);
        assert_eq!(newer.selected.unwrap().identity.sha256, sha(b"one"));
        let windows = fixture.resolve(7328, Platform::Windows)?;
        assert!(windows.selected.is_none());
        fs::remove_file(&primary)?;
        fs::remove_file(other)?;
        let outside = tempfile::NamedTempFile::new()?;
        std::os::unix::fs::symlink(outside.path(), &primary)?;
        let blocked = fixture.resolve(7328, Platform::Linux)?;
        assert!(!blocked.coverage_complete && blocked.selected.is_none());
        assert!(blocked.candidates[0].identity.is_none());
        Ok(())
    }
}
