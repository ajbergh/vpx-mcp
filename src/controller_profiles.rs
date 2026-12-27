//! Bundled controller-profile knowledge (C4 / §6.3 of the conversion workflow).
//!
//! A profile states which controller object a system uses, what its switch,
//! driver and lamp ranges are and which script API vocabulary it accepts. Only
//! profiles with a cited source are bundled; a profile is never a device
//! inventory, and a missing range means the `device-range` rule does not run.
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
    /// Cited sources; a profile without one is refused.
    pub sources: Vec<String>,
    #[serde(default)]
    pub notes: String,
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
        Ok(())
    }

    #[test]
    fn a_profile_without_a_source_or_with_an_inverted_range_is_refused() {
        let no_source = r#"{"schema_version":1,"id":"x","system":"sam","controller":"pinmame","api_profile":"vpm-compatible","ranges":{"switch":null,"driver":null,"lamp":null},"sources":[]}"#;
        assert!(parse(no_source).is_err());
        let inverted = r#"{"schema_version":1,"id":"x","system":"sam","controller":"pinmame","api_profile":"vpm-compatible","ranges":{"switch":[5,2],"driver":null,"lamp":null},"sources":["a"]}"#;
        assert!(parse(inverted).is_err());
    }
}
