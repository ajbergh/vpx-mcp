//! VPW table-conventions audit: timer, layer and naming conventions that are
//! easy to break and hard to see in a table.
//!
//! Each rule is one row in [`RULES`] with the source it was learned from; the
//! source text itself is not copied. Read-only and static: the audit reads the
//! stored game items and the embedded script, and never runs either.
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::Path;

/// Largest script scanned for `SolCallback` registrations.
const MAX_SCRIPT: usize = 8 * 1024 * 1024;

/// One rule of the audit.
#[derive(Debug, Clone, Copy)]
pub struct RuleSpec {
    /// Stable rule id, for example `timer.interval-one`.
    pub id: &'static str,
    /// `warning` or `info`.
    pub severity: &'static str,
    pub title: &'static str,
    /// Why the shape costs time or breaks.
    pub why: &'static str,
    /// What to do instead.
    pub fix: &'static str,
    /// Where the rule comes from.
    pub source: &'static str,
}

/// The rule table. A new rule is one row here plus its check in [`audit`].
pub const RULES: &[RuleSpec] = &[
    RuleSpec {
        id: "timer.interval-one",
        severity: "warning",
        title: "timer with a 1 ms interval",
        why: "A 1 ms timer fires every millisecond and is extremely wasteful: moving such timers to per-frame (interval -1) more than doubled the frame rate on a reported table. At most one fast timer per table is ever justified.",
        fix: "Use interval -1 (per frame) for visual work or a 10 ms physics timer; keep at most one 1 ms timer, if any.",
        source: "vpw-wiki docs/guides/vbscript-patterns.md (Timer Pitfalls) and pinball-preservation-toolkit gotchas/vpx-runtime.md (ONE 1 ms timer per table)",
    },
    RuleSpec {
        id: "timer.sub-frame-period",
        severity: "info",
        title: "timer period under 10 ms",
        why: "Timer periods under 10 ms are below both a 60 Hz frame and the 10 ms physics-timer standard; VPX 10.8.1's own validation warns about periods below the frame rate because they cause stutters and break frame pacing. Some are required for scripted physics, so this is information, not a defect.",
        fix: "Keep under-10 ms timers only where scripted physics needs them, and fold other per-ms work into the existing physics timer.",
        source: "vpw-wiki docs/guides/troubleshooting.md (VPX 10.8.1 validation warnings)",
    },
    RuleSpec {
        id: "layer.timer-outside-timer-layer",
        severity: "warning",
        title: "timer outside the Timers layer",
        why: "Timer objects kept in another layer (for example a lightmap layer) do not survive a re-bake of that layer.",
        fix: "Move the timer object to the Timers layer.",
        source: "vpw-wiki docs/guides/best-practices.md (Layer Organization Standards)",
    },
    RuleSpec {
        id: "naming.flasher-solenoid",
        severity: "info",
        title: "flasher named for a solenoid the script never registers",
        why: "VPW names flashers `f1<sol#>` (solenoid callback 9 becomes `f109`), so a flasher that names a number with no `SolCallback(n)` in the script usually means a stale name or a missing registration.",
        fix: "Check the flasher's name against the script's SolCallback registrations, or register the solenoid.",
        source: "vpw-wiki docs/guides/best-practices.md (Flasher Naming Convention)",
    },
];

/// Looks a rule up by id.
pub fn rule(id: &str) -> Option<&'static RuleSpec> {
    RULES.iter().find(|rule| rule.id == id)
}

/// One finding of the audit.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Finding {
    /// Rule id from [`RULES`].
    pub rule: String,
    pub severity: String,
    /// Table object the finding is about.
    pub object: String,
    pub message: String,
    pub fix: String,
    pub source: String,
}

/// A rule that could not run, and why.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct NotRun {
    pub rule: String,
    pub reason: String,
}

/// Result of one `vpx_audit_table_conventions` call.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TableConventions {
    pub schema_version: u32,
    /// SHA-256 of the table the audit read.
    pub table_sha256: String,
    pub timers: usize,
    pub flashers: usize,
    pub findings: Vec<Finding>,
    /// Rules that ran, in table order.
    pub rules_run: Vec<String>,
    /// Rules that could not run, with the reason.
    pub rules_not_run: Vec<NotRun>,
}

/// A rule row as reported by `--table-conventions --rules`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RuleRow {
    pub id: String,
    pub severity: String,
    pub title: String,
    pub why: String,
    pub fix: String,
    pub source: String,
}

