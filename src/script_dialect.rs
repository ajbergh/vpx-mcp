//! Windows-dialect script lint for authoring and conversion work.
//!
//! The rules are facts about how the Windows VBScript host that Visual Pinball
//! runs differs from Wine's (which the Linux/macOS test engines use), and about
//! script shapes that fail silently in every host. Each rule is one row in
//! [`RULES`] with the source it was learned from; the source text itself is not
//! copied. Lexical only: nothing here evaluates the script or launches a player.
use crate::script_analysis::{Token, declaration, scan_statements};
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Largest script linted; the limit the other script readers use.
const MAX_SCRIPT: usize = 8 * 1024 * 1024;
/// Largest `globalplugin.vbs` read from a script root.
const MAX_PLUGIN: u64 = 1024 * 1024;
/// Script roots variable shared with `--doctor` and the table review.
const SCRIPT_ROOTS_ENV: &str = "VPX_SCRIPT_ROOTS";
/// Filter strings VPX accepts for a flasher; they are case-sensitive.
const FLASHER_FILTERS: [&str; 4] = ["Additive", "Multiply", "Overlay", "Screen"];
/// VPX's object name limit; longer names are silently truncated.
const OBJECT_NAME_LIMIT: usize = 31;

/// One rule of the lint: what it finds, why it matters, how to fix it, and the
/// source it was learned from. The wording is vpx-mcp's own.
#[derive(Debug, Clone, Copy)]
pub struct RuleSpec {
    /// Stable rule id, for example `dialect.then-bare-else`.
    pub id: &'static str,
    /// `warning` or `info`.
    pub severity: &'static str,
    pub title: &'static str,
    /// Why the shape fails or behaves badly.
    pub why: &'static str,
    /// What to do instead.
    pub fix: &'static str,
    /// Where the rule comes from.
    pub source: &'static str,
}

/// The rule table. A new rule is one row here plus its check in [`lint`].
pub const RULES: &[RuleSpec] = &[
    RuleSpec {
        id: "dialect.then-bare-else",
        severity: "warning",
        title: "one-line `If … Then <bare call> Else`",
        why: "The Windows VBScript host fails to compile this at the Else (\"Compile error … Syntax error\") while Wine's host, used by the Linux/macOS test engines, accepts it, so it passes every non-Windows run.",
        fix: "Use a block `If`: `If c Then` / `name` / `Else` / `name` / `End If`. `Then X : Else Y`, assignments and calls with arguments are legal and are not flagged.",
        source: "pinball-preservation-toolkit tools/vbs_lint.py then-bare-else (2026-10-14)",
    },
    RuleSpec {
        id: "dialect.getmaterial-color-arith",
        severity: "warning",
        title: "expression on a `GetMaterial` colour output",
        why: "`GetMaterial`'s colour outputs (arguments 9–11) are an unsigned 32-bit VT_UI4 on Windows; using one in an expression fails with \"Variable uses an Automation type not supported in VBScript\". Passing it straight back to `UpdateMaterial` is fine.",
        fix: "Keep the colour as a constant instead of reading it back from `GetMaterial`.",
        source: "pinball-preservation-toolkit tools/vbs_lint.py getmaterial-color-arith (2026-10-18)",
    },
    RuleSpec {
        id: "dialect.reserved-parameter",
        severity: "warning",
        title: "procedure parameter named `on`",
        why: "`On` is reserved (`On Error`): `Sub X(on)` fails at load with \"Expected '('\" on Windows, while Wine accepts it.",
        fix: "Rename the parameter, for example `bOn`.",
        source: "pinball-preservation-toolkit gotchas/vpx-runtime.md (Script and Windows VBScript)",
    },
    RuleSpec {
        id: "script.duplicate-procedure",
        severity: "warning",
        title: "duplicate `Sub`/`Function` name",
        why: "VPX does not always raise an error for a duplicated name; the later definition silently wins, so a collider or hit handler such as `Foo_Collide` stops running.",
        fix: "Keep one definition, and let the event handler keep its `_Collide` / `_Hit` name.",
        source: "vpw-wiki docs/guides/vbscript-patterns.md (Duplicate Sub Names)",
    },
    RuleSpec {
        id: "script.duplicate-declaration",
        severity: "warning",
        title: "variable declared twice in one scope",
        why: "The last `Dim` wins silently; VPX 10.8.1 reports duplicate variable declarations as a table validation warning.",
        fix: "Declare each variable once per scope.",
        source: "vpw-wiki docs/guides/vbscript-patterns.md and docs/guides/troubleshooting.md (VPX 10.8.1 validation warnings)",
    },
    RuleSpec {
        id: "script.vpmtimer-add",
        severity: "warning",
        title: "`vpmTimer.Add` call",
        why: "`vpmTimer.Add` is broken; in quantity, a mistyped callback name fails at runtime as a cryptic VBSE_OLE error with no line number.",
        fix: "Use a VPX timer, or a queue/tick timer stepped from an existing timer.",
        source: "vpw-wiki docs/guides/vbscript-patterns.md (vpmTimer.Add is Broken)",
    },
    RuleSpec {
        id: "script.flasher-filter-case",
        severity: "warning",
        title: "`Flasher.filter` string in the wrong case",
        why: "Flasher filter strings are case-sensitive: `Additive`, `Multiply`, `Overlay` and `Screen` must match exactly.",
        fix: "Use the exact string named in the finding.",
        source: "vpw-wiki docs/guides/vbscript-patterns.md (Flasher Filter Strings Are Case-Sensitive)",
    },
    RuleSpec {
        id: "script.globalplugin-collision",
        severity: "warning",
        title: "declaration also present in `globalplugin.vbs`",
        why: "VPX loads `globalplugin.vbs` into the table script's namespace; a declaration of the same name there silently overrides the table's, causing type mismatches or crashes.",
        fix: "Give the table's routine a table-specific name.",
        source: "vpw-wiki docs/guides/vbscript-patterns.md (Namespace Collision with globalplugin.vbs)",
    },
    RuleSpec {
        id: "object.name-identifier",
        severity: "warning",
        title: "object name that breaks generated script identifiers",
        why: "VPX silently truncates names beyond 31 characters, VBScript identifiers cannot begin with a digit, and quotes, slashes or other characters outside letters, digits, underscore and space break the auto-generated VBScript arrays.",
        fix: "Rename the object to a short identifier-safe name.",
        source: "vpw-wiki docs/guides/best-practices.md (File Naming Conventions) and docs/guides/vbscript-patterns.md (VPX Object Name Limits)",
    },
];

