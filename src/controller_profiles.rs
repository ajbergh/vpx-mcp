//! Bundled controller-profile knowledge (C4 / §6.3 of the conversion workflow).
//!
//! A profile states which controller object a system uses, what its switch,
//! driver and lamp ranges are and which script API vocabulary it accepts. Only
//! profiles with a cited source are bundled; a profile is never a device
//! inventory, and a missing range means the `device-range` rule does not run.
//!
//! Profiles may also carry optional emulator facts: a `switch_matrix` with
//! cited system semantics, a `rest_switches` list naming switches that rest in
//! a known state (trough, EOS, ...) rather than being playfield inputs, and
//! `signature_notes` for callbacks/helpers. Every fact records its citation so
//! an unsourced detail is left out instead of guessed.
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Profiles shipped in the binary, by id.
const BUNDLED: [(&str, &str); 1] = [(
    "spike3-acdc-087",
    include_str!("../data/controller-profiles/spike3-acdc-087.json"),
)];

/// Optional local profile files (not bundled): one file path or a list of
/// files/directories of `*.json` profiles. External profiles carry no ROM
/// contents and are validated by the same contract as bundled profiles.
const EXTERNAL_PROFILE_ENV: &str = "VPX_CONTROLLER_PROFILE";
const EXTERNAL_PROFILES_ENV: &str = "VPX_CONTROLLER_PROFILES";
const MAX_PROFILE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_EXTERNAL_PROFILES: usize = 64;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
pub struct Range {
    pub low: u32,
    pub high: u32,
}

impl Range {
    pub fn contains(&self, value: u32) -> bool {
        (self.low..=self.high).contains(&value)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Ranges {
    /// Switch range `[low, high]`, absent when no source documents it.
    #[serde(default)]
    pub switch: Option<[u32; 2]>,
    #[serde(default)]
    pub driver: Option<[u32; 2]>,
    #[serde(default)]
    pub lamp: Option<[u32; 2]>,
}

impl Ranges {
    /// The range for one device kind, when the profile documents it.
    pub fn for_kind(&self, kind: &str) -> Option<Range> {
        let pair = match kind {
            "switch" => self.switch,
            "driver" => self.driver,
            "lamp" => self.lamp,
            _ => None,
        }?;
        Some(Range {
            low: pair[0],
            high: pair[1],
        })
    }
}

/// One switch-matrix position with its cited semantics.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SwitchMatrixEntry {
    /// Controller API switch number.
    pub number: u32,
    /// Role in the switch matrix, for example `eos` or `trough`.
    #[serde(default)]
    pub role: String,
    /// Polarity/active state when a source states it; empty when unknown.
    #[serde(default)]
    pub polarity: String,
    /// Cited note, for example a `spike2.vbs` number or `core.vbs` callback.
    #[serde(default)]
    pub note: String,
    /// Citation for this entry; empty means the profile's `sources` cover it.
    #[serde(default)]
    pub source: String,
}

/// Per-system switch-matrix knowledge and cited notes.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SwitchMatrix {
    /// System the matrix describes, for example `spike3`.
    #[serde(default)]
    pub system: String,
    /// Citations for the matrix notes; empty means the profile's `sources`.
    #[serde(default)]
    pub sources: Vec<String>,
    /// Cited notes that are not attached to one number, for example
    /// `spike2.vbs` switch numbers or `core.vbs` callbacks. A note whose source
    /// is missing should say so explicitly.
    #[serde(default)]
    pub notes: String,
    /// Numbered matrix positions.
    #[serde(default)]
    pub entries: Vec<SwitchMatrixEntry>,
}

/// A switch that rests in a known state (trough, EOS, ...), not a playfield
/// input the script should treat as a normal switch.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RestSwitch {
    /// Controller API switch number.
    pub number: u32,
    /// Role at rest, for example `trough` or `eos`.
    pub role: String,
    /// Optional documented expected state, for example `true`, `false`,
    /// `active-high` or `active-low`. Empty when no source states it.
    #[serde(default)]
    pub polarity: String,
    /// Optional cited detail.
    #[serde(default)]
    pub note: String,
    /// Citation for this entry; empty means the profile's `sources` cover it.
    #[serde(default)]
    pub source: String,
}