/// Every rule of the table, in table order.
pub fn rows() -> Vec<RuleRow> {
    RULES
        .iter()
        .map(|rule| RuleRow {
            id: rule.id.to_string(),
            severity: rule.severity.to_string(),
            title: rule.title.to_string(),
            why: rule.why.to_string(),
            fix: rule.fix.to_string(),
            source: rule.source.to_string(),
        })
        .collect()
}

fn push(findings: &mut Vec<Finding>, id: &str, object: &str, message: String) {
    let Some(spec) = rule(id) else { return };
    findings.push(Finding {
        rule: spec.id.to_string(),
        severity: spec.severity.to_string(),
        object: object.to_string(),
        message,
        fix: spec.fix.to_string(),
        source: spec.source.to_string(),
    });
}

/// `f1<digits>` flasher naming → the solenoid number it names.
fn flasher_solenoid(name: &str) -> Option<u32> {
    let rest = name
        .strip_prefix("f1")
        .or_else(|| name.strip_prefix("F1"))?;
    if rest.is_empty() || !rest.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    rest.parse().ok()
}

/// A layer name that says something (not empty, not just a number).
fn named_layer(layer: Option<&str>) -> Option<&str> {
    let layer = layer.map(str::trim).filter(|layer| !layer.is_empty())?;
    if layer.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some(layer)
}

/// Checks one table's timers, layers and flasher names.
pub fn audit(table: &Path) -> Result<TableConventions> {
    let table_sha256 = crate::change_plan::fingerprint(table)?.sha256;
    let mut file = vpin::vpx::open(table).context("Cannot open VPX")?;
    let items = file.read_gameitems().context("Cannot read game items")?;
    let timers: Vec<(String, i32, Option<String>)> = items
        .iter()
        .filter_map(|item| match item {
            vpin::vpx::gameitem::GameItemEnum::Timer(timer) => Some((
                timer.name.clone(),
                timer.timer.interval,
                timer.editor_layer_name.clone(),
            )),
            _ => None,
        })
        .collect();
    let flashers: Vec<String> = items
        .iter()
        .filter_map(|item| match item {
            vpin::vpx::gameitem::GameItemEnum::Flasher(flasher) => Some(flasher.name.clone()),
            _ => None,
        })
        .collect();
    let any_named_layer = items
        .iter()
        .any(|item| named_layer(item.editor_layer_name().as_deref()).is_some());
    let (script, _warnings) = crate::gamedata_resilience::read_script(table)?;
    if script.len() > MAX_SCRIPT {
        bail!("Decoded script exceeds 8 MiB analysis limit");
    }
    let mut drivers: BTreeSet<u32> = BTreeSet::new();
    if !flashers.is_empty() {
        let symbols = crate::script_symbols::extract(
            &script,
            "vpm-compatible",
            0,
            crate::script_symbols::MAX_LIMIT,
        )?;
        for site in &symbols.sites {
            if site.kind == "driver"
                && site.pattern.starts_with("SolCallback")
                && let Some(number) = site.argument
            {
                drivers.insert(number);
            }
        }
    }

    let mut findings: Vec<Finding> = Vec::new();
    let mut rules_not_run: Vec<NotRun> = Vec::new();
    for (name, interval, layer) in &timers {
        if *interval == 1 {
            push(
                &mut findings,
                "timer.interval-one",
                name,
                format!(
                    "timer '{name}' fires every 1 ms; use interval -1 or 10 ms unless this is the table's single physics timer"
                ),
            );
        } else if (2..=9).contains(interval) {
            push(
                &mut findings,
                "timer.sub-frame-period",
                name,
                format!(
                    "timer '{name}' has a {interval} ms period, under the 10 ms physics-timer standard; keep it only for scripted physics"
                ),
            );
        }
        match named_layer(layer.as_deref()) {
            Some(layer) if !layer.to_ascii_lowercase().contains("timer") => push(
                &mut findings,
                "layer.timer-outside-timer-layer",
                name,
                format!("timer '{name}' is on layer '{layer}', not on a Timers layer"),
            ),
            _ => {}
        }
    }
    if timers.is_empty() {
        rules_not_run.push(NotRun {
            rule: "layer.timer-outside-timer-layer".to_string(),
            reason: "the table has no timers".to_string(),
        });
    } else if !any_named_layer {
        rules_not_run.push(NotRun {
            rule: "layer.timer-outside-timer-layer".to_string(),
            reason: "the table has no named editor layers; timers were not checked".to_string(),
        });
    }
    if flashers.is_empty() {
        rules_not_run.push(NotRun {
            rule: "naming.flasher-solenoid".to_string(),
            reason: "the table has no flasher objects".to_string(),
        });
    } else if drivers.is_empty() {
        rules_not_run.push(NotRun {
            rule: "naming.flasher-solenoid".to_string(),
            reason: "the script registers no SolCallback, so flasher names could not be matched"
                .to_string(),
        });
    } else {
        for name in &flashers {
            let Some(number) = flasher_solenoid(name) else {
                continue;
            };
            if !drivers.contains(&number) {
                push(
                    &mut findings,
                    "naming.flasher-solenoid",
                    name,
                    format!(
                        "flasher '{name}' names solenoid {number}, but the script has no SolCallback({number})"
                    ),
                );
            }
        }
    }
    let rules_run: Vec<String> = RULES
        .iter()
        .filter(|rule| !rules_not_run.iter().any(|not_run| not_run.rule == rule.id))
        .map(|rule| rule.id.to_string())
        .collect();
    Ok(TableConventions {
        schema_version: 1,
        table_sha256,
        timers: timers.len(),
        flashers: flashers.len(),
        findings,
        rules_run,
        rules_not_run,
    })
}