/// Looks a rule up by id. The table is the only source of ids.
pub fn rule(id: &str) -> Option<&'static RuleSpec> {
    RULES.iter().find(|rule| rule.id == id)
}

/// One lint finding.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Finding {
    /// Rule id from [`RULES`].
    pub rule: String,
    pub severity: String,
    /// Physical line of the statement, when the finding points at one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    /// Table object the finding is about, for object-name rules.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object: Option<String>,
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

/// Result of one `vpx_audit_script_dialect` call.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ScriptDialect {
    pub schema_version: u32,
    /// Lines in the script the lint read.
    pub script_lines: usize,
    /// SHA-256 of the script text.
    pub script_sha256: String,
    pub findings: Vec<Finding>,
    /// Rules that ran, in table order.
    pub rules_run: Vec<String>,
    /// Rules that could not run, with the reason.
    pub rules_not_run: Vec<NotRun>,
}

/// A rule row as reported by `--script-lint --rules`.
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

fn push(
    findings: &mut Vec<Finding>,
    id: &str,
    line: Option<usize>,
    object: Option<&str>,
    message: String,
) {
    let Some(spec) = rule(id) else { return };
    findings.push(Finding {
        rule: spec.id.to_string(),
        severity: spec.severity.to_string(),
        line,
        object: object.map(str::to_string),
        message,
        fix: spec.fix.to_string(),
        source: spec.source.to_string(),
    });
}

fn word<'a>(token: Option<&Token<'a>>) -> Option<&'a str> {
    match token {
        Some(Token::Word(word)) => Some(*word),
        _ => None,
    }
}

fn word_is(token: Option<&Token<'_>>, key: &str) -> bool {
    word(token).is_some_and(|word| word.eq_ignore_ascii_case(key))
}

