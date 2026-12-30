//! Describes the controller binding of a table script (C1 of the conversion
//! workflow): which controller object the script creates, which ROM constant it
//! names, whether VPinMAME helpers are used, which conversion markers and
//! script includes are present.
//!
//! Lexical and read-only: comments and quoted text are tokenised, never
//! evaluated, and no script is executed. The controller classification is the
//! one the embedded VPXTool `romname --json` uses, so the two cannot disagree.
use crate::script_analysis::{Token, scan_statements};
use anyhow::Result;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Conversion markers, in the order the compatibility scanner reports them.
/// Kept in step with the marker table in `compatibility::script`.
const CONVERSION_MARKERS: [(&str, &str); 7] = [
    ("==== pad:", "conversion-pad"),
    ("==== unspike:", "conversion-unspike"),
    ("unspike.controller", "conversion-unspike-controller"),
    ("spike2vpx.controller", "conversion-spike2vpx"),
    ("padspike2.vbs", "conversion-padspike2"),
    ("vpmu.controller", "conversion-vpmu"),
    ("spike2.vbs", "conversion-spike2"),
];

/// COM controller objects this build recognises, lower-case.
const CONTROLLER_OBJECTS: [&str; 4] = [
    "vpmu.controller",
    "spike2vpx.controller",
    "unspike.controller",
    "vpinmame.controller",
];