/// Entry point for `--table-conventions <table.vpx> [--json <fresh file>]` and
/// `--table-conventions --rules`.
pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    if args.len() == 1 && args[0] == "--rules" {
        let text = serde_json::json!({
            "schema_version": 1,
            "rules": rows(),
            "note": "Each rule restates a fact with its source. The vpw-wiki declares no licence and the toolkit is GPL-3.0, so their wording is neither copied nor closely paraphrased.",
        });
        match serde_json::to_string_pretty(&text) {
            Ok(text) => {
                println!("{text}");
                return 0;
            }
            Err(error) => {
                eprintln!("VPX_TABLE_CONVENTIONS_OUTPUT_ERROR: {error}");
                return 4;
            }
        }
    }
    let options = match parse(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_TABLE_CONVENTIONS_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let table = match crate::cli_path::resolve_table_file(&options.table) {
        Ok(table) => table,
        Err(error) => {
            eprintln!("VPX_TABLE_CONVENTIONS_INVALID_INPUT: {error:#}");
            return 2;
        }
    };
    let report = match audit(&table) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("VPX_TABLE_CONVENTIONS_EXECUTION_ERROR: {error:#}");
            return 4;
        }
    };
    let text = match serde_json::to_string_pretty(&report) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("VPX_TABLE_CONVENTIONS_OUTPUT_ERROR: {error}");
            return 4;
        }
    };
    if let Some(path) = &options.json {
        if path.exists() {
            eprintln!(
                "VPX_TABLE_CONVENTIONS_OUTPUT_ERROR: {} already exists",
                path.display()
            );
            return 4;
        }
        if let Err(error) = std::fs::write(path, format!("{text}\n")) {
            eprintln!("VPX_TABLE_CONVENTIONS_OUTPUT_ERROR: {error}");
            return 4;
        }
    }
    println!("{text}");
    if report.findings.is_empty() { 0 } else { 3 }
}

struct Cli {
    table: std::path::PathBuf,
    json: Option<std::path::PathBuf>,
}

fn parse(args: Vec<std::ffi::OsString>) -> Result<Cli> {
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
                    bail!("--json may be supplied once");
                }
            }
            other if other.starts_with("--") => bail!("unknown option {other}"),
            other => {
                if table.replace(std::path::PathBuf::from(other)).is_some() {
                    bail!("exactly one table path is accepted");
                }
            }
        }
    }
    Ok(Cli {
        table: table.ok_or_else(|| anyhow::anyhow!("a table path is required"))?,
        json,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flasher_names_map_to_the_solenoid_they_name() {
        assert_eq!(flasher_solenoid("f109"), Some(9));
        assert_eq!(flasher_solenoid("f125"), Some(25));
        assert_eq!(flasher_solenoid("F109"), Some(9));
        assert_eq!(flasher_solenoid("f1"), None);
        assert_eq!(flasher_solenoid("f1a9"), None);
        assert_eq!(flasher_solenoid("Flasher1"), None);
    }

    #[test]
    fn only_named_non_numeric_layers_count() {
        assert_eq!(named_layer(Some("Timers")), Some("Timers"));
        assert_eq!(named_layer(Some("3")), None);
        assert_eq!(named_layer(Some("  ")), None);
        assert_eq!(named_layer(None), None);
    }

    #[test]
    fn the_rule_table_is_complete_and_unique() {
        let mut seen = BTreeSet::new();
        for rule in RULES {
            assert!(seen.insert(rule.id), "duplicate rule id {}", rule.id);
            assert!(!rule.title.is_empty() && !rule.why.is_empty());
            assert!(!rule.fix.is_empty() && !rule.source.is_empty());
            assert!(matches!(rule.severity, "warning" | "info"));
        }
        assert_eq!(rows().len(), RULES.len());
    }
}