fn has_word(tokens: &[Token<'_>], key: &str) -> bool {
    tokens.iter().any(|token| word_is(Some(token), key))
}

fn is_end_procedure(tokens: &[Token<'_>]) -> bool {
    word_is(tokens.first(), "end")
        && (word_is(tokens.get(1), "sub")
            || word_is(tokens.get(1), "function")
            || word_is(tokens.get(1), "property"))
}

/// A bare identifier, optionally dotted (`obj.Member`).
fn bare_identifier<'a>(tokens: &[Token<'a>]) -> Option<&'a str> {
    match tokens {
        [Token::Word(name)] => Some(*name),
        [Token::Word(name), rest @ ..] if !rest.is_empty() => {
            let mut expect_word = false;
            let mut last = *name;
            for token in rest {
                match (expect_word, token) {
                    (true, Token::Word(word)) => {
                        last = *word;
                        expect_word = false;
                    }
                    (false, Token::Symbol(b'.')) => expect_word = true,
                    _ => return None,
                }
            }
            (!expect_word).then_some(last)
        }
        _ => None,
    }
}

/// Parameter named `on`, the reserved `On Error` word, in a procedure header.
fn reserved_parameter(tokens: &[Token<'_>]) -> Option<String> {
    let open = tokens
        .iter()
        .position(|token| matches!(token, Token::Symbol(b'(')))?;
    let mut depth = 0usize;
    for token in &tokens[open..] {
        match token {
            Token::Symbol(b'(') => depth += 1,
            Token::Symbol(b')') => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    break;
                }
            }
            Token::Word(word) if depth == 1 && word.eq_ignore_ascii_case("on") => {
                return Some(word.to_string());
            }
            _ => {}
        }
    }
    None
}

/// Names declared by a `Dim` statement (`Dim a, b(10)` → `a`, `b`).
fn dim_names<'a>(tokens: &[Token<'a>]) -> Vec<&'a str> {
    let mut names = Vec::new();
    let mut depth = 0usize;
    for token in tokens.iter().skip(1) {
        match token {
            Token::Symbol(b'(') => depth += 1,
            Token::Symbol(b')') => depth = depth.saturating_sub(1),
            Token::Word(word) if depth == 0 => names.push(*word),
            _ => {}
        }
    }
    names
}

/// `vpmTimer.Add` in a statement.
fn vpmtimer_add(tokens: &[Token<'_>]) -> bool {
    tokens.windows(3).any(|window| {
        word_is(window.first(), "vpmtimer")
            && matches!(window.get(1), Some(Token::Symbol(b'.')))
            && word_is(window.get(2), "add")
    })
}

/// `<obj>.filter = "<value>"` whose value is a known filter string in the
/// wrong case. Returns the value and the exact string expected.
fn flasher_filter(tokens: &[Token<'_>]) -> Option<(String, &'static str)> {
    for (index, token) in tokens.iter().enumerate() {
        if !word_is(Some(token), "filter") {
            continue;
        }
        if index == 0 || !matches!(tokens.get(index - 1), Some(Token::Symbol(b'.'))) {
            continue;
        }
        if !matches!(tokens.get(index + 1), Some(Token::Symbol(b'='))) {
            continue;
        }
        let Some(Token::Quoted(value)) = tokens.get(index + 2) else {
            continue;
        };
        let value = value.trim();
        for expected in FLASHER_FILTERS {
            if value.eq_ignore_ascii_case(expected) && value != expected {
                return Some((value.to_string(), expected));
            }
        }
    }
    None
}

/// One-line `If … Then <bare identifier> Else` where the identifier is not a
/// keyword such as `Exit`. The colon form `Then X : Else Y` never reaches here
/// as one statement because `:` separates statements.
fn then_bare_else(tokens: &[Token<'_>]) -> Option<String> {
    if !word_is(tokens.first(), "if") {
        return None;
    }
    let then = tokens
        .iter()
        .position(|token| word_is(Some(token), "then"))?;
    let otherwise = tokens
        .iter()
        .enumerate()
        .skip(then + 1)
        .find(|(_, token)| word_is(Some(token), "else"))
        .map(|(index, _)| index)?;
    let branch = &tokens[then + 1..otherwise];
    let name = bare_identifier(branch)?;
    if name.eq_ignore_ascii_case("exit") || name.eq_ignore_ascii_case("end") {
        return None;
    }
    Some(name.to_string())
}

/// Variables that receive a `GetMaterial` colour output (arguments 9–11).
/// `Some` whenever the statement calls `GetMaterial`, so the statement itself
/// is never reported as a use.
fn getmaterial_colour_outputs(tokens: &[Token<'_>]) -> Option<BTreeSet<String>> {
    let call = tokens
        .iter()
        .position(|token| word_is(Some(token), "getmaterial"))?;
    let mut names = BTreeSet::new();
    let Some(open) = tokens[call..]
        .iter()
        .position(|token| matches!(token, Token::Symbol(b'(')))
        .map(|offset| call + offset)
    else {
        return Some(names);
    };
    let mut arguments: Vec<Vec<&Token<'_>>> = vec![Vec::new()];
    let mut depth = 0usize;
    for token in tokens.iter().skip(open) {
        match token {
            Token::Symbol(b'(') => {
                depth += 1;
                if depth > 1 {
                    arguments.last_mut().expect("argument list").push(token);
                }
            }
            Token::Symbol(b')') => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    break;
                }
                arguments.last_mut().expect("argument list").push(token);
            }
            Token::Symbol(b',') if depth == 1 => arguments.push(Vec::new()),
            _ => arguments.last_mut().expect("argument list").push(token),
        }
    }
    for argument in arguments.iter().skip(8).take(3) {
        if let [Token::Word(name)] = argument.as_slice() {
            names.insert(name.to_ascii_lowercase());
        }
    }
    Some(names)
}

/// First word of the statement that names a `GetMaterial` colour output.
fn colour_use<'a>(tokens: &[Token<'a>], colours: &BTreeSet<String>) -> Option<&'a str> {
    tokens.iter().find_map(|token| match token {
        Token::Word(word) if colours.contains(&word.to_ascii_lowercase()) => Some(*word),
        _ => None,
    })
}