#[derive(Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    /// Physical line of the statement.
    pub line: usize,
    /// Statement text or marker, bounded to 200 characters.
    pub text: String,
    /// `controller-create`, `loadvpm-call` or `include`.
    pub kind: String,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RomConstant {
    /// The constant's value, for example `acdr_087h`.
    pub name: String,
    /// How the name was found: `cGameName` or `loadvpm-argument`.
    pub source: String,
    /// Physical line of the declaration.
    pub line: usize,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PinmameHelpers {
    /// True when the script calls `LoadVPM`.
    pub load_vpm: bool,
    /// True when the script calls `vpmInit`.
    pub vpm_init: bool,
    /// Lines of every VPinMAME helper call found.
    pub lines: Vec<usize>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Marker {
    pub marker: String,
    pub line: usize,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ControllerDescription {
    pub schema_version: u32,
    /// `pinmame`, `vpmu`, `spike2vpx`, `unspike`, `padspike2`, `spike2`, `none` or `unknown`.
    pub controller: String,
    pub evidence: Vec<Evidence>,
    pub rom: Option<RomConstant>,
    pub pinmame_helpers: PinmameHelpers,
    pub conversion_markers: Vec<Marker>,
    /// Scripts the table pulls in, for example `core.vbs`.
    pub script_includes: Vec<String>,
    /// `sam`, `spike2`, `spike3` or `unknown`; only from a controller profile,
    /// never guessed from a ROM prefix.
    pub system_hint: String,
    /// `profile`, `rom-family` or `unknown`.
    pub system_hint_basis: String,
}

/// A static numbering profile (`data/controller-profiles/`).
pub struct SystemProfile<'a> {
    pub system: &'a str,
    pub rom_family: &'a [String],
}

fn word<'a>(token: Option<&'a Token<'a>>) -> Option<&'a str> {
    match token {
        Some(Token::Word(value)) => Some(value),
        _ => None,
    }
}

fn quoted<'a>(token: Option<&'a Token<'a>>) -> Option<&'a str> {
    match token {
        Some(Token::Quoted(value)) => Some(value),
        _ => None,
    }
}

/// The string argument of a call: `name("x")` or `name "x"`.
fn argument_after<'a>(tokens: &'a [Token<'a>], index: usize) -> Option<&'a str> {
    match tokens.get(index + 1) {
        Some(Token::Symbol(b'(')) => quoted(tokens.get(index + 2)),
        _ => quoted(tokens.get(index + 1)),
    }
}

fn statement_text(tokens: &[Token<'_>]) -> String {
    let mut text = String::new();
    for token in tokens {
        if !text.is_empty() {
            text.push(' ');
        }
        match token {
            Token::Word(value) | Token::Number(value) => text.push_str(value),
            Token::Quoted(value) => {
                text.push('"');
                text.push_str(value);
                text.push('"');
            }
            Token::Symbol(byte) => text.push(*byte as char),
            Token::Other => text.push('?'),
            Token::Unterminated => text.push('"'),
        }
    }
    text.chars().take(200).collect()
}

/// Describes the controller binding of one script's text.
///
/// `profile` supplies the system hint. Without a profile the hint is `unknown`:
/// a ROM prefix alone is not evidence this build can defend.
pub fn describe(
    script: &str,
    profile: Option<&SystemProfile<'_>>,
) -> Result<ControllerDescription> {
    let mut evidence: Vec<Evidence> = Vec::new();
    let mut load_vpm = None;
    let mut vpm_init = None;
    let mut rom: Option<RomConstant> = None;
    let mut includes: Vec<String> = Vec::new();
    let mut helper_lines: Vec<usize> = Vec::new();
    scan_statements(script, |line, tokens| {
        let words: Vec<&str> = tokens
            .iter()
            .filter_map(|token| word(Some(token)))
            .collect();
        // Set Controller = CreateObject("VPMU.Controller")
        if let Some(index) = tokens.iter().position(
            |token| matches!(token, Token::Word(word) if word.eq_ignore_ascii_case("createobject")),
        ) {
            if let Some(value) = argument_after(tokens, index) {
                let value_lower = value.to_ascii_lowercase();
                if CONTROLLER_OBJECTS.contains(&value_lower.as_str())
                    || value_lower.ends_with(".controller")
                {
                    evidence.push(Evidence {
                        line,
                        text: statement_text(tokens),
                        kind: "controller-create".into(),
                    });
                }
            }
        }
        // LoadVPM "03060000", "Sam.VBS", 3.54
        if words
            .first()
            .is_some_and(|first| first.eq_ignore_ascii_case("loadvpm"))
        {
            load_vpm.get_or_insert(line);
            helper_lines.push(line);
            evidence.push(Evidence {
                line,
                text: statement_text(tokens),
                kind: "loadvpm-call".into(),
            });
            if let Some(name) = quoted(tokens.get(3)) {
                let name = name.to_ascii_lowercase();
                if !includes.contains(&name) {
                    includes.push(name);
                }
            }
        }
        if words
            .iter()
            .any(|word| word.eq_ignore_ascii_case("vpminit"))
        {
            vpm_init.get_or_insert(line);
            helper_lines.push(line);
        }
        // Const cGameName = "acdr_087h"
        if words
            .first()
            .is_some_and(|first| first.eq_ignore_ascii_case("const"))
        {
            let name = words.get(1).copied().unwrap_or_default();
            if name.eq_ignore_ascii_case("cgamename")
                && let Some(value) = quoted(tokens.get(3))
            {
                rom = Some(RomConstant {
                    name: value.to_owned(),
                    source: "cGameName".into(),
                    line,
                });
            }
        }
        // ExecuteGlobal GetTextFile("core.vbs")
        if let Some(index) = tokens.iter().position(
            |token| matches!(token, Token::Word(word) if word.eq_ignore_ascii_case("gettextfile")),
        ) {
            if let Some(value) = argument_after(tokens, index) {
                let name = value.to_ascii_lowercase();
                if !includes.contains(&name) {
                    includes.push(name);
                }
                evidence.push(Evidence {
                    line,
                    text: statement_text(tokens),
                    kind: "include".into(),
                });
            }
        }
    })?;
    // Helper scripts that are only named in comments still name an include.
    let lower = script
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .to_ascii_lowercase();
    for needle in ["spike2.vbs", "padspike2.vbs"] {
        if lower.contains(needle) && !includes.iter().any(|name| name == needle) {
            includes.push(needle.to_string());
        }
    }
    let mut conversion_markers = Vec::new();
    for (needle, marker) in CONVERSION_MARKERS {
        if let Some(index) = lower.find(needle) {
            conversion_markers.push(Marker {
                marker: marker.to_string(),
                line: lower[..index].matches('\n').count() + 1,
            });
        }
    }
    let (system_hint, system_hint_basis) = match (profile, &rom) {
        (Some(profile), Some(rom))
            if profile
                .rom_family
                .iter()
                .any(|family| family.eq_ignore_ascii_case(&rom.name)) =>
        {
            (profile.system.to_string(), "rom-family".to_string())
        }
        _ => ("unknown".to_string(), "unknown".to_string()),
    };
    Ok(ControllerDescription {
        schema_version: 1,
        controller: vpxtool::controller::detect(script).as_str().to_string(),
        evidence,
        rom,
        pinmame_helpers: PinmameHelpers {
            load_vpm: load_vpm.is_some(),
            vpm_init: vpm_init.is_some(),
            lines: helper_lines,
        },
        conversion_markers,
        script_includes: includes,
        system_hint,
        system_hint_basis,
    })
}

/// Reads the embedded script of a table and describes its controller binding.
pub fn describe_table(path: &std::path::Path) -> Result<ControllerDescription> {
    let (script, warnings) = crate::gamedata_resilience::read_script(path)?;
    for warning in &warnings {
        eprintln!("{}", warning_line(warning));
    }
    describe(&script, None)
}

fn warning_line(warning: &vpxtool::gamedata_resilience::GamedataWarning) -> String {
    vpxtool::gamedata_resilience::warning_line(warning)
}

/// Entry point for `--describe-controller <table> [--json <fresh file>]`.
pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    let options = match parse(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_DESCRIBE_CONTROLLER_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let table = match crate::cli_path::resolve_table_file(&options.table) {
        Ok(table) => table,
        Err(error) => {
            eprintln!("VPX_DESCRIBE_CONTROLLER_INVALID_INPUT: {error:#}");
            return 2;
        }
    };
    let report = match describe_table(&table) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("VPX_DESCRIBE_CONTROLLER_EXECUTION_ERROR: {error:#}");
            return 4;
        }
    };
    let text = match serde_json::to_string_pretty(&report) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("VPX_DESCRIBE_CONTROLLER_OUTPUT_ERROR: {error}");
            return 4;
        }
    };
    if let Some(path) = &options.json {
        if path.exists() {
            eprintln!(
                "VPX_DESCRIBE_CONTROLLER_OUTPUT_ERROR: {} already exists",
                path.display()
            );
            return 4;
        }
        if let Err(error) = std::fs::write(path, format!("{text}\n")) {
            eprintln!("VPX_DESCRIBE_CONTROLLER_OUTPUT_ERROR: {error}");
            return 4;
        }
    }
    println!("{text}");
    0
}

