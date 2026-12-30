//! Script device-symbol table (C2 of the conversion workflow): every numbered
//! argument of the controller API, its line, enclosing `Sub`, access kind and
//! registered handler.
//!
//! The conversion is mechanically a renumbering, so the table must be exact and
//! lexical: integer literals only, expressions are reported as `unresolved` and
//! never evaluated. The API vocabulary is a data table per profile.
use crate::script_analysis::{Token, declaration, scan_statements};
use anyhow::{Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Default page size and ceiling for one page of sites.
pub const DEFAULT_LIMIT: usize = 200;
pub const MAX_LIMIT: usize = 2000;
/// At most this many argument keys are indexed in `by_argument`.
const MAX_ARGUMENT_KEYS: usize = 5000;
/// At most this many sites `locate` will collect before refusing the script.
const MAX_LOCATED_SITES: usize = 200_000;
/// Largest script accepted, matching the compatibility scanner.
const MAX_SCRIPT: usize = 8 * 1024 * 1024;

/// Profiles whose vocabulary is known.
pub const PROFILES: [&str; 2] = ["vpm-compatible", "plain-light"];

/// How a numbered argument is reached in a statement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgumentSlot {
    /// `Object.Method(n)` or `Method(n)`
    Call,
    /// `Verb n` or `Verb n, a, b`
    AfterVerb,
}

/// One row of the API vocabulary: what to look for and what it means.
#[derive(Debug, Clone, Copy)]
pub struct Rule {
    /// Profile the rule belongs to.
    pub profile: &'static str,
    /// Device kind: switch, pulse, driver, lamp, setlamp, gi or event.
    pub kind: &'static str,
    /// How the statement reaches the device: write, read or register.
    pub access: &'static str,
    /// Canonical pattern name reported for a site.
    pub pattern: &'static str,
    /// Object name to match, or `""` when the method/verb stands alone.
    pub object: &'static str,
    /// Method or verb name.
    pub member: &'static str,
    /// Where the argument sits.
    pub slot: ArgumentSlot,
    /// True when the statement registers a handler or object name (`= "name"`).
    pub registers: bool,
}

const fn rule(
    profile: &'static str,
    kind: &'static str,
    access: &'static str,
    pattern: &'static str,
    object: &'static str,
    member: &'static str,
    slot: ArgumentSlot,
) -> Rule {
    Rule {
        profile,
        kind,
        access,
        pattern,
        object,
        member,
        slot,
        registers: false,
    }
}

/// A rule whose statement assigns a handler or object name (`= "name"`).
const fn register_rule(
    profile: &'static str,
    kind: &'static str,
    access: &'static str,
    pattern: &'static str,
    object: &'static str,
    member: &'static str,
) -> Rule {
    Rule {
        registers: true,
        ..rule(
            profile,
            kind,
            access,
            pattern,
            object,
            member,
            ArgumentSlot::Call,
        )
    }
}

/// The API vocabulary. Every match in the parser comes from this table.
pub const RULES: &[Rule] = &[
    rule(
        "vpm-compatible",
        "switch",
        "read",
        "Controller.Switch(#)",
        "Controller",
        "Switch",
        ArgumentSlot::Call,
    ),
    rule(
        "vpm-compatible",
        "pulse",
        "write",
        "PulseSw #",
        "",
        "PulseSw",
        ArgumentSlot::AfterVerb,
    ),
    register_rule(
        "vpm-compatible",
        "driver",
        "register",
        "SolCallback(#) = string",
        "",
        "SolCallback",
    ),
    register_rule(
        "vpm-compatible",
        "driver",
        "register",
        "SolMask(#)",
        "",
        "SolMask",
    ),
    rule(
        "vpm-compatible",
        "lamp",
        "read",
        "Controller.Lamp(#)",
        "Controller",
        "Lamp",
        ArgumentSlot::Call,
    ),
    register_rule(
        "vpm-compatible",
        "lamp",
        "write",
        "Lampz.MassAssign(#) = string",
        "Lampz",
        "MassAssign",
    ),
    register_rule(
        "vpm-compatible",
        "lamp",
        "register",
        "Lampz.OnLamp(#) = string",
        "Lampz",
        "OnLamp",
    ),
    rule(
        "vpm-compatible",
        "setlamp",
        "write",
        "SetLamp #",
        "",
        "SetLamp",
        ArgumentSlot::AfterVerb,
    ),
    rule(
        "vpm-compatible",
        "gi",
        "write",
        "Controller.GI(#)",
        "Controller",
        "GI",
        ArgumentSlot::Call,
    ),
    register_rule(
        "vpm-compatible",
        "event",
        "register",
        "Controller.ChangedLamps",
        "Controller",
        "ChangedLamps",
    ),
    register_rule(
        "vpm-compatible",
        "event",
        "register",
        "Controller.ChangedSolenoids",
        "Controller",
        "ChangedSolenoids",
    ),
    rule(
        "plain-light",
        "lamp",
        "write",
        "light# .State",
        "light",
        "State",
        ArgumentSlot::Call,
    ),
];