/// Findings of the statement pass: the script rules of [`RULES`].
fn lint_script(
    script: &str,
    plugin: Option<&BTreeSet<String>>,
    findings: &mut Vec<Finding>,
) -> Result<()> {
    let mut procedures: BTreeMap<String, usize> = BTreeMap::new();
    let mut dims: BTreeSet<String> = BTreeSet::new();
    let mut colours: BTreeSet<String> = BTreeSet::new();
    scan_statements(script, |line, tokens| {
        if let Some((name, _kind)) = declaration(tokens) {
            let lower = name.to_ascii_lowercase();
            match procedures.get(&lower) {
                Some(first) => push(
                    findings,
                    "script.duplicate-procedure",
                    Some(line),
                    None,
                    format!(
                        "'{name}' is already declared on line {first}; the later definition silently replaces the first"
                    ),
                ),
                None => {
                    procedures.insert(lower.clone(), line);
                }
            }
            dims.clear();
            colours.clear();
            if let Some(word) = reserved_parameter(tokens) {
                push(
                    findings,
                    "dialect.reserved-parameter",
                    Some(line),
                    None,
                    format!(
                        "'{name}' has a parameter named '{word}'; 'On' is reserved (On Error) and Windows fails at load with \"Expected '('\""
                    ),
                );
            }
            if plugin.is_some_and(|declared| declared.contains(&lower)) {
                push(
                    findings,
                    "script.globalplugin-collision",
                    Some(line),
                    None,
                    format!(
                        "'{name}' is also declared in globalplugin.vbs; the plugin's definition silently overrides this one"
                    ),
                );
            }
            return;
        }
        if is_end_procedure(tokens) {
            dims.clear();
            colours.clear();
            return;
        }
        if word_is(tokens.first(), "dim") {
            for name in dim_names(tokens) {
                let lower = name.to_ascii_lowercase();
                if !dims.insert(lower) {
                    push(
                        findings,
                        "script.duplicate-declaration",
                        Some(line),
                        None,
                        format!(
                            "'{name}' is Dimmed more than once in this scope; the last definition wins silently"
                        ),
                    );
                }
            }
            return;
        }
        if vpmtimer_add(tokens) {
            push(
                findings,
                "script.vpmtimer-add",
                Some(line),
                None,
                "vpmTimer.Add is broken; use a VPX timer or a queue/tick timer".to_string(),
            );
        }
        if let Some((value, expected)) = flasher_filter(tokens) {
            push(
                findings,
                "script.flasher-filter-case",
                Some(line),
                None,
                format!(
                    "flasher filter is \"{value}\"; VPX matches the filter string case-sensitively, expected \"{expected}\""
                ),
            );
        }
        if let Some(name) = then_bare_else(tokens) {
            push(
                findings,
                "dialect.then-bare-else",
                Some(line),
                None,
                format!(
                    "one-line `If … Then {name} Else` fails to compile on the Windows VBScript host at the Else"
                ),
            );
        }
        if let Some(outputs) = getmaterial_colour_outputs(tokens) {
            colours.extend(outputs);
            return;
        }
        if !colours.is_empty()
            && !has_word(tokens, "updatematerial")
            && let Some(word) = colour_use(tokens, &colours)
        {
            push(
                findings,
                "dialect.getmaterial-color-arith",
                Some(line),
                None,
                format!(
                    "'{word}' holds a GetMaterial colour output (unsigned 32-bit VT_UI4 on Windows); using it in an expression fails with \"Variable uses an Automation type not supported in VBScript\""
                ),
            );
        }
    })?;
    Ok(())
}