struct Options {
    table: std::path::PathBuf,
    json: Option<std::path::PathBuf>,
}

fn parse(args: Vec<std::ffi::OsString>) -> Result<Options> {
    let mut args = args.into_iter();
    let mut table = None;
    let mut json = None;
    while let Some(value) = args.next() {
        let text = value
            .into_string()
            .map_err(|_| anyhow::anyhow!("arguments must be Unicode"))?;
        match text.as_str() {
            "--json" => {
                let path = args
                    .next()
                    .and_then(|value| value.into_string().ok())
                    .ok_or_else(|| anyhow::anyhow!("--json requires a path"))?;
                if json.replace(std::path::PathBuf::from(path)).is_some() {
                    anyhow::bail!("--json may be supplied once");
                }
            }
            other if other.starts_with("--") => anyhow::bail!("unknown option {other}"),
            other => {
                if table.replace(std::path::PathBuf::from(other)).is_some() {
                    anyhow::bail!("exactly one table path is accepted");
                }
            }
        }
    }
    Ok(Options {
        table: table.ok_or_else(|| anyhow::anyhow!("a table path is required"))?,
        json,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const VPMU: &str = "Option Explicit\r\nConst cGameName = \"acdr_087h\"\r\n\
Sub Main()\r\n  ExecuteGlobal GetTextFile(\"core.vbs\")\r\n\
  Set Controller = CreateObject(\"VPMU.Controller\")\r\n\
  Controller.GameName = cGameName\r\n  vpmInit Me\r\nEnd Sub\r\n";

    const SAM: &str = "Option Explicit\r\nConst cGameName = \"acd_170h\"\r\n\
Sub Main()\r\n  LoadVPM \"03060000\", \"Sam.VBS\", 3.54\r\n  vpmInit Me\r\nEnd Sub\r\n";

    #[test]
    fn a_vpmu_script_names_its_controller_and_rom() -> Result<()> {
        let description = describe(VPMU, None)?;
        assert_eq!(description.controller, "vpmu");
        assert_eq!(
            description.rom.as_ref().map(|rom| rom.name.as_str()),
            Some("acdr_087h")
        );
        assert_eq!(
            description.rom.as_ref().map(|rom| rom.source.as_str()),
            Some("cGameName")
        );
        assert!(!description.pinmame_helpers.load_vpm);
        assert!(description.pinmame_helpers.vpm_init);
        assert_eq!(description.script_includes, vec!["core.vbs"]);
        assert!(
            description
                .conversion_markers
                .iter()
                .any(|marker| marker.marker == "conversion-vpmu")
        );
        assert!(
            description
                .evidence
                .iter()
                .any(|evidence| evidence.kind == "controller-create")
        );
        assert_eq!(description.system_hint, "unknown");
        assert_eq!(description.system_hint_basis, "unknown");
        Ok(())
    }

    #[test]
    fn a_sam_script_is_pinmame_through_loadvpm() -> Result<()> {
        let description = describe(SAM, None)?;
        assert_eq!(description.controller, "pinmame");
        assert!(description.pinmame_helpers.load_vpm);
        assert_eq!(
            description.rom.as_ref().map(|rom| rom.name.as_str()),
            Some("acd_170h")
        );
        assert_eq!(description.script_includes, vec!["sam.vbs"]);
        assert!(
            description
                .evidence
                .iter()
                .any(|evidence| evidence.kind == "loadvpm-call" && evidence.line == 4)
        );
        Ok(())
    }

    #[test]
    fn a_profile_supplies_the_system_hint_for_a_known_rom() -> Result<()> {
        let family = vec!["acdr_087h".to_string()];
        let profile = SystemProfile {
            system: "spike3",
            rom_family: &family,
        };
        let description = describe(VPMU, Some(&profile))?;
        assert_eq!(description.system_hint, "spike3");
        assert_eq!(description.system_hint_basis, "rom-family");
        let other = describe(SAM, Some(&profile))?;
        assert_eq!(other.system_hint, "unknown");
        assert_eq!(other.system_hint_basis, "unknown");
        Ok(())
    }

    #[test]
    fn a_script_without_a_controller_has_no_evidence() -> Result<()> {
        let description = describe("Option Explicit\r\nSub Main()\r\nEnd Sub\r\n", None)?;
        assert_eq!(description.controller, "none");
        assert!(description.evidence.is_empty());
        assert!(description.rom.is_none());
        Ok(())
    }
}