/// A callback/helper signature note carried by a profile.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SignatureNote {
    /// Callback or helper name, for example `SolAutoPlunger`.
    pub name: String,
    /// Signature, for example `(p, e)`.
    pub signature: String,
    /// `callback` or `helper` when known.
    #[serde(default)]
    pub kind: String,
    /// Cited note.
    #[serde(default)]
    pub note: String,
    /// Citation for this note; empty means the profile's `sources` cover it.
    #[serde(default)]
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ControllerProfile {
    pub schema_version: u32,
    /// Profile id, for example `spike3-acdc-087`.
    pub id: String,
    /// Emulated system, for example `spike3`.
    pub system: String,
    /// ROM names the profile applies to.
    #[serde(default)]
    pub rom_family: Vec<String>,
    /// Controller object the system uses.
    pub controller: String,
    /// Script API vocabulary, see `vpx_extract_script_symbols --profile`.
    pub api_profile: String,
    #[serde(default)]
    pub ranges: Ranges,
    /// Manual reference prefixes, for example `SW`, `DR`, `LP`.
    #[serde(default)]
    pub manual_prefixes: BTreeMap<String, String>,
    /// Optional per-system switch-matrix knowledge and cited notes.
    #[serde(default)]
    pub switch_matrix: Option<SwitchMatrix>,
    /// Switches that rest in a known state rather than acting as playfield
    /// inputs; used by the conversion and device-map audits.
    #[serde(default)]
    pub rest_switches: Vec<RestSwitch>,
    /// Optional callback/helper signature notes.
    #[serde(default)]
    pub signature_notes: Vec<SignatureNote>,
    /// Cited sources; a profile without one is refused.
    pub sources: Vec<String>,
    #[serde(default)]
    pub notes: String,
}

impl ControllerProfile {
    /// The rest-state entry for a switch number, when the profile documents it.
    pub fn rest_switch(&self, number: u32) -> Option<&RestSwitch> {
        self.rest_switches
            .iter()
            .find(|entry| entry.number == number)
    }

    /// The switch-matrix entry for a switch number, when the profile documents it.
    pub fn matrix_entry(&self, number: u32) -> Option<&SwitchMatrixEntry> {
        self.switch_matrix
            .as_ref()?
            .entries
            .iter()
            .find(|entry| entry.number == number)
    }

    /// Rest-state knowledge for a switch number, from `rest_switches` or a
    /// rest-role `switch_matrix` entry. Polarity and note are carried when
    /// documented.
    pub fn rest_state(&self, number: u32) -> Option<RestState<'_>> {
        let matrix = self.matrix_entry(number);
        if let Some(entry) = self.rest_switch(number) {
            let note = if !entry.note.trim().is_empty() {
                entry.note.as_str()
            } else {
                matrix.map(|entry| entry.note.as_str()).unwrap_or("")
            };
            let polarity = if !entry.polarity.trim().is_empty() {
                entry.polarity.as_str()
            } else {
                matrix.map(|entry| entry.polarity.as_str()).unwrap_or("")
            };
            return Some(RestState {
                role: entry.role.as_str(),
                note,
                polarity,
            });
        }
        let entry = matrix?;
        rest_role(&entry.role).then_some(RestState {
            role: entry.role.as_str(),
            note: entry.note.as_str(),
            polarity: entry.polarity.as_str(),
        })
    }

    /// True when the profile carries any rest-state switch knowledge.
    pub fn has_rest_states(&self) -> bool {
        !self.rest_switches.is_empty()
            || self
                .switch_matrix
                .as_ref()
                .is_some_and(|matrix| matrix.entries.iter().any(|entry| rest_role(&entry.role)))
    }
}

/// Rest-state semantics carried by one profile for one switch number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RestState<'a> {
    pub role: &'a str,
    pub note: &'a str,
    pub polarity: &'a str,
}

fn rest_role(role: &str) -> bool {
    let role = role.trim().to_ascii_lowercase();
    role == "eos" || role == "trough" || role.starts_with("rest")
}

