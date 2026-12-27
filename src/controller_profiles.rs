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
    if profile.id.trim().is_empty() || profile.id.len() > 64 {
        bail!("Profile id must contain 1–64 characters");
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
        if matrix.sources.iter().any(|source| source.trim().is_empty()) {
            bail!(
                "Profile {} switch_matrix has an empty source citation",
                profile.id
            );
        }
        for entry in &matrix.entries {
            if entry.role.trim().is_empty() && entry.note.trim().is_empty() {
                bail!(
                    "Profile {} switch_matrix entry {} has neither a role nor a note",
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
    }
    for note in &profile.signature_notes {
        if note.name.trim().is_empty() || note.signature.trim().is_empty() {
            bail!(
                "Profile {} has a signature note without a name or signature",
                profile.id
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

/// Looks one profile up by id.
pub fn find(id: &str) -> Result<ControllerProfile> {
    bundled()?
        .into_iter()
        .find(|profile| profile.id == id)
        .with_context(|| format!("Unknown controller profile '{id}'"))
}

/// Looks a profile up by ROM name.
pub fn for_rom(rom: &str) -> Result<Option<ControllerProfile>> {
    Ok(bundled()?.into_iter().find(|profile| {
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
    let text = bundled().and_then(|profiles| {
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
                .all(|entry| { !entry.source.trim().is_empty() || !profile.sources.is_empty() })
        );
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
                { "number": 11, "role": "eos", "source": "report" }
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
    }
}