/// Object names that break the script identifiers VPX generates for them.
fn check_object_names(names: &[String], findings: &mut Vec<Finding>) {
    for name in names {
        if name.is_empty() {
            continue;
        }
        if name.chars().count() > OBJECT_NAME_LIMIT {
            push(
                findings,
                "object.name-identifier",
                None,
                Some(name),
                format!(
                    "object name is {} characters; VPX silently truncates names past {OBJECT_NAME_LIMIT}",
                    name.chars().count()
                ),
            );
        }
        if name.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            push(
                findings,
                "object.name-identifier",
                None,
                Some(name),
                format!("object name starts with a digit; a VBScript identifier cannot ({name})"),
            );
        }
        if let Some(character) = name
            .chars()
            .find(|c| !(c.is_ascii_alphanumeric() || *c == '_' || *c == ' '))
        {
            push(
                findings,
                "object.name-identifier",
                None,
                Some(name),
                format!(
                    "object name contains '{character}', which breaks the VBScript arrays VPX generates for its objects"
                ),
            );
        }
    }
}

/// Declarations of the `globalplugin.vbs` files in the configured script roots.
/// `Ok(None)` when no plugin could be consulted.
fn globalplugin_declarations() -> Result<Option<BTreeSet<String>>> {
    let Some(value) = std::env::var_os(SCRIPT_ROOTS_ENV) else {
        return Ok(None);
    };
    let Ok(roots) = serde_json::from_str::<BTreeMap<String, String>>(&value.to_string_lossy())
    else {
        return Ok(None);
    };
    let mut names = BTreeSet::new();
    let mut found = false;
    for root in roots.values() {
        let path = Path::new(root).join("globalplugin.vbs");
        if !path.is_file() {
            continue;
        }
        found = true;
        let file = match std::fs::File::open(&path) {
            Ok(file) => file,
            Err(_) => continue,
        };
        let mut text = String::new();
        {
            use std::io::Read;
            if file.take(MAX_PLUGIN).read_to_string(&mut text).is_err() {
                continue;
            }
        }
        scan_statements(&text, |_, tokens| {
            if let Some((name, _)) = declaration(tokens) {
                names.insert(name.to_ascii_lowercase());
            }
        })
        .with_context(|| format!("Cannot scan {}", path.display()))?;
    }
    Ok(found.then_some(names))
}

/// Lints the embedded script of a table.
pub fn audit(table: &Path) -> Result<ScriptDialect> {
    let (script, _warnings) = crate::gamedata_resilience::read_script(table)?;
    if script.len() > MAX_SCRIPT {
        bail!("Decoded script exceeds 8 MiB analysis limit");
    }
    let plugin = globalplugin_declarations()?;
    let mut findings: Vec<Finding> = Vec::new();
    lint_script(&script, plugin.as_ref(), &mut findings)?;
    let mut file = vpin::vpx::open(table).context("Cannot open VPX")?;
    let items = file.read_gameitems().context("Cannot read game items")?;
    let names: Vec<String> = items.iter().map(|item| item.name().to_string()).collect();
    check_object_names(&names, &mut findings);
    let mut rules_not_run = Vec::new();
    if plugin.is_none() {
        rules_not_run.push(NotRun {
            rule: "script.globalplugin-collision".to_string(),
            reason: format!(
                "{SCRIPT_ROOTS_ENV} names no folder with a globalplugin.vbs; the plugin namespace was not checked"
            ),
        });
    }
    let rules_run: Vec<String> = RULES
        .iter()
        .filter(|rule| !rules_not_run.iter().any(|not_run| not_run.rule == rule.id))
        .map(|rule| rule.id.to_string())
        .collect();
    Ok(ScriptDialect {
        schema_version: 1,
        script_lines: script.lines().count(),
        script_sha256: crate::change_plan::sha(script.as_bytes()),
        findings,
        rules_run,
        rules_not_run,
    })
}