/// Parses and checks one profile.
pub fn parse(text: &str) -> Result<ControllerProfile> {
    let profile: ControllerProfile =
        serde_json::from_str(text).context("Profile is not a controller profile")?;
    validate(&profile)?;
    Ok(profile)
}

fn validate(profile: &ControllerProfile) -> Result<()> {
    if profile.schema_version != 1 {
        bail!("Profile {} has an unsupported schema_version", profile.id);
    }
    if profile.id.trim().is_empty() || profile.id.chars().count() > 64 {
        bail!("Profile id must contain 1–64 characters");
    }
    for (label, value) in [
        ("system", &profile.system),
        ("controller", &profile.controller),
        ("api_profile", &profile.api_profile),
    ] {
        if value.trim().is_empty() {
            bail!("Profile {} has an empty {label}", profile.id);
        }
    }
    if profile
        .rom_family
        .iter()
        .any(|family| family.trim().is_empty())
    {
        bail!("Profile {} has an empty rom_family entry", profile.id);
    }
    if profile.sources.is_empty()
        || profile
            .sources
            .iter()
            .any(|source| source.trim().is_empty())
    {
        bail!(
            "Profile {} cites no source; only profiles with a cited source are bundled",
            profile.id
        );
    }
    for (kind, pair) in [
        ("switch", profile.ranges.switch),
        ("driver", profile.ranges.driver),
        ("lamp", profile.ranges.lamp),
    ] {
        if let Some([low, high]) = pair
            && low > high
        {
            bail!("Profile {} has an inverted {kind} range", profile.id);
        }
    }
    if let Some(matrix) = &profile.switch_matrix {
        if !matrix.system.trim().is_empty()
            && !matrix
                .system
                .trim()
                .eq_ignore_ascii_case(profile.system.trim())
        {
            bail!(
                "Profile {} switch_matrix.system '{}' does not match the profile system '{}'",
                profile.id,
                matrix.system,
                profile.system
            );
        }
        if matrix.sources.iter().any(|source| source.trim().is_empty()) {
            bail!(
                "Profile {} switch_matrix has an empty source citation",
                profile.id
            );
        }
        let mut matrix_numbers = std::collections::BTreeSet::new();
        for entry in &matrix.entries {
            if entry.role.trim().is_empty()
                && entry.note.trim().is_empty()
                && entry.polarity.trim().is_empty()
            {
                bail!(
                    "Profile {} switch_matrix entry {} has no role, polarity or note",
                    profile.id,
                    entry.number
                );
            }
            if !matrix_numbers.insert(entry.number) {
                bail!(
                    "Profile {} lists switch_matrix entry {} more than once",
                    profile.id,
                    entry.number
                );
            }
            if (!entry.polarity.is_empty() && entry.polarity.trim().is_empty())
                || (!entry.note.is_empty() && entry.note.trim().is_empty())
                || (!entry.source.is_empty() && entry.source.trim().is_empty())
            {
                bail!(
                    "Profile {} switch_matrix entry {} has a whitespace-only field",
                    profile.id,
                    entry.number
                );
            }
        }
    }
    let mut rest_numbers = std::collections::BTreeSet::new();
    for entry in &profile.rest_switches {
        if entry.role.trim().is_empty() {
            bail!(
                "Profile {} rest switch {} has no role",
                profile.id,
                entry.number
            );
        }
        if !rest_numbers.insert(entry.number) {
            bail!(
                "Profile {} lists rest switch {} more than once",
                profile.id,
                entry.number
            );
        }
        if (!entry.polarity.is_empty() && entry.polarity.trim().is_empty())
            || (!entry.note.is_empty() && entry.note.trim().is_empty())
            || (!entry.source.is_empty() && entry.source.trim().is_empty())
        {
            bail!(
                "Profile {} rest switch {} has a whitespace-only field",
                profile.id,
                entry.number
            );
        }
    }
    let mut signature_names = std::collections::BTreeSet::new();
    for note in &profile.signature_notes {
        if note.name.trim().is_empty() || note.signature.trim().is_empty() {
            bail!(
                "Profile {} has a signature note without a name or signature",
                profile.id
            );
        }
        if !signature_names.insert(note.name.trim().to_ascii_lowercase()) {
            bail!(
                "Profile {} lists signature note '{}' more than once",
                profile.id,
                note.name
            );
        }
        if (!note.kind.is_empty() && note.kind.trim().is_empty())
            || (!note.note.is_empty() && note.note.trim().is_empty())
            || (!note.source.is_empty() && note.source.trim().is_empty())
        {
            bail!(
                "Profile {} signature note '{}' has a whitespace-only field",
                profile.id,
                note.name
            );
        }
    }
    Ok(())
}