/// One numbered argument use in the script.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Site {
    /// switch, pulse, driver, lamp, setlamp, gi or event.
    pub kind: String,
    /// The integer literal argument, or null when the argument is an expression.
    pub argument: Option<u32>,
    /// The argument text when it is not an integer literal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expression: Option<String>,
    /// write, read or register.
    pub access: String,
    /// Physical line of the statement.
    pub line: usize,
    /// Enclosing Sub or Function, when the site is inside one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub: Option<String>,
    /// Canonical pattern name from the API vocabulary.
    pub pattern: String,
    /// The literal right-hand side of a registration form.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handler: Option<String>,
    /// True when the argument is an expression and was not evaluated.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unresolved: bool,
}

/// The symbol table of one script, one page of sites and the argument index.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SymbolTable {
    pub schema_version: u32,
    pub profile: String,
    /// Sites in the whole script, before paging.
    pub total_sites: usize,
    /// Sites per kind in the whole script.
    pub counts: BTreeMap<String, usize>,
    /// This page of sites, ordered by line.
    pub sites: Vec<Site>,
    /// Continue with this offset, or null when complete.
    pub next_offset: Option<usize>,
    /// Argument number to line numbers, per kind; bounded to 5,000 keys.
    pub by_argument: BTreeMap<String, BTreeMap<String, Vec<usize>>>,
    /// True when `by_argument` stopped at its key limit.
    pub by_argument_truncated: bool,
}