/// Entry point for `--script-lint <table.vpx> [--json <fresh file>]` and
/// `--script-lint --rules`.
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
                eprintln!("VPX_SCRIPT_LINT_OUTPUT_ERROR: {error}");
                return 4;
            }
        }
    }
    let options = match parse(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("VPX_SCRIPT_LINT_INVALID_INPUT: {error}");
            return 2;
        }
    };
    let report = match audit(&options.table) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("VPX_SCRIPT_LINT_EXECUTION_ERROR: {error:#}");
            return 4;
        }
    };
    let text = match serde_json::to_string_pretty(&report) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("VPX_SCRIPT_LINT_OUTPUT_ERROR: {error}");
            return 4;
        }
    };
    if let Some(path) = &options.json {
        if path.exists() {
            eprintln!(
                "VPX_SCRIPT_LINT_OUTPUT_ERROR: {} already exists",
                path.display()
            );
            return 4;
        }
        if let Err(error) = std::fs::write(path, format!("{text}\n")) {
            eprintln!("VPX_SCRIPT_LINT_OUTPUT_ERROR: {error}");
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

    fn findings(script: &str) -> Result<Vec<Finding>> {
        let mut findings = Vec::new();
        lint_script(script, None, &mut findings)?;
        Ok(findings)
    }

    fn rules(script: &str) -> Result<Vec<String>> {
        Ok(findings(script)?
            .into_iter()
            .map(|finding| finding.rule)
            .collect())
    }

    #[test]
    fn clean_script_has_no_findings() -> Result<()> {
        let script = "Option Explicit\r\nDim x, y\r\n\
Sub Init()\r\n  Dim local\r\n  If x Then y = 1 Else y = 2\r\n\
  If x Then\r\n    PulseSw 3\r\n  Else\r\n    PulseSw 4\r\n  End If\r\n\
  If x Then y = 3 : Else y = 4\r\n\
  If x Then Exit Sub Else y = 5\r\n\
  Flasher1.filter = \"Additive\"\r\n\
  Set mat = table.GetMaterial(\"m\", 1, 1, 1, 1, 1, 1, 1, ba, gl, cc)\r\n\
  table.UpdateMaterial mat, 1, 1, 1, 1, 1, 1, 0, ba, gl, cc\r\n\
End Sub\r\n\
Sub Other(bOn)\r\n  Dim local\r\nEnd Sub\r\n";
        assert_eq!(findings(script)?, Vec::new());
        Ok(())
    }

    #[test]
    fn then_bare_else_fires_only_on_the_windows_trap() -> Result<()> {
        assert_eq!(
            rules("Sub X()\r\n  If c Then SoundPlunger Else SoundOther\r\nEnd Sub\r\n")?,
            ["dialect.then-bare-else"]
        );
        assert_eq!(
            rules("Sub X()\r\n  If c Then obj.Call Else obj.Other\r\nEnd Sub\r\n")?,
            ["dialect.then-bare-else"]
        );
        // Assignments, arguments, blocks and the colon form are legal.
        assert!(rules("Sub X()\r\n  If c Then a = 1 Else a = 2\r\nEnd Sub\r\n")?.is_empty());
        assert!(rules("Sub X()\r\n  If c Then Call(1) Else Call(2)\r\nEnd Sub\r\n")?.is_empty());
        assert!(
            rules(
                "Sub X()\r\n  If c Then\r\n    Foo\r\n  Else\r\n    Bar\r\n  End If\r\nEnd Sub\r\n"
            )?
            .is_empty()
        );
        assert!(rules("Sub X()\r\n  If c Then Foo : Else Bar\r\nEnd Sub\r\n")?.is_empty());
        assert!(rules("Sub X()\r\n  If c Then Exit Sub Else Foo\r\nEnd Sub\r\n")?.is_empty());
        Ok(())
    }

    #[test]
    fn getmaterial_colour_outputs_are_flagged_only_outside_updatematerial() -> Result<()> {
        let header =
            "Sub X()\r\n  Set mat = table.GetMaterial(\"m\", 1, 1, 1, 1, 1, 1, 1, ba, gl, cc)\r\n";
        let bad = format!("{header}  x = ba And 255\r\nEnd Sub\r\n");
        assert_eq!(rules(&bad)?, ["dialect.getmaterial-color-arith"]);
        let good = format!(
            "{header}  table.UpdateMaterial mat, 1, 1, 1, 1, 1, 1, 0, ba, gl, cc\r\n  Dim ba\r\nEnd Sub\r\n"
        );
        assert!(rules(&good)?.is_empty());
        // A new procedure starts with no colour variables.
        let scoped = format!("{header}End Sub\r\nSub Y()\r\n  x = ba * 2\r\nEnd Sub\r\n");
        assert!(rules(&scoped)?.is_empty());
        Ok(())
    }

    #[test]
    fn reserved_parameter_and_duplicate_procedure() -> Result<()> {
        assert_eq!(
            rules("Sub X(on)\r\nEnd Sub\r\n")?,
            ["dialect.reserved-parameter"]
        );
        assert!(rules("Sub X(ByVal bOn)\r\nEnd Sub\r\n")?.is_empty());
        assert_eq!(
            rules("Sub Foo()\r\nEnd Sub\r\nSub FOO()\r\nEnd Sub\r\n")?,
            ["script.duplicate-procedure"]
        );
        Ok(())
    }

    #[test]
    fn duplicate_declaration_is_per_scope() -> Result<()> {
        assert_eq!(
            rules("Dim x\r\nDim x\r\n")?,
            ["script.duplicate-declaration"]
        );
        assert_eq!(
            rules("Sub A()\r\n  Dim x, y\r\n  Dim y\r\nEnd Sub\r\n")?,
            ["script.duplicate-declaration"]
        );
        assert!(
            rules("Sub A()\r\n  Dim x\r\nEnd Sub\r\nSub B()\r\n  Dim x\r\nEnd Sub\r\n")?.is_empty()
        );
        Ok(())
    }

    #[test]
    fn vpmtimer_add_and_flasher_filter_case() -> Result<()> {
        assert_eq!(
            rules("vpmTimer.Add 500, \"Foo\"\r\n")?,
            ["script.vpmtimer-add"]
        );
        assert_eq!(
            rules("Flasher1.filter = \"additive\"\r\n")?,
            ["script.flasher-filter-case"]
        );
        assert!(rules("Flasher1.filter = \"Screen\"\r\n")?.is_empty());
        assert!(rules("Flasher1.filter = \"Custom\"\r\n")?.is_empty());
        Ok(())
    }

    #[test]
    fn globalplugin_collision_reports_shared_declarations() -> Result<()> {
        let plugin: BTreeSet<String> = ["shared".to_string()].into_iter().collect();
        let script = "Sub Shared()\r\nEnd Sub\r\nSub Own()\r\nEnd Sub\r\n";
        let mut findings = Vec::new();
        lint_script(script, Some(&plugin), &mut findings)?;
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].rule, "script.globalplugin-collision");
        assert_eq!(findings[0].line, Some(1));
        Ok(())
    }

    #[test]
    fn object_names_are_checked_against_vpx_and_vbscript_rules() {
        let long = "a".repeat(OBJECT_NAME_LIMIT + 1);
        let names: Vec<String> = ["Sw9", "9_Rail", long.as_str(), "bad\"name", "Left Flipper"]
            .iter()
            .map(|name| name.to_string())
            .collect();
        let mut findings = Vec::new();
        check_object_names(&names, &mut findings);
        let messages: Vec<&str> = findings
            .iter()
            .map(|finding| finding.message.as_str())
            .collect();
        assert_eq!(findings.len(), 3, "{messages:?}");
        assert!(
            messages
                .iter()
                .any(|message| message.contains("starts with a digit"))
        );
        assert!(
            messages
                .iter()
                .any(|message| message.contains("32 characters"))
        );
        assert!(
            messages
                .iter()
                .any(|message| message.contains("contains '\"'"))
        );
        assert!(findings.iter().all(|finding| finding.rule == "object.name-identifier"
            && finding.object.is_some()));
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