/// Every bundled profile, in id order.
pub fn bundled() -> Result<Vec<ControllerProfile>> {
    let mut profiles = Vec::new();
    for (id, text) in BUNDLED {
        let profile = parse(text)?;
        if profile.id != id {
            bail!("Bundled profile {id} declares id {}", profile.id);
        }
        profiles.push(profile);
    }
    profiles.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(profiles)
}

/// Loads one profile from a local JSON file (not bundled; no ROM contents).
pub fn load_file(path: &std::path::Path) -> Result<ControllerProfile> {
    let metadata = std::fs::metadata(path)
        .with_context(|| format!("Cannot read controller profile {}", path.display()))?;
    if !metadata.is_file() {
        bail!("Controller profile {} is not a file", path.display());
    }
    if metadata.len() > MAX_PROFILE_BYTES {
        bail!(
            "Controller profile {} exceeds the {} byte limit",
            path.display(),
            MAX_PROFILE_BYTES
        );
    }
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("Controller profile {} is not UTF-8 JSON", path.display()))?;
    parse(&text).with_context(|| format!("Invalid controller profile {}", path.display()))
}

fn external_profile_paths() -> Result<Vec<std::path::PathBuf>> {
    let mut paths = Vec::new();
    if let Some(single) = std::env::var_os(EXTERNAL_PROFILE_ENV).filter(|value| !value.is_empty()) {
        paths.push(std::path::PathBuf::from(single));
    }
    if let Some(list) = std::env::var_os(EXTERNAL_PROFILES_ENV).filter(|value| !value.is_empty()) {
        paths.extend(std::env::split_paths(&list).filter(|path| !path.as_os_str().is_empty()));
    }
    let mut files = Vec::new();
    for path in paths {
        if files.len() >= MAX_EXTERNAL_PROFILES {
            bail!("{EXTERNAL_PROFILES_ENV} names more than {MAX_EXTERNAL_PROFILES} profile files");
        }
        let metadata = std::fs::metadata(&path).with_context(|| {
            format!(
                "Cannot read controller profile path {} (configured by {EXTERNAL_PROFILE_ENV}/{EXTERNAL_PROFILES_ENV})",
                path.display()
            )
        })?;
        if metadata.is_dir() {
            let mut entries: Vec<_> = std::fs::read_dir(&path)
                .with_context(|| {
                    format!(
                        "Cannot list controller profile directory {}",
                        path.display()
                    )
                })?
                .flatten()
                .map(|entry| entry.path())
                .filter(|candidate| {
                    candidate
                        .extension()
                        .and_then(|extension| extension.to_str())
                        .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
                })
                .collect();
            entries.sort();
            for entry in entries {
                if files.len() >= MAX_EXTERNAL_PROFILES {
                    bail!(
                        "{EXTERNAL_PROFILES_ENV} names more than {MAX_EXTERNAL_PROFILES} profile files"
                    );
                }
                files.push(entry);
            }
        } else {
            files.push(path);
        }
    }
    Ok(files)
}

/// Every bundled and locally configured profile, in id order. Profiles are
/// read from `VPX_CONTROLLER_PROFILE` (one file) and `VPX_CONTROLLER_PROFILES`
/// (platform path list of files or directories of `*.json`).
pub fn all() -> Result<Vec<ControllerProfile>> {
    let mut profiles = bundled()?;
    for path in external_profile_paths()? {
        let profile = load_file(&path)?;
        if profiles.iter().any(|existing| existing.id == profile.id) {
            bail!(
                "Controller profile id '{}' in {} is already defined (bundled or configured)",
                profile.id,
                path.display()
            );
        }
        profiles.push(profile);
    }
    profiles.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(profiles)
}