fn integer_argument(tokens: &[Token<'_>]) -> Result<Option<u32>, String> {
    match tokens {
        [] => Err(String::new()),
        [Token::Number(text)] => {
            let value: u32 = text
                .parse()
                .map_err(|_| "argument out of range".to_string())?;
            Ok(Some(value))
        }
        _ => Err(expression_text(tokens)),
    }
}

fn expression_text(tokens: &[Token<'_>]) -> String {
    let mut text = String::new();
    for token in tokens {
        if !text.is_empty() && !matches!(token, Token::Symbol(b')' | b',' | b'.')) {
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
        if text.chars().count() >= 80 {
            break;
        }
    }
    text
}

/// The token range between the parenthesis at `open` and its matching
/// parenthesis: `(start, end)` with `tokens[start..end]` the argument tokens.
fn parenthesised_range(tokens: &[Token<'_>], open: usize) -> Option<(usize, usize)> {
    let mut depth = 0usize;
    for (index, token) in tokens.iter().enumerate().skip(open) {
        match token {
            Token::Symbol(b'(') => depth += 1,
            Token::Symbol(b')') => {
                depth -= 1;
                if depth == 0 {
                    return Some((open + 1, index));
                }
            }
            _ => {}
        }
    }
    None
}

/// The literal string assigned after the argument, for a registration form.
fn registered_name(tokens: &[Token<'_>], open: usize) -> Option<String> {
    let equals = (open..tokens.len())
        .find(|&index| matches!(tokens.get(index), Some(Token::Symbol(b'='))))?;
    match tokens.get(equals + 1) {
        Some(Token::Quoted(value)) => Some(value.clone()),
        _ => None,
    }
}

/// True when the site is assigned to, rather than read.
fn is_assignment(tokens: &[Token<'_>], open: usize) -> bool {
    (open..tokens.len()).any(|index| matches!(tokens.get(index), Some(Token::Symbol(b'='))))
}

/// Matches one vocabulary rule against a statement. Every occurrence in the
/// statement is reported, so a compound `If … Then PulseSw 10 Else …` line is
/// not counted short. When `offsets` is supplied in token order, an integer
/// argument site also carries the byte span of its number token.
fn match_rule_offsets(
    rule: &Rule,
    tokens: &[Token<'_>],
    offsets: Option<&[(usize, usize)]>,
) -> Vec<(Site, Option<(usize, usize)>)> {
    let mut sites = Vec::new();
    if rule.object == "light" {
        // plain-light: Light12.State = 1
        for index in 0..tokens.len() {
            let Some(Token::Word(name)) = tokens.get(index) else {
                continue;
            };
            let Some(number) = name
                .strip_prefix("Light")
                .or_else(|| name.strip_prefix("light"))
            else {
                continue;
            };
            if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
                continue;
            }
            let state_matches = matches!(
                (tokens.get(index + 1), tokens.get(index + 2)),
                (Some(Token::Symbol(b'.')), Some(Token::Word(word))) if word.eq_ignore_ascii_case("State")
            );
            if !state_matches {
                continue;
            }
            let access = if is_assignment(tokens, index) {
                "write"
            } else {
                "read"
            };
            sites.push((
                Site {
                    kind: rule.kind.to_string(),
                    argument: number.parse().ok(),
                    expression: None,
                    access: access.to_string(),
                    line: 0,
                    sub: None,
                    pattern: rule.pattern.to_string(),
                    handler: None,
                    unresolved: false,
                },
                None,
            ));
        }
        return sites;
    }
    for index in 0..tokens.len() {
        let is_member = matches!(tokens.get(index), Some(Token::Word(word)) if word.eq_ignore_ascii_case(rule.member));
        if !is_member {
            continue;
        }
        let (argument_tokens, open, argument_index) = if rule.slot == ArgumentSlot::AfterVerb {
            // The device number is the first argument expression; later
            // arguments (and a following `Else` branch in a compound line) are
            // not part of it. A parenthesised call form is also accepted.
            let start = index + 1;
            if matches!(tokens.get(start), Some(Token::Symbol(b'('))) {
                let Some((arg_start, arg_end)) = parenthesised_range(tokens, start) else {
                    continue;
                };
                let mut end = arg_start;
                let mut depth = 0usize;
                while end < arg_end {
                    match &tokens[end] {
                        Token::Symbol(b'(') => depth += 1,
                        Token::Symbol(b')') => depth = depth.saturating_sub(1),
                        Token::Symbol(b',') if depth == 0 => break,
                        _ => {}
                    }
                    end += 1;
                }
                (&tokens[arg_start..end], None, Some(arg_start))
            } else {
                let mut end = start;
                let mut depth = 0usize;
                while end < tokens.len() {
                    match &tokens[end] {
                        Token::Symbol(b'(') => depth += 1,
                        Token::Symbol(b')') => depth = depth.saturating_sub(1),
                        Token::Symbol(b',') if depth == 0 => break,
                        Token::Word(word)
                            if depth == 0
                                && (word.eq_ignore_ascii_case("else")
                                    || word.eq_ignore_ascii_case("elseif")) =>
                        {
                            break;
                        }
                        _ => {}
                    }
                    end += 1;
                }
                if end <= start {
                    continue;
                }
                (&tokens[start..end], None, Some(start))
            }
        } else {
            let open = index + 1;
            let object_matches = if rule.object.is_empty() {
                true
            } else {
                index >= 2
                    && matches!(
                        (&tokens[index - 2], &tokens[index - 1]),
                        (Token::Word(object), Token::Symbol(b'.')) if object.eq_ignore_ascii_case(rule.object)
                    )
            };
            if !object_matches || !matches!(tokens.get(open), Some(Token::Symbol(b'('))) {
                continue;
            }
            let Some((start, end)) = parenthesised_range(tokens, open) else {
                continue;
            };
            (&tokens[start..end], Some(open), Some(start))
        };
        let parsed = integer_argument(argument_tokens);
        let argument_span = match (&parsed, argument_index, offsets) {
            (Ok(Some(_)), Some(index), Some(offsets)) => offsets.get(index).copied(),
            _ => None,
        };
        let (argument, expression, unresolved) = match parsed {
            Ok(Some(value)) => (Some(value), None, false),
            Ok(None) => (None, None, true),
            Err(expression) => (None, Some(expression), true),
        };
        let access = match (rule.access, open) {
            ("read", Some(open)) if is_assignment(tokens, open) => "write",
            (access, _) => access,
        };
        let handler = match (rule.registers, open) {
            (true, Some(open)) => registered_name(tokens, open),
            _ => None,
        };
        sites.push((
            Site {
                kind: rule.kind.to_string(),
                argument,
                expression,
                access: access.to_string(),
                line: 0,
                sub: None,
                pattern: rule.pattern.to_string(),
                handler,
                unresolved,
            },
            argument_span,
        ));
    }
    sites
}

fn match_rule(rule: &Rule, tokens: &[Token<'_>]) -> Vec<Site> {
    match_rule_offsets(rule, tokens, None)
        .into_iter()
        .map(|(site, _)| site)
        .collect()
}

/// One vocabulary site with the byte span of its integer argument token.
pub(crate) struct LocatedSite {
    pub site: Site,
    /// Byte range of the integer literal in the original script; None for
    /// unresolved expressions and forms without a separate number token.
    pub span: Option<(usize, usize)>,
}

/// Locates every vocabulary site in a script for one profile, without paging,
/// with the byte span of each integer argument for in-place renumbering.
pub(crate) fn locate(script: &str, profile: &str) -> Result<Vec<LocatedSite>> {
    if script.len() > MAX_SCRIPT {
        bail!("Decoded script exceeds 8 MiB analysis limit");
    }
    if !PROFILES.contains(&profile) {
        bail!(
            "Unsupported script API profile '{profile}'; available profiles are {}",
            PROFILES.join(", ")
        );
    }
    let rules: Vec<&Rule> = RULES
        .iter()
        .filter(|rule| rule.profile == profile)
        .collect();
    let mut sites: Vec<LocatedSite> = Vec::new();
    let mut too_many = false;
    let mut current_sub: Option<String> = None;
    crate::script_analysis::scan_statements_offsets(script, |line, spanned| {
        let tokens: Vec<Token<'_>> = spanned.iter().map(|(token, _, _)| token.clone()).collect();
        let offsets: Vec<(usize, usize)> = spanned
            .iter()
            .map(|(_, start, end)| (*start, *end))
            .collect();
        if let Some((name, _)) = declaration(&tokens) {
            current_sub = Some(name.to_string());
            return;
        }
        if matches!(
            tokens.as_slice(),
            [Token::Word(first), Token::Word(second)]
                if first.eq_ignore_ascii_case("end")
                    && (second.eq_ignore_ascii_case("sub")
                        || second.eq_ignore_ascii_case("function")
                        || second.eq_ignore_ascii_case("property"))
        ) {
            current_sub = None;
            return;
        }
        for rule in &rules {
            let matched = match_rule_offsets(rule, &tokens, Some(&offsets));
            if matched.is_empty() {
                continue;
            }
            for (mut site, span) in matched {
                if sites.len() >= MAX_LOCATED_SITES {
                    too_many = true;
                    return;
                }
                site.line = line;
                site.sub = current_sub.clone();
                sites.push(LocatedSite { site, span });
            }
        }
    })?;
    if too_many {
        bail!("script has more than {MAX_LOCATED_SITES} controller API sites");
    }
    sites.sort_by_key(|located| located.site.line);
    Ok(sites)
}

/// Extracts the device-symbol table of a script for one API profile.
pub fn extract(script: &str, profile: &str, offset: usize, limit: usize) -> Result<SymbolTable> {
    if script.len() > MAX_SCRIPT {
        bail!("Decoded script exceeds 8 MiB analysis limit");
    }
    if !PROFILES.contains(&profile) {
        bail!(
            "Unsupported script API profile '{profile}'; available profiles are {}",
            PROFILES.join(", ")
        );
    }
    if !(1..=MAX_LIMIT).contains(&limit) {
        bail!("limit must be 1–{MAX_LIMIT}");
    }
    let rules: Vec<&Rule> = RULES
        .iter()
        .filter(|rule| rule.profile == profile)
        .collect();
    let mut sites: Vec<Site> = Vec::new();
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut current_sub: Option<String> = None;
    scan_statements(script, |line, tokens| {
        if let Some((name, _)) = declaration(tokens) {
            current_sub = Some(name.to_string());
            return;
        }
        if matches!(
            tokens,
            [Token::Word(first), Token::Word(second)]
                if first.eq_ignore_ascii_case("end")
                    && (second.eq_ignore_ascii_case("sub")
                        || second.eq_ignore_ascii_case("function")
                        || second.eq_ignore_ascii_case("property"))
        ) {
            current_sub = None;
            return;
        }
        for rule in &rules {
            let matched = match_rule(rule, tokens);
            if matched.is_empty() {
                continue;
            }
            for mut site in matched {
                site.line = line;
                site.sub = current_sub.clone();
                *counts.entry(site.kind.clone()).or_insert(0) += 1;
                sites.push(site);
            }
        }
    })?;
    sites.sort_by_key(|site| site.line);
    let total_sites = sites.len();
    counts.insert(
        "unresolved".to_string(),
        sites.iter().filter(|site| site.unresolved).count(),
    );
    let mut by_argument: BTreeMap<String, BTreeMap<String, Vec<usize>>> = BTreeMap::new();
    let mut by_argument_truncated = false;
    let mut keys = 0usize;
    for site in &sites {
        let Some(argument) = site.argument else {
            continue;
        };
        let entry = by_argument.entry(site.kind.clone()).or_default();
        let key = argument.to_string();
        if !entry.contains_key(&key) {
            if keys >= MAX_ARGUMENT_KEYS {
                by_argument_truncated = true;
                continue;
            }
            keys += 1;
        }
        entry.entry(key).or_default().push(site.line);
    }
    let page: Vec<Site> = sites.into_iter().skip(offset).take(limit).collect();
    let next_offset = (offset + page.len() < total_sites).then_some(offset + page.len());
    Ok(SymbolTable {
        schema_version: 1,
        profile: profile.to_string(),
        total_sites,
        counts,
        sites: page,
        next_offset,
        by_argument,
        by_argument_truncated,
    })
}

/// Every vocabulary site in a script, unpaged, bounded by `MAX_LOCATED_SITES`.
pub(crate) fn all_sites(script: &str, profile: &str) -> Result<Vec<Site>> {
    Ok(locate(script, profile)?
        .into_iter()
        .map(|located| located.site)
        .collect())
}

/// Declared procedure names plus callback handlers registered by the script,
/// lowercased, for exact signature-note matching. Lamp object names and other
/// non-callback registrations are excluded.
pub(crate) fn callback_names(script: &str) -> Result<BTreeSet<String>> {
    let mut names: BTreeSet<String> = BTreeSet::new();
    scan_statements(script, |_, tokens| {
        if let Some((name, _)) = declaration(tokens) {
            names.insert(name.to_ascii_lowercase());
        }
    })?;
    for entry in locate(script, "vpm-compatible")? {
        if matches!(entry.site.kind.as_str(), "driver" | "event")
            && let Some(handler) = site_handler(&entry.site)
        {
            names.insert(handler.to_ascii_lowercase());
        }
    }
    Ok(names)
}

fn site_handler(site: &Site) -> Option<&str> {
    site.handler.as_deref()
}

/// Reads the table, extracts its symbol table and reports any `GameData` repair.
pub fn extract_table(
    path: &std::path::Path,
    profile: &str,
    offset: usize,
    limit: usize,
) -> Result<SymbolTable> {
    let (script, warnings) = crate::gamedata_resilience::read_script(path)?;
    for warning in &warnings {
        eprintln!("{}", vpxtool::gamedata_resilience::warning_line(warning));
    }
    extract(&script, profile, offset, limit)
}

/// Entry point for `--script-symbols <table> [--profile <id>] [--offset N]
/// [--limit N] [--json <fresh file>]`.
pub fn cli(args: Vec<std::ffi::OsString>) -> u8 {
    let options = match parse(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_SCRIPT_SYMBOLS_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let table_path = match crate::cli_path::resolve_table_file(&options.table) {
        Ok(table) => table,
        Err(error) => {
            eprintln!("VPX_SCRIPT_SYMBOLS_INVALID_INPUT: {error:#}");
            return 2;
        }
    };
    let table = match extract_table(&table_path, &options.profile, options.offset, options.limit) {
        Ok(table) => table,
        Err(error) => {
            eprintln!("VPX_SCRIPT_SYMBOLS_EXECUTION_ERROR: {error:#}");
            return 4;
        }
    };
    let text = match serde_json::to_string_pretty(&table) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("VPX_SCRIPT_SYMBOLS_OUTPUT_ERROR: {error}");
            return 4;
        }
    };
    if let Some(path) = &options.json {
        if path.exists() {
            eprintln!(
                "VPX_SCRIPT_SYMBOLS_OUTPUT_ERROR: {} already exists",
                path.display()
            );
            return 4;
        }
        if let Err(error) = std::fs::write(path, format!("{text}\n")) {
            eprintln!("VPX_SCRIPT_SYMBOLS_OUTPUT_ERROR: {error}");
            return 4;
        }
    }
    println!("{text}");
    0
}

struct Options {
    table: std::path::PathBuf,
    profile: String,
    offset: usize,
    limit: usize,
    json: Option<std::path::PathBuf>,
}

fn parse(args: Vec<std::ffi::OsString>) -> Result<Options> {
    let mut args = args.into_iter();
    let mut table = None;
    let mut profile = "vpm-compatible".to_string();
    let mut offset = 0usize;
    let mut limit = DEFAULT_LIMIT;
    let mut json = None;
    while let Some(value) = args.next() {
        let text = value
            .into_string()
            .map_err(|_| anyhow::anyhow!("arguments must be Unicode"))?;
        let mut next = |name: &str| -> Result<String> {
            args.next()
                .and_then(|value| value.into_string().ok())
                .ok_or_else(|| anyhow::anyhow!("{name} requires a value"))
        };
        match text.as_str() {
            "--profile" => profile = next("--profile")?,
            "--offset" => offset = next("--offset")?.parse()?,
            "--limit" => limit = next("--limit")?.parse()?,
            "--json" => {
                if json
                    .replace(std::path::PathBuf::from(next("--json")?))
                    .is_some()
                {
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
        profile,
        offset,
        limit,
        json,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCRIPT: &str = "Option Explicit\n\
Const cGameName = \"acd_170h\"\n\
Sub ACDC_Init()\n\
  Controller.Switch(21) = True\n\
  PulseSw 9\n\
  SolCallback(19) = \"SolLFlipper\"\n\
  Lampz.MassAssign(41) = \"l41\"\n\
  SetLamp 1, 2, 0\n\
End Sub\n\
Sub SolLFlipper(Enabled)\n\
  If Enabled Then PulseSw 10 Else PulseSw 11\n\
  If Controller.Switch(22) Then End If\n\
  Controller.Switch(sw) = True\n\
End Sub\n";

    #[test]
    fn counts_and_sites_follow_the_vocabulary() -> Result<()> {
        let table = extract(SCRIPT, "vpm-compatible", 0, DEFAULT_LIMIT)?;
        assert_eq!(table.counts.get("switch"), Some(&3));
        assert_eq!(table.counts.get("pulse"), Some(&3));
        assert_eq!(table.counts.get("driver"), Some(&1));
        assert_eq!(table.counts.get("lamp"), Some(&1));
        assert_eq!(table.counts.get("setlamp"), Some(&1));
        assert_eq!(table.counts.get("unresolved"), Some(&1));
        let driver = table
            .sites
            .iter()
            .find(|site| site.kind == "driver")
            .expect("driver site");
        assert_eq!(driver.argument, Some(19));
        assert_eq!(driver.access, "register");
        assert_eq!(driver.handler.as_deref(), Some("SolLFlipper"));
        assert_eq!(driver.sub.as_deref(), Some("ACDC_Init"));
        assert_eq!(driver.line, 6);
        let lamp = table
            .sites
            .iter()
            .find(|site| site.kind == "lamp")
            .expect("lamp site");
        assert_eq!(lamp.handler.as_deref(), Some("l41"));
        let read = table
            .sites
            .iter()
            .find(|site| site.argument == Some(22))
            .expect("switch read");
        assert_eq!(read.access, "read");
        assert_eq!(read.sub.as_deref(), Some("SolLFlipper"));
        Ok(())
    }

    #[test]
    fn an_expression_argument_is_unresolved_and_never_guessed() -> Result<()> {
        let table = extract(SCRIPT, "vpm-compatible", 0, DEFAULT_LIMIT)?;
        let unresolved = table
            .sites
            .iter()
            .find(|site| site.unresolved)
            .expect("unresolved site");
        assert_eq!(unresolved.kind, "switch");
        assert_eq!(unresolved.argument, None);
        assert_eq!(unresolved.expression.as_deref(), Some("sw"));
        assert_eq!(unresolved.line, 13);
        Ok(())
    }

    #[test]
    fn the_argument_index_lists_the_registered_driver_numbers() -> Result<()> {
        let table = extract(SCRIPT, "vpm-compatible", 0, DEFAULT_LIMIT)?;
        assert_eq!(
            table
                .by_argument
                .get("driver")
                .and_then(|map| map.get("19")),
            Some(&vec![6])
        );
        assert_eq!(
            table
                .by_argument
                .get("switch")
                .and_then(|map| map.get("21")),
            Some(&vec![4])
        );
        Ok(())
    }

    #[test]
    fn paging_returns_a_next_offset_and_rejects_bad_profiles() -> Result<()> {
        let table = extract(SCRIPT, "vpm-compatible", 0, 2)?;
        assert_eq!(table.sites.len(), 2);
        assert_eq!(table.next_offset, Some(2));
        assert_eq!(table.total_sites, 9);
        assert!(extract(SCRIPT, "nope", 0, 10).is_err());
        assert!(extract(SCRIPT, "vpm-compatible", 0, 0).is_err());
        Ok(())
    }

    #[test]
    fn plain_light_matches_light_state_statements() -> Result<()> {
        let table = extract(
            "Sub A\n  Light12.State = 1\n  x = Light3.State\nEnd Sub\n",
            "plain-light",
            0,
            10,
        )?;
        assert_eq!(table.counts.get("lamp"), Some(&2));
        assert_eq!(table.sites[0].argument, Some(12));
        assert_eq!(table.sites[0].access, "write");
        assert_eq!(table.sites[1].access, "read");
        Ok(())
    }

    #[test]
    fn after_verb_expressions_are_unresolved_and_compound_lines_keep_every_site() -> Result<()> {
        let table = extract(
            "Sub A\n  PulseSw 22 + 1\n  SetLamp 41 + 1, 1\nEnd Sub\n",
            "vpm-compatible",
            0,
            DEFAULT_LIMIT,
        )?;
        assert_eq!(table.counts.get("unresolved"), Some(&2), "{table:?}");
        assert!(table.sites.iter().all(|site| site.unresolved));
        assert_eq!(table.sites[0].expression.as_deref(), Some("22 + 1"));
        assert_eq!(table.sites[1].expression.as_deref(), Some("41 + 1"));
        let located = locate("Sub A\n  PulseSw 22 + 1\nEnd Sub\n", "vpm-compatible")?;
        assert_eq!(located.len(), 1);
        assert_eq!(located[0].span, None);

        let compound = extract(
            "Sub A\n  If Enabled Then PulseSw 22 Else SetLamp 41, 1\nEnd Sub\n",
            "vpm-compatible",
            0,
            DEFAULT_LIMIT,
        )?;
        assert_eq!(compound.counts.get("pulse"), Some(&1), "{compound:?}");
        assert_eq!(compound.counts.get("setlamp"), Some(&1), "{compound:?}");
        assert_eq!(compound.total_sites, 2);
        assert_eq!(compound.sites[0].argument, Some(22));
        assert_eq!(compound.sites[1].argument, Some(41));

        let called = extract(
            "Sub A\n  Call PulseSw(22)\nEnd Sub\n",
            "vpm-compatible",
            0,
            DEFAULT_LIMIT,
        )?;
        assert_eq!(called.counts.get("pulse"), Some(&1), "{called:?}");
        assert_eq!(called.sites[0].argument, Some(22));
        Ok(())
    }
}