/// Looks one profile up by id among bundled and configured profiles.
pub fn find(id: &str) -> Result<ControllerProfile> {
    all()?
        .into_iter()
        .find(|profile| profile.id == id)
        .with_context(|| {
            format!(
                "Unknown controller profile '{id}'; use --list-controller-profiles or set {EXTERNAL_PROFILES_ENV}"
            )
        })
}

/// Looks up a profile by id or loads one from an explicit local file path.
pub fn find_spec(spec: &str) -> Result<ControllerProfile> {
    let path = std::path::Path::new(spec);
    if path.is_file() {
        return load_file(path);
    }
    find(spec)
}

/// Looks a profile up by ROM name among bundled and configured profiles.
pub fn for_rom(rom: &str) -> Result<Option<ControllerProfile>> {
    Ok(all()?.into_iter().find(|profile| {
        profile
            .rom_family
            .iter()
            .any(|family| family.eq_ignore_ascii_case(rom))
    }))
}

/// Entry point for `--list-controller-profiles`.
pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    if !args.is_empty() {
        eprintln!(
            "VPX_CONTROLLER_PROFILES_INVALID_INPUT: --list-controller-profiles takes no arguments"
        );
        return 2;
    }
    let text = all().and_then(|profiles| {
        serde_json::to_string_pretty(&serde_json::json!({
            "schema_version": 1,
            "profiles": profiles,
        }))
        .map_err(Into::into)
    });
    match text {
        Ok(text) => {
            println!("{text}");
            0
        }
        Err(error) => {
            eprintln!("VPX_CONTROLLER_PROFILES_EXECUTION_ERROR: {error:#}");
            4
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bundled_profile_cites_a_source_and_states_ranges() -> Result<()> {
        let profile = find("spike3-acdc-087")?;
        assert_eq!(profile.system, "spike3");
        assert_eq!(profile.controller, "vpmu");
        assert!(!profile.sources.is_empty());
        let switches = profile.ranges.for_kind("switch").expect("switch range");
        assert!(switches.contains(1) && switches.contains(101) && !switches.contains(102));
        assert!(profile.ranges.for_kind("gi").is_none());
        assert!(find("nope").is_err());
        assert_eq!(
            for_rom("acdr_087h")?.map(|profile| profile.id),
            Some("spike3-acdc-087".into())
        );
        assert!(for_rom("acd_170h")?.is_none());
        // The field-report facts are carried with citations: EOS 11/12 and
        // the rest-switch list (trough 15-20, 24, 1024).
        assert_eq!(
            profile.rest_switch(11).map(|s| s.role.as_str()),
            Some("eos")
        );
        assert_eq!(
            profile.rest_switch(12).map(|s| s.role.as_str()),
            Some("eos")
        );
        for number in 15..=20 {
            assert_eq!(
                profile.rest_switch(number).map(|s| s.role.as_str()),
                Some("trough"),
                "rest switch {number}"
            );
        }
        assert!(profile.rest_switch(24).is_some());
        assert!(profile.rest_switch(1024).is_some());
        assert!(profile.rest_switch(13).is_none());
        assert!(profile.switch_matrix.is_some());
        assert!(
            profile
                .switch_matrix
                .as_ref()
                .is_some_and(|matrix| !matrix.notes.trim().is_empty())
        );
        assert!(
            profile
                .rest_switches
                .iter()
                .all(|entry| !entry.source.trim().is_empty()),
            "every bundled rest switch carries its own citation"
        );
        assert!(
            profile
                .signature_notes
                .iter()
                .all(|entry| !entry.source.trim().is_empty()),
            "every bundled signature note carries its own citation"
        );
        if let Some(matrix) = &profile.switch_matrix {
            assert!(
                matrix
                    .sources
                    .iter()
                    .all(|source| !source.trim().is_empty()),
                "the bundled switch matrix carries citations"
            );
            assert!(
                matrix
                    .entries
                    .iter()
                    .all(|entry| !entry.source.trim().is_empty()),
                "every bundled switch-matrix entry carries its own citation"
            );
        }
        Ok(())
    }

    #[test]
    fn a_profile_without_a_source_or_with_an_inverted_range_is_refused() {
        let no_source = r#"{"schema_version":1,"id":"x","system":"sam","controller":"pinmame","api_profile":"vpm-compatible","ranges":{"switch":null,"driver":null,"lamp":null},"sources":[]}"#;
        assert!(parse(no_source).is_err());
        let inverted = r#"{"schema_version":1,"id":"x","system":"sam","controller":"pinmame","api_profile":"vpm-compatible","ranges":{"switch":[5,2],"driver":null,"lamp":null},"sources":["a"]}"#;
        assert!(parse(inverted).is_err());
    }

    #[test]
    fn optional_facts_parse_and_profiles_without_them_stay_valid() -> Result<()> {
        let old = r#"{"schema_version":1,"id":"old","system":"sam","controller":"pinmame","api_profile":"vpm-compatible","ranges":{"switch":[1,64],"driver":null,"lamp":null},"sources":["a"]}"#;
        let parsed = parse(old)?;
        assert!(parsed.switch_matrix.is_none());
        assert!(parsed.rest_switches.is_empty());
        assert!(parsed.signature_notes.is_empty());

        let extended = r#"{
            "schema_version": 1,
            "id": "spike2-sam",
            "system": "spike2",
            "controller": "pinmame",
            "api_profile": "vpm-compatible",
            "sources": ["report"],
            "switch_matrix": {
                "system": "spike2",
                "sources": ["report"],
                "notes": "spike2.vbs switch numbers cited by the report",
                "entries": [
                    { "number": 11, "role": "eos", "polarity": "closed", "note": "cited", "source": "report" }
                ]
            },
            "rest_switches": [
                { "number": 11, "role": "eos", "polarity": "false", "source": "report" }
            ],
            "signature_notes": [
                { "name": "SolAutoPlunger", "signature": "(p, e)", "kind": "callback", "source": "report" }
            ]
        }"#;
        let parsed = parse(extended)?;
        assert_eq!(
            parsed.matrix_entry(11).map(|entry| entry.role.as_str()),
            Some("eos")
        );
        assert_eq!(
            parsed.rest_switch(11).map(|entry| entry.role.as_str()),
            Some("eos")
        );
        assert_eq!(
            parsed.rest_state(11).map(|state| state.polarity),
            Some("false")
        );
        assert_eq!(parsed.signature_notes.len(), 1);
        assert_eq!(parsed.signature_notes[0].signature, "(p, e)");
        Ok(())
    }

    #[test]
    fn invalid_optional_facts_are_refused() {
        let duplicate_rest = r#"{
            "schema_version": 1, "id": "x", "system": "sam", "controller": "pinmame",
            "api_profile": "vpm-compatible", "sources": ["a"],
            "rest_switches": [
                { "number": 11, "role": "eos" },
                { "number": 11, "role": "trough" }
            ]
        }"#;
        assert!(parse(duplicate_rest).is_err());
        let empty_role = r#"{
            "schema_version": 1, "id": "x", "system": "sam", "controller": "pinmame",
            "api_profile": "vpm-compatible", "sources": ["a"],
            "rest_switches": [ { "number": 11, "role": "" } ]
        }"#;
        assert!(parse(empty_role).is_err());
        let empty_signature = r#"{
            "schema_version": 1, "id": "x", "system": "sam", "controller": "pinmame",
            "api_profile": "vpm-compatible", "sources": ["a"],
            "signature_notes": [ { "name": "SolAutoPlunger", "signature": "" } ]
        }"#;
        assert!(parse(empty_signature).is_err());
        let empty_matrix_source = r#"{
            "schema_version": 1, "id": "x", "system": "sam", "controller": "pinmame",
            "api_profile": "vpm-compatible", "sources": ["a"],
            "switch_matrix": { "sources": [""] }
        }"#;
        assert!(parse(empty_matrix_source).is_err());

        let duplicate_matrix = r#"{
            "schema_version": 1, "id": "x", "system": "sam", "controller": "pinmame",
            "api_profile": "vpm-compatible", "sources": ["a"],
            "switch_matrix": { "entries": [
                { "number": 11, "role": "eos" }, { "number": 11, "role": "trough" }
            ] }
        }"#;
        assert!(parse(duplicate_matrix).is_err());
        let duplicate_signature = r#"{
            "schema_version": 1, "id": "x", "system": "sam", "controller": "pinmame",
            "api_profile": "vpm-compatible", "sources": ["a"],
            "signature_notes": [
                { "name": "SolAutoPlunger", "signature": "(p, e)" },
                { "name": "solautoplunger", "signature": "(x)" }
            ]
        }"#;
        assert!(parse(duplicate_signature).is_err());
        let wrong_system = r#"{
            "schema_version": 1, "id": "x", "system": "sam", "controller": "pinmame",
            "api_profile": "vpm-compatible", "sources": ["a"],
            "switch_matrix": { "system": "spike3" }
        }"#;
        assert!(parse(wrong_system).is_err());
        let empty_system = r#"{
            "schema_version": 1, "id": "x", "system": "", "controller": "pinmame",
            "api_profile": "vpm-compatible", "sources": ["a"]
        }"#;
        assert!(parse(empty_system).is_err());
        let whitespace_matrix_entry = r#"{
            "schema_version": 1, "id": "x", "system": "sam", "controller": "pinmame",
            "api_profile": "vpm-compatible", "sources": ["a"],
            "switch_matrix": { "entries": [ { "number": 11, "role": "  " } ] }
        }"#;
        assert!(parse(whitespace_matrix_entry).is_err());
    }

    #[test]
    fn matrix_only_rest_state_and_polarity_are_consumed() -> Result<()> {
        let profile = parse(
            r#"{
                "schema_version": 1, "id": "x", "system": "sam", "controller": "pinmame",
                "api_profile": "vpm-compatible", "sources": ["a"],
                "switch_matrix": {
                    "system": "sam",
                    "sources": ["a"],
                    "entries": [
                        { "number": 5, "role": "eos", "polarity": "closed", "source": "a" },
                        { "number": 6, "role": "playfield", "source": "a" }
                    ]
                }
            }"#,
        )?;
        assert!(profile.has_rest_states());
        let state = profile.rest_state(5).expect("matrix-only rest state");
        assert_eq!(state.role, "eos");
        assert_eq!(state.polarity, "closed");
        assert!(profile.rest_state(6).is_none());
        Ok(())
    }

    #[test]
    fn bundled_profiles_match_the_schema_shape() -> Result<()> {
        let schema: serde_json::Value =
            serde_json::from_str(include_str!("../schemas/controller-profile-v1.schema.json"))?;
        let properties = schema["properties"].as_object().expect("schema properties");
        let required: Vec<&str> = schema["required"]
            .as_array()
            .expect("schema required")
            .iter()
            .filter_map(serde_json::Value::as_str)
            .collect();
        for (id, text) in BUNDLED {
            let profile: serde_json::Value = serde_json::from_str(text)?;
            let object = profile.as_object().expect("profile object");
            for key in object.keys() {
                assert!(
                    properties.contains_key(key),
                    "{id} field '{key}' is not in the schema"
                );
            }
            for key in &required {
                assert!(object.contains_key(*key), "{id} lacks required '{key}'");
            }
        }
        let defs = schema["$defs"].as_object().expect("schema $defs");
        for (definition, fields) in [
            ("ranges", vec!["switch", "driver", "lamp"]),
            (
                "switch_matrix",
                vec!["system", "sources", "notes", "entries"],
            ),
            (
                "switch_matrix_entry",
                vec!["number", "role", "polarity", "note", "source"],
            ),
            (
                "rest_switch",
                vec!["number", "role", "polarity", "note", "source"],
            ),
            (
                "signature_note",
                vec!["name", "signature", "kind", "note", "source"],
            ),
        ] {
            let item_properties = defs[definition]["properties"]
                .as_object()
                .unwrap_or_else(|| panic!("schema $defs.{definition}.properties"));
            for field in fields {
                assert!(
                    item_properties.contains_key(field),
                    "schema {definition} lacks '{field}'"
                );
            }
        }
        assert!(defs["switch_matrix_entry"].get("anyOf").is_some());
        Ok(())
    }
}
